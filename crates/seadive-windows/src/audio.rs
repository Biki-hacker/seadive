//! Low-latency event-driven Windows audio capture (WASAPI shared-mode native capture
//! with WinMM `CALLBACK_EVENT` fallback) outputting 16 kHz mono f32 streams and PCM16 WAV.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;

use seadive_core::DesktopError;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_EVENT, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMOPTIONS, AUDCLNT_STREAMOPTIONS_NONE, AUDCLNT_STREAMOPTIONS_RAW,
    AudioCategory_Speech, AudioClientProperties, CALLBACK_EVENT, HWAVEIN, IAudioCaptureClient,
    IAudioClient, IAudioClient2, IMMDeviceEnumerator, MMDeviceEnumerator, WAVE_FORMAT_PCM,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEHDR, WHDR_DONE, eCapture, eConsole, waveInAddBuffer,
    waveInClose, waveInGetNumDevs, waveInOpen, waveInPrepareHeader, waveInReset, waveInStart,
    waveInStop, waveInUnprepareHeader,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows::core::{GUID, Interface};

use crate::cpu::MmcssAudioGuard;

const TARGET_SAMPLE_RATE_HZ: u32 = 16_000;
const TARGET_CHANNELS: u16 = 1;
const TARGET_BITS_PER_SAMPLE: u16 = 16;
const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 0x0003;
const WAVE_FORMAT_EXTENSIBLE_TAG: u16 = 0xFFFE;

const KSDATAFORMAT_SUBTYPE_PCM_GUID: GUID =
    GUID::from_u128(0x0000_0001_0000_0010_8000_00aa_0038_9b71);
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT_GUID: GUID =
    GUID::from_u128(0x0000_0003_0000_0010_8000_00aa_0038_9b71);

/// Number of WinMM wave-in microphone capture endpoints available on the host.
#[must_use]
pub fn microphone_device_count() -> u32 {
    // SAFETY: Pure WinMM query returning device count without pointers.
    unsafe { waveInGetNumDevs() }
}

/// Encodes raw signed 16-bit little-endian PCM bytes as a standard RIFF WAV container.
#[must_use]
pub fn encode_pcm16_wav(sample_rate_hz: u32, channels: u16, pcm_bytes: &[u8]) -> Vec<u8> {
    let block_align = channels.saturating_mul(TARGET_BITS_PER_SAMPLE / 8);
    let byte_rate = sample_rate_hz.saturating_mul(u32::from(block_align));
    let data_len = pcm_bytes.len().min(u32::MAX as usize - 36) as u32;
    let riff_size = data_len.saturating_add(36);

    let mut out = Vec::with_capacity(44 + pcm_bytes.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate_hz.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&TARGET_BITS_PER_SAMPLE.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&pcm_bytes[..data_len as usize]);
    out
}

type StreamChunkHandler = Box<dyn FnMut(&[f32]) + Send>;

/// Wrapper for Win32 `HANDLE` shared cleanly between `stop()` and capture worker thread.
#[derive(Clone, Copy)]
struct SharedEventHandle(usize);

impl SharedEventHandle {
    fn create() -> Result<Self, DesktopError> {
        // SAFETY: Anonymous manual-reset=false? No, manual-reset=true so `stop` stays signaled.
        let handle = unsafe { CreateEventW(None, true, false, None) }.map_err(|e| {
            DesktopError::PlatformError {
                operation: "CreateEventW",
                detail: e.to_string(),
            }
        })?;
        Ok(Self(handle.0 as usize))
    }

    fn create_auto_reset() -> Result<Self, DesktopError> {
        // SAFETY: Auto-reset unnamed event for WASAPI/WinMM DMA wakeup.
        let handle = unsafe { CreateEventW(None, false, false, None) }.map_err(|e| {
            DesktopError::PlatformError {
                operation: "CreateEventW",
                detail: e.to_string(),
            }
        })?;
        Ok(Self(handle.0 as usize))
    }

    fn as_handle(self) -> HANDLE {
        HANDLE(self.0 as *mut c_void)
    }

    fn signal(self) {
        // SAFETY: `self.0` is an open Win32 event handle until dropped after worker join.
        unsafe {
            let _ = SetEvent(self.as_handle());
        }
    }

    fn close(self) {
        if self.0 != 0 {
            // SAFETY: Called only after worker thread joined so handle is no longer referenced.
            unsafe {
                let _ = CloseHandle(self.as_handle());
            }
        }
    }
}

/// Active microphone recording session capturing 16 kHz mono audio asynchronously.
pub struct MicRecorder {
    stop_flag: Arc<AtomicBool>,
    stop_event: SharedEventHandle,
    worker: Option<JoinHandle<Result<Vec<u8>, DesktopError>>>,
}

impl MicRecorder {
    /// Starts capturing 16 kHz mono PCM16 audio from the default Windows microphone.
    pub fn start() -> Result<Self, DesktopError> {
        Self::start_inner(None, true)
    }

    /// Starts event-driven 16 kHz mono capture and emits normalized `f32` chunks on `chunk_tx`
    /// with zero polling overhead. Also retains PCM16 WAV bytes for [`Self::stop`].
    pub fn start_stream(chunk_tx: mpsc::SyncSender<Vec<f32>>) -> Result<Self, DesktopError> {
        Self::start_inner(
            Some(Box::new(move |chunk: &[f32]| {
                if !chunk.is_empty() {
                    let _ = chunk_tx.try_send(chunk.to_vec());
                }
            })),
            true,
        )
    }

    /// Starts event-driven 16 kHz mono capture and delivers borrowed `&[f32]` slices to
    /// `on_chunk` on the capture thread without extra per-chunk vector allocations.
    pub fn start_with_handler<F>(mut on_chunk: F) -> Result<Self, DesktopError>
    where
        F: FnMut(&[f32]) + Send + 'static,
    {
        Self::start_inner(
            Some(Box::new(move |chunk: &[f32]| {
                on_chunk(chunk);
            })),
            true,
        )
    }

    /// Starts continuous event-driven 16 kHz mono capture streaming to `on_chunk` without
    /// accumulating PCM bytes in memory (prevents unbounded RAM growth in Hands-Free mode).
    pub fn start_stream_only<F>(mut on_chunk: F) -> Result<Self, DesktopError>
    where
        F: FnMut(&[f32]) + Send + 'static,
    {
        Self::start_inner(
            Some(Box::new(move |chunk: &[f32]| {
                on_chunk(chunk);
            })),
            false,
        )
    }

    fn start_inner(
        mut stream_cb: Option<StreamChunkHandler>,
        retain_pcm: bool,
    ) -> Result<Self, DesktopError> {
        if microphone_device_count() == 0 {
            return Err(DesktopError::PlatformError {
                operation: "MicRecorder::start",
                detail: "no audio capture (microphone) devices detected on Windows".to_string(),
            });
        }

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_flag_worker = Arc::clone(&stop_flag);
        let stop_event = SharedEventHandle::create()?;
        let stop_event_worker = stop_event;
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), DesktopError>>();

        let worker = std::thread::Builder::new()
            .name("seadive-audio-capture".to_string())
            .spawn(move || {
                // Keep audio capture off the MLAS inference pool so DMA interrupts never evict
                // encoder/decoder L1/L2 cache lines; MMCSS `Pro Audio` ensures glitch-free scheduling.
                let _mmcss = MmcssAudioGuard::enter();

                match capture_wasapi(
                    stop_flag_worker.as_ref(),
                    stop_event_worker,
                    &mut stream_cb,
                    retain_pcm,
                    &ready_tx,
                ) {
                    Ok(pcm) => Ok(pcm),
                    Err(wasapi_err) => {
                        if stop_flag_worker.load(Ordering::Acquire) {
                            return Err(wasapi_err);
                        }
                        // Fallback cleanly to event-driven WinMM if WASAPI endpoint init failed.
                        capture_winmm_event(
                            stop_flag_worker.as_ref(),
                            stop_event_worker,
                            &mut stream_cb,
                            retain_pcm,
                            Some(&ready_tx),
                        )
                        .map_err(|winmm_err| DesktopError::PlatformError {
                            operation: "MicRecorder::start",
                            detail: format!(
                                "WASAPI failed ({wasapi_err}); WinMM fallback failed ({winmm_err})"
                            ),
                        })
                    }
                }
            })
            .map_err(|e| {
                stop_event.close();
                DesktopError::PlatformError {
                    operation: "MicRecorder::start",
                    detail: format!("failed to spawn capture thread: {e}"),
                }
            })?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                stop_flag,
                stop_event,
                worker: Some(worker),
            }),
            Ok(Err(e)) => {
                stop_flag.store(true, Ordering::Release);
                stop_event.signal();
                let _ = worker.join();
                stop_event.close();
                Err(e)
            }
            Err(_) => {
                stop_flag.store(true, Ordering::Release);
                stop_event.signal();
                let _ = worker.join();
                stop_event.close();
                Err(DesktopError::PlatformError {
                    operation: "MicRecorder::start",
                    detail: "microphone capture worker terminated before initialization"
                        .to_string(),
                })
            }
        }
    }

    /// Stops recording cleanly and returns an encoded 16 kHz mono PCM16 WAV buffer.
    pub fn stop(mut self) -> Result<Vec<u8>, DesktopError> {
        self.stop_flag.store(true, Ordering::Release);
        self.stop_event.signal();
        let handle = self.worker.take().ok_or(DesktopError::PlatformError {
            operation: "MicRecorder::stop",
            detail: "capture worker already joined".to_string(),
        })?;
        let res = handle.join().map_err(|_| DesktopError::PlatformError {
            operation: "MicRecorder::stop",
            detail: "microphone capture worker panicked".to_string(),
        });
        self.stop_event.close();
        let pcm = res??;
        Ok(encode_pcm16_wav(
            TARGET_SAMPLE_RATE_HZ,
            TARGET_CHANNELS,
            &pcm,
        ))
    }
}

impl Drop for MicRecorder {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        self.stop_event.signal();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.stop_event.close();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NativeSampleKind {
    F32,
    I16,
    I32,
    I24Packed,
}

#[derive(Debug, Clone, Copy)]
struct NativeFormatInfo {
    sample_rate: u32,
    channels: usize,
    block_align: usize,
    kind: NativeSampleKind,
}

fn inspect_waveformat(ptr: *const WAVEFORMATEX) -> Result<NativeFormatInfo, DesktopError> {
    if ptr.is_null() {
        return Err(DesktopError::PlatformError {
            operation: "IAudioClient::GetMixFormat",
            detail: "null mix format pointer".to_string(),
        });
    }
    // SAFETY: Caller passes valid `WAVEFORMATEX*` returned by `IAudioClient::GetMixFormat`.
    let wfx = unsafe { *ptr };
    let channels = usize::from(wfx.nChannels.max(1));
    let sample_rate = wfx.nSamplesPerSec.max(8_000);
    let block_align = usize::from(wfx.nBlockAlign.max(1));
    let bits = wfx.wBitsPerSample;
    let format_tag = wfx.wFormatTag;

    let kind = match format_tag {
        WAVE_FORMAT_IEEE_FLOAT_TAG if bits == 32 => NativeSampleKind::F32,
        t if t == WAVE_FORMAT_PCM as u16 && bits == 16 => NativeSampleKind::I16,
        t if t == WAVE_FORMAT_PCM as u16 && bits == 32 => NativeSampleKind::I32,
        t if t == WAVE_FORMAT_PCM as u16 && bits == 24 => NativeSampleKind::I24Packed,
        WAVE_FORMAT_EXTENSIBLE_TAG => {
            let min_ext = size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>();
            let cb_size = wfx.cbSize;
            if usize::from(cb_size) < min_ext {
                return Err(DesktopError::PlatformError {
                    operation: "GetMixFormat",
                    detail: format!(
                        "WAVEFORMATEXTENSIBLE cbSize {cb_size} smaller than required {min_ext}"
                    ),
                });
            }
            // SAFETY: `wFormatTag == WAVE_FORMAT_EXTENSIBLE_TAG` and `cbSize >= min_ext` verified above.
            let ext = unsafe { std::ptr::read_unaligned(ptr.cast::<WAVEFORMATEXTENSIBLE>()) };
            let subformat = ext.SubFormat;
            if subformat == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT_GUID && bits == 32 {
                NativeSampleKind::F32
            } else if subformat == KSDATAFORMAT_SUBTYPE_PCM_GUID {
                match bits {
                    16 => NativeSampleKind::I16,
                    24 => NativeSampleKind::I24Packed,
                    32 => NativeSampleKind::I32,
                    _ => {
                        return Err(DesktopError::PlatformError {
                            operation: "GetMixFormat",
                            detail: format!("unsupported extensible PCM bit depth {bits}"),
                        });
                    }
                }
            } else {
                return Err(DesktopError::PlatformError {
                    operation: "GetMixFormat",
                    detail: "unsupported extensible audio subformat".to_string(),
                });
            }
        }
        other => {
            return Err(DesktopError::PlatformError {
                operation: "GetMixFormat",
                detail: format!("unsupported audio format tag {other} ({bits} bits)"),
            });
        }
    };

    Ok(NativeFormatInfo {
        sample_rate,
        channels,
        block_align,
        kind,
    })
}

/// Direct Form II Transposed 2nd-order Butterworth high-pass filter (`80 Hz` @ `16 kHz`)
/// removing microphone DC bias and low-frequency fan/desk rumble before VAD and STT.
struct HighPass80Hz {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl HighPass80Hz {
    fn new(sample_rate_hz: f64) -> Self {
        let w0 = 2.0 * std::f64::consts::PI * 80.0 / sample_rate_hz.max(1.0);
        let alpha = w0.sin() / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let c = w0.cos();
        let a0 = 1.0 + alpha;
        let b0 = ((1.0 + c) * 0.5) / a0;
        let b1 = -(1.0 + c) / a0;
        let b2 = b0;
        let a1 = (-2.0 * c) / a0;
        let a2 = (1.0 - alpha) / a0;
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, sample: f32) -> f32 {
        if !sample.is_finite() {
            return 0.0;
        }
        let x = f64::from(sample);
        let y = self.b0 * x + self.z1;
        let next_z1 = self.b1 * x - self.a1 * y + self.z2;
        let next_z2 = self.b2 * x - self.a2 * y;
        if y.is_finite() && next_z1.is_finite() && next_z2.is_finite() {
            self.z1 = next_z1;
            self.z2 = next_z2;
            (y as f32).clamp(-1.0, 1.0)
        } else {
            self.z1 = 0.0;
            self.z2 = 0.0;
            0.0
        }
    }
}

const RESAMPLER_NUM_PHASES: usize = 64;
const RESAMPLER_POLY_TAPS: usize = 48;
const RESAMPLER_INT_TAPS: usize = 65;

/// Stateful mono-downmixer + Blackman-windowed sinc anti-aliasing FIR resampler + 80 Hz HPF
/// converting native WASAPI frames to 16 kHz mono `f32` seamlessly across arbitrary packet sizes.
struct Resampler16k {
    src_rate: u32,
    int_factor: Option<usize>,
    int_phase: usize,
    taps: usize,
    num_phases: usize,
    phase: f64,
    step: f64,
    coeffs: Vec<f32>,
    history_work: Vec<f32>,
    mono_scratch: Vec<f32>,
    hpf: HighPass80Hz,
}

impl Resampler16k {
    fn new(src_rate: u32) -> Self {
        let src_rate = src_rate.max(1);
        let hpf = HighPass80Hz::new(f64::from(TARGET_SAMPLE_RATE_HZ));
        if src_rate == TARGET_SAMPLE_RATE_HZ {
            return Self {
                src_rate,
                int_factor: Some(1),
                int_phase: 0,
                taps: 0,
                num_phases: 0,
                phase: 0.0,
                step: 1.0,
                coeffs: Vec::new(),
                history_work: Vec::new(),
                mono_scratch: Vec::with_capacity(2048),
                hpf,
            };
        }

        // Exact integer decimation (e.g. 48 kHz -> 16 kHz, 96 kHz -> 16 kHz) uses a 65-tap
        // Blackman-windowed sinc low-pass FIR with an integer phase counter so odd DMA packet
        // sizes (such as 512 frames @ 48 kHz) never drift or degrade to linear interpolation.
        let int_factor =
            if src_rate > TARGET_SAMPLE_RATE_HZ && src_rate % TARGET_SAMPLE_RATE_HZ == 0 {
                Some((src_rate / TARGET_SAMPLE_RATE_HZ) as usize)
            } else {
                None
            };

        let (taps, num_phases) = if int_factor.is_some() {
            (RESAMPLER_INT_TAPS, 1)
        } else {
            (RESAMPLER_POLY_TAPS, RESAMPLER_NUM_PHASES)
        };

        // Passband cutoff well below the target Nyquist (8 kHz) so transition band ends before aliasing.
        let min_nyquist_ratio = (f64::from(TARGET_SAMPLE_RATE_HZ) / f64::from(src_rate)).min(1.0);
        let cutoff = 0.425 * min_nyquist_ratio; // ~6.8 kHz for 44.1/48/96 kHz -> 16 kHz
        let half = (taps - 1) as f64 * 0.5;
        let denom = (taps - 1) as f64;
        let mut coeffs = Vec::with_capacity(num_phases * taps);

        for p in 0..num_phases {
            let frac = if num_phases == 1 {
                0.0
            } else {
                (p as f64 + 0.5) / (num_phases as f64)
            };
            let phase_start = coeffs.len();
            let mut sum = 0.0f64;
            for k in 0..taps {
                let m = (k as f64) - (half + frac);
                let sinc = if m.abs() < 1e-12 {
                    2.0 * cutoff
                } else {
                    (2.0 * std::f64::consts::PI * cutoff * m).sin() / (std::f64::consts::PI * m)
                };
                // Blackman window centered on `half + frac` (clamped smoothly to `[0, 1]`).
                let u = ((k as f64 - frac) / denom).clamp(0.0, 1.0);
                let window = 0.42 - 0.5 * (2.0 * std::f64::consts::PI * u).cos()
                    + 0.08 * (4.0 * std::f64::consts::PI * u).cos();
                let v = sinc * window;
                sum += v;
                coeffs.push(v as f32);
            }
            if sum.abs() > 1e-12 {
                let inv = (1.0 / sum) as f32;
                for c in &mut coeffs[phase_start..phase_start + taps] {
                    *c *= inv;
                }
            }
        }

        Self {
            src_rate,
            int_factor,
            int_phase: 0,
            taps,
            num_phases,
            phase: 0.0,
            step: f64::from(src_rate) / f64::from(TARGET_SAMPLE_RATE_HZ),
            coeffs,
            history_work: vec![0.0; taps - 1],
            mono_scratch: Vec::with_capacity(2048),
            hpf,
        }
    }

    fn push_packet(
        &mut self,
        data: &[u8],
        frames: usize,
        fmt: NativeFormatInfo,
        is_silent: bool,
        out_f32: &mut Vec<f32>,
    ) {
        out_f32.clear();
        if frames == 0 {
            return;
        }
        self.mono_scratch.clear();
        self.mono_scratch.reserve(frames);

        if is_silent {
            self.mono_scratch.resize(frames, 0.0);
        } else {
            let inv_ch = 1.0_f32 / (fmt.channels as f32);
            match fmt.kind {
                NativeSampleKind::F32 => {
                    for f in 0..frames {
                        let base = f * fmt.block_align;
                        let mut sum = 0.0_f32;
                        for ch in 0..fmt.channels {
                            let off = base + ch * 4;
                            if off + 4 <= data.len() {
                                sum += f32::from_le_bytes([
                                    data[off],
                                    data[off + 1],
                                    data[off + 2],
                                    data[off + 3],
                                ]);
                            }
                        }
                        self.mono_scratch.push(sum * inv_ch);
                    }
                }
                NativeSampleKind::I16 => {
                    for f in 0..frames {
                        let base = f * fmt.block_align;
                        let mut sum = 0.0_f32;
                        for ch in 0..fmt.channels {
                            let off = base + ch * 2;
                            if off + 2 <= data.len() {
                                let s = i16::from_le_bytes([data[off], data[off + 1]]);
                                sum += f32::from(s) / 32_768.0;
                            }
                        }
                        self.mono_scratch.push(sum * inv_ch);
                    }
                }
                NativeSampleKind::I32 => {
                    for f in 0..frames {
                        let base = f * fmt.block_align;
                        let mut sum = 0.0_f32;
                        for ch in 0..fmt.channels {
                            let off = base + ch * 4;
                            if off + 4 <= data.len() {
                                let s = i32::from_le_bytes([
                                    data[off],
                                    data[off + 1],
                                    data[off + 2],
                                    data[off + 3],
                                ]);
                                sum += (s as f32) / 2_147_483_648.0;
                            }
                        }
                        self.mono_scratch.push(sum * inv_ch);
                    }
                }
                NativeSampleKind::I24Packed => {
                    for f in 0..frames {
                        let base = f * fmt.block_align;
                        let mut sum = 0.0_f32;
                        for ch in 0..fmt.channels {
                            let off = base + ch * 3;
                            if off + 3 <= data.len() {
                                let raw = i32::from_le_bytes([
                                    0,
                                    data[off],
                                    data[off + 1],
                                    data[off + 2],
                                ]) >> 8;
                                sum += (raw as f32) / 8_388_608.0;
                            }
                        }
                        self.mono_scratch.push(sum * inv_ch);
                    }
                }
            }
        }

        if self.src_rate == TARGET_SAMPLE_RATE_HZ {
            out_f32.reserve(self.mono_scratch.len());
            for &s in &self.mono_scratch {
                out_f32.push(self.hpf.process(s));
            }
            return;
        }

        // `history_work` starts holding the previous `taps - 1` samples; appending the packet
        // gives `taps - 1 + frames` contiguous samples so every FIR window stays in bounds.
        let hist_len = self.taps - 1;
        self.history_work.extend_from_slice(&self.mono_scratch);
        let len = self.mono_scratch.len();
        let taps = self.taps;

        if let Some(factor) = self.int_factor {
            let coeffs = &self.coeffs[..taps];
            out_f32.reserve(len / factor + 1);
            let mut idx = self.int_phase;
            while idx < len {
                let win = &self.history_work[idx..idx + taps];
                let mut acc = 0.0f32;
                for (&x, &h) in win.iter().zip(coeffs.iter()) {
                    acc += x * h;
                }
                out_f32.push(self.hpf.process(acc));
                idx += factor;
            }
            self.int_phase = idx - len;
        } else {
            let len_f = len as f64;
            let num_phases = self.num_phases;
            out_f32.reserve((len_f / self.step).ceil() as usize + 1);
            while self.phase < len_f {
                let i0 = self.phase.floor() as usize;
                let frac = self.phase - (i0 as f64);
                let p = ((frac * num_phases as f64) as usize).min(num_phases - 1);
                let coeffs = &self.coeffs[p * taps..(p + 1) * taps];
                let win = &self.history_work[i0..i0 + taps];
                let mut acc = 0.0f32;
                for (&x, &h) in win.iter().zip(coeffs.iter()) {
                    acc += x * h;
                }
                out_f32.push(self.hpf.process(acc));
                self.phase += self.step;
            }
            self.phase -= len_f;
        }

        // Retain the last `taps - 1` samples seamlessly for the next DMA packet.
        self.history_work.drain(..len);
        debug_assert_eq!(self.history_work.len(), hist_len);
    }
}

struct ComInitGuard {
    uninit: bool,
}

impl ComInitGuard {
    fn init_mta() -> Self {
        // SAFETY: Initializing COM MTA on this dedicated worker thread; harmless if already MTA.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self { uninit: hr.is_ok() }
    }
}

impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.uninit {
            // SAFETY: Paired with `CoInitializeEx` on this same worker thread.
            unsafe { CoUninitialize() };
        }
    }
}

struct CoTaskMemWfx(*mut WAVEFORMATEX);

impl Drop for CoTaskMemWfx {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Allocated by `IAudioClient::GetMixFormat`.
            unsafe { CoTaskMemFree(Some(self.0.cast())) };
        }
    }
}

fn append_f32_as_pcm16(samples: &[f32], pcm_out: &mut Vec<u8>) {
    pcm_out.reserve(samples.len() * 2);
    for &s in samples {
        let q = (s * 32_767.0).clamp(-32_768.0, 32_767.0).round() as i16;
        pcm_out.extend_from_slice(&q.to_le_bytes());
    }
}

fn drain_wasapi_packets(
    capture_client: &IAudioCaptureClient,
    fmt: NativeFormatInfo,
    resampler: &mut Resampler16k,
    f32_buf: &mut Vec<f32>,
    stream_cb: &mut Option<StreamChunkHandler>,
    pcm_out: &mut Vec<u8>,
    retain_pcm: bool,
) -> Result<(), DesktopError> {
    // SAFETY: Caller holds a started `IAudioCaptureClient`; `GetBuffer`/`ReleaseBuffer` are paired.
    loop {
        let packet_frames = unsafe { capture_client.GetNextPacketSize() }.map_err(|e| {
            DesktopError::PlatformError {
                operation: "IAudioCaptureClient::GetNextPacketSize",
                detail: e.to_string(),
            }
        })?;
        if packet_frames == 0 {
            break;
        }
        let mut data_ptr: *mut u8 = std::ptr::null_mut();
        let mut num_frames = 0u32;
        let mut flags = 0u32;
        // SAFETY: Valid stack out-pointers passed to `GetBuffer`, paired immediately with `ReleaseBuffer`.
        unsafe { capture_client.GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None) }
            .map_err(|e| DesktopError::PlatformError {
                operation: "IAudioCaptureClient::GetBuffer",
                detail: e.to_string(),
            })?;

        let is_silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0 || data_ptr.is_null();
        let frames = num_frames as usize;
        let byte_len = frames.saturating_mul(fmt.block_align);
        let slice = if is_silent || byte_len == 0 {
            &[]
        } else {
            // SAFETY: `GetBuffer` guarantees `num_frames * block_align` readable bytes until `ReleaseBuffer`.
            unsafe { std::slice::from_raw_parts(data_ptr, byte_len) }
        };

        resampler.push_packet(slice, frames, fmt, is_silent, f32_buf);
        // SAFETY: `num_frames` matches the immediately preceding `GetBuffer` acquisition.
        let _ = unsafe { capture_client.ReleaseBuffer(num_frames) };

        if !f32_buf.is_empty() {
            if let Some(cb) = stream_cb.as_mut() {
                cb(f32_buf);
            }
            if retain_pcm {
                append_f32_as_pcm16(f32_buf, pcm_out);
            }
        }
    }
    Ok(())
}

fn capture_wasapi(
    stop_flag: &AtomicBool,
    stop_event: SharedEventHandle,
    stream_cb: &mut Option<StreamChunkHandler>,
    retain_pcm: bool,
    ready_tx: &mpsc::Sender<Result<(), DesktopError>>,
) -> Result<Vec<u8>, DesktopError> {
    let _com = ComInitGuard::init_mta();

    // SAFETY: Standard Win32 CoreAudio device enumeration on initialized MTA thread.
    let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
    }
    .map_err(|e| DesktopError::PlatformError {
        operation: "MMDeviceEnumerator",
        detail: e.to_string(),
    })?;
    let device =
        unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) }.map_err(|e| {
            DesktopError::PlatformError {
                operation: "GetDefaultAudioEndpoint",
                detail: e.to_string(),
            }
        })?;

    // Request 20ms event-driven native buffer (hardware engine picks optimal endpoint period <= 10ms).
    // Attempt `AudioCategory_Speech` + `AUDCLNT_STREAMOPTIONS_RAW` first to bypass OEM noise gates
    // that clip leading /s/, /f/, /t/ consonants; fall back cleanly if the driver rejects RAW mode.
    let buffer_duration_100ns = 200_000_i64;
    let init_modes: [(bool, AUDCLNT_STREAMOPTIONS); 3] = [
        (true, AUDCLNT_STREAMOPTIONS_RAW),
        (true, AUDCLNT_STREAMOPTIONS_NONE),
        (false, AUDCLNT_STREAMOPTIONS_NONE),
    ];
    let mut init_ok: Option<(IAudioClient, CoTaskMemWfx, NativeFormatInfo)> = None;
    let mut last_init_err: Option<DesktopError> = None;

    for (set_props, options) in init_modes {
        let client: IAudioClient = match unsafe { device.Activate(CLSCTX_ALL, None) } {
            Ok(c) => c,
            Err(e) => {
                last_init_err = Some(DesktopError::PlatformError {
                    operation: "IMMDevice::Activate(IAudioClient)",
                    detail: e.to_string(),
                });
                continue;
            }
        };
        if set_props && let Ok(client2) = client.cast::<IAudioClient2>() {
            let props = AudioClientProperties {
                cbSize: size_of::<AudioClientProperties>() as u32,
                bIsOffload: false.into(),
                eCategory: AudioCategory_Speech,
                Options: options,
            };
            // SAFETY: `props` has `cbSize` set to the exact struct size and lives for this call.
            if let Err(err) = unsafe { client2.SetClientProperties(&props) } {
                tracing::debug!(?options, error = %err, "IAudioClient2::SetClientProperties rejected");
                if options == AUDCLNT_STREAMOPTIONS_RAW {
                    continue;
                }
            }
        }
        let wfx_raw = match unsafe { client.GetMixFormat() } {
            Ok(p) => p,
            Err(e) => {
                last_init_err = Some(DesktopError::PlatformError {
                    operation: "IAudioClient::GetMixFormat",
                    detail: e.to_string(),
                });
                continue;
            }
        };
        let wfx_guard = CoTaskMemWfx(wfx_raw);
        let fmt = match inspect_waveformat(wfx_raw) {
            Ok(f) => f,
            Err(e) => {
                last_init_err = Some(e);
                continue;
            }
        };
        match unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                buffer_duration_100ns,
                0,
                wfx_raw,
                None,
            )
        } {
            Ok(()) => {
                tracing::debug!(
                    set_props,
                    raw_capture = (options == AUDCLNT_STREAMOPTIONS_RAW),
                    sample_rate = fmt.sample_rate,
                    channels = fmt.channels,
                    "WASAPI capture initialized"
                );
                init_ok = Some((client, wfx_guard, fmt));
                break;
            }
            Err(e) => {
                tracing::debug!(?options, error = %e, "WASAPI Initialize failed; trying fallback");
                last_init_err = Some(DesktopError::PlatformError {
                    operation: "IAudioClient::Initialize",
                    detail: e.to_string(),
                });
            }
        }
    }

    let (audio_client, _wfx_guard, fmt) = init_ok.ok_or_else(|| {
        last_init_err.unwrap_or_else(|| DesktopError::PlatformError {
            operation: "IAudioClient::Initialize",
            detail: "all WASAPI capture initialization modes failed".to_string(),
        })
    })?;

    let audio_event = SharedEventHandle::create_auto_reset()?;
    struct EventCloseGuard(SharedEventHandle);
    impl Drop for EventCloseGuard {
        fn drop(&mut self) {
            self.0.close();
        }
    }
    let _audio_event_guard = EventCloseGuard(audio_event);

    unsafe { audio_client.SetEventHandle(audio_event.as_handle()) }.map_err(|e| {
        DesktopError::PlatformError {
            operation: "IAudioClient::SetEventHandle",
            detail: e.to_string(),
        }
    })?;

    let capture_client: IAudioCaptureClient =
        unsafe { audio_client.GetService() }.map_err(|e| DesktopError::PlatformError {
            operation: "IAudioClient::GetService(IAudioCaptureClient)",
            detail: e.to_string(),
        })?;

    unsafe { audio_client.Start() }.map_err(|e| DesktopError::PlatformError {
        operation: "IAudioClient::Start",
        detail: e.to_string(),
    })?;

    // Signal initialization success only after native stream started cleanly!
    let _ = ready_tx.send(Ok(()));

    let mut resampler = Resampler16k::new(fmt.sample_rate);
    let mut f32_buf = Vec::with_capacity(2048);
    let mut pcm_out = if retain_pcm {
        Vec::with_capacity(TARGET_SAMPLE_RATE_HZ as usize * 2 * 4)
    } else {
        Vec::new()
    };
    let wait_handles = [stop_event.as_handle(), audio_event.as_handle()];
    let mut loop_err: Option<DesktopError> = None;

    while !stop_flag.load(Ordering::Acquire) {
        // SAFETY: Both event handles are valid until after this loop terminates.
        let wait_res = unsafe { WaitForMultipleObjects(&wait_handles, false, INFINITE) };
        if wait_res == WAIT_OBJECT_0 || stop_flag.load(Ordering::Acquire) {
            break;
        }
        if wait_res != WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
            loop_err = Some(DesktopError::PlatformError {
                operation: "WaitForMultipleObjects(WASAPI)",
                detail: format!("unexpected wait result 0x{:08x}", wait_res.0),
            });
            break;
        }
        if let Err(err) = drain_wasapi_packets(
            &capture_client,
            fmt,
            &mut resampler,
            &mut f32_buf,
            stream_cb,
            &mut pcm_out,
            retain_pcm,
        ) {
            loop_err = Some(err);
            break;
        }
    }

    if loop_err.is_none() {
        // Drain any final queued samples without blocking before stopping.
        let _ = drain_wasapi_packets(
            &capture_client,
            fmt,
            &mut resampler,
            &mut f32_buf,
            stream_cb,
            &mut pcm_out,
            retain_pcm,
        );
    }

    // SAFETY: `audio_client` was successfully started above.
    unsafe {
        let _ = audio_client.Stop();
    }
    if let Some(err) = loop_err {
        return Err(err);
    }
    Ok(pcm_out)
}

fn capture_winmm_event(
    stop_flag: &AtomicBool,
    stop_event: SharedEventHandle,
    stream_cb: &mut Option<StreamChunkHandler>,
    retain_pcm: bool,
    ready_tx: Option<&mpsc::Sender<Result<(), DesktopError>>>,
) -> Result<Vec<u8>, DesktopError> {
    const BUF_COUNT: usize = 4;
    const BUF_BYTES: usize = 16_000 * 2 / 50; // 20ms = 320 samples = 640 bytes

    let wave_event = match SharedEventHandle::create_auto_reset() {
        Ok(ev) => ev,
        Err(err) => {
            if let Some(tx) = ready_tx {
                let _ = tx.send(Err(DesktopError::PlatformError {
                    operation: "CreateEventW(WinMM)",
                    detail: err.to_string(),
                }));
            }
            return Err(err);
        }
    };
    struct EventGuard(SharedEventHandle);
    impl Drop for EventGuard {
        fn drop(&mut self) {
            self.0.close();
        }
    }
    let _wave_guard = EventGuard(wave_event);

    let wfx = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: TARGET_CHANNELS,
        nSamplesPerSec: TARGET_SAMPLE_RATE_HZ,
        nAvgBytesPerSec: TARGET_SAMPLE_RATE_HZ * u32::from(TARGET_CHANNELS) * 2,
        nBlockAlign: TARGET_CHANNELS * 2,
        wBitsPerSample: TARGET_BITS_PER_SAMPLE,
        cbSize: 0,
    };

    let mut h_wave_in = HWAVEIN::default();
    // SAFETY: Opening default WinMM mapper with `CALLBACK_EVENT` signaling `wave_event`.
    let rc = unsafe {
        waveInOpen(
            Some(&mut h_wave_in),
            u32::MAX, // WAVE_MAPPER
            &wfx,
            Some(wave_event.0),
            Some(0),
            CALLBACK_EVENT,
        )
    };
    if rc != 0 {
        let err = DesktopError::PlatformError {
            operation: "waveInOpen",
            detail: format!("MMRESULT={rc}"),
        };
        if let Some(tx) = ready_tx {
            let _ = tx.send(Err(DesktopError::PlatformError {
                operation: "waveInOpen",
                detail: format!("MMRESULT={rc}"),
            }));
        }
        return Err(err);
    }

    struct WaveInGuard {
        handle: HWAVEIN,
        headers: Box<[WAVEHDR]>,
        buffers: Box<[[u8; BUF_BYTES]]>,
    }
    impl Drop for WaveInGuard {
        fn drop(&mut self) {
            // SAFETY: Reset returns all queued buffers to the app before unpreparing and closing
            // the WinMM handle, preventing driver-facing use-after-free on `headers`/`buffers`.
            unsafe {
                let _ = waveInStop(self.handle);
                let _ = waveInReset(self.handle);
                for hdr in &mut *self.headers {
                    let _ = waveInUnprepareHeader(self.handle, hdr, size_of::<WAVEHDR>() as u32);
                }
                let _ = waveInClose(self.handle);
            }
        }
    }

    let mut guard = WaveInGuard {
        handle: h_wave_in,
        headers: (0..BUF_COUNT)
            .map(|_| WAVEHDR::default())
            .collect::<Vec<_>>()
            .into_boxed_slice(),
        buffers: vec![[0u8; BUF_BYTES]; BUF_COUNT].into_boxed_slice(),
    };

    for (hdr, buf) in guard.headers.iter_mut().zip(guard.buffers.iter_mut()) {
        hdr.lpData = windows::core::PSTR(buf.as_mut_ptr());
        hdr.dwBufferLength = BUF_BYTES as u32;
    }

    for hdr in &mut *guard.headers {
        // SAFETY: `hdr` and its pinned `lpData` slice live inside `guard` until after unprepare.
        let prep = unsafe { waveInPrepareHeader(guard.handle, hdr, size_of::<WAVEHDR>() as u32) };
        if prep != 0 {
            let err = DesktopError::PlatformError {
                operation: "waveInPrepareHeader",
                detail: format!("MMRESULT={prep}"),
            };
            if let Some(tx) = ready_tx {
                let _ = tx.send(Err(DesktopError::PlatformError {
                    operation: "waveInPrepareHeader",
                    detail: format!("MMRESULT={prep}"),
                }));
            }
            return Err(err);
        }
        let add = unsafe { waveInAddBuffer(guard.handle, hdr, size_of::<WAVEHDR>() as u32) };
        if add != 0 {
            let err = DesktopError::PlatformError {
                operation: "waveInAddBuffer",
                detail: format!("MMRESULT={add}"),
            };
            if let Some(tx) = ready_tx {
                let _ = tx.send(Err(DesktopError::PlatformError {
                    operation: "waveInAddBuffer",
                    detail: format!("MMRESULT={add}"),
                }));
            }
            return Err(err);
        }
    }

    let start_rc = unsafe { waveInStart(guard.handle) };
    if start_rc != 0 {
        let err = DesktopError::PlatformError {
            operation: "waveInStart",
            detail: format!("MMRESULT={start_rc}"),
        };
        if let Some(tx) = ready_tx {
            let _ = tx.send(Err(DesktopError::PlatformError {
                operation: "waveInStart",
                detail: format!("MMRESULT={start_rc}"),
            }));
        }
        return Err(err);
    }

    if let Some(tx) = ready_tx {
        let _ = tx.send(Ok(()));
    }

    let mut pcm_out = if retain_pcm {
        Vec::with_capacity(TARGET_SAMPLE_RATE_HZ as usize * 2 * 4)
    } else {
        Vec::new()
    };
    let mut f32_buf = Vec::with_capacity(BUF_BYTES / 2);
    let mut hpf = HighPass80Hz::new(f64::from(TARGET_SAMPLE_RATE_HZ));
    let wait_handles = [stop_event.as_handle(), wave_event.as_handle()];
    let mut wait_err: Option<DesktopError> = None;

    while !stop_flag.load(Ordering::Acquire) {
        let wait_res = unsafe { WaitForMultipleObjects(&wait_handles, false, INFINITE) };
        if wait_res == WAIT_OBJECT_0 || stop_flag.load(Ordering::Acquire) {
            break;
        }
        if wait_res != WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
            wait_err = Some(DesktopError::PlatformError {
                operation: "WaitForMultipleObjects(WinMM)",
                detail: format!("unexpected wait result 0x{:08x}", wait_res.0),
            });
            break;
        }
        for i in 0..guard.headers.len() {
            if (guard.headers[i].dwFlags & WHDR_DONE) != 0 {
                let recorded = (guard.headers[i].dwBytesRecorded as usize).min(BUF_BYTES);
                if recorded > 0 {
                    let bytes = &guard.buffers[i][..recorded];
                    f32_buf.clear();
                    for pair in bytes.chunks_exact(2) {
                        let sample = i16::from_le_bytes([pair[0], pair[1]]);
                        f32_buf.push(hpf.process(f32::from(sample) / 32_768.0));
                    }
                    if retain_pcm {
                        append_f32_as_pcm16(&f32_buf, &mut pcm_out);
                    }
                    if let Some(cb) = stream_cb.as_mut() {
                        cb(&f32_buf);
                    }
                }
                guard.headers[i].dwFlags &= !WHDR_DONE;
                guard.headers[i].dwBytesRecorded = 0;
                unsafe {
                    let _ = waveInAddBuffer(
                        guard.handle,
                        &mut guard.headers[i],
                        size_of::<WAVEHDR>() as u32,
                    );
                }
            }
        }
    }

    unsafe {
        let _ = waveInStop(guard.handle);
    }
    for i in 0..guard.headers.len() {
        if (guard.headers[i].dwFlags & WHDR_DONE) != 0 {
            let recorded = (guard.headers[i].dwBytesRecorded as usize).min(BUF_BYTES);
            if recorded > 0 {
                let bytes = &guard.buffers[i][..recorded];
                f32_buf.clear();
                for pair in bytes.chunks_exact(2) {
                    let sample = i16::from_le_bytes([pair[0], pair[1]]);
                    f32_buf.push(hpf.process(f32::from(sample) / 32_768.0));
                }
                if retain_pcm {
                    append_f32_as_pcm16(&f32_buf, &mut pcm_out);
                }
                if let Some(cb) = stream_cb.as_mut() {
                    cb(&f32_buf);
                }
            }
        }
    }
    if let Some(err) = wait_err {
        return Err(err);
    }
    Ok(pcm_out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_valid_pcm16_wav_header_and_resampler_preserves_length() {
        let pcm = vec![0u8; 320];
        let wav = encode_pcm16_wav(16_000, 1, &pcm);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 320);

        // Verify 48kHz stereo float -> 16kHz mono (exact 3:1 integer decimation).
        let fmt = NativeFormatInfo {
            sample_rate: 48_000,
            channels: 2,
            block_align: 8,
            kind: NativeSampleKind::F32,
        };
        let mut raw = Vec::new();
        for i in 0..480 {
            let v = (i as f32 / 480.0) * 0.5;
            raw.extend_from_slice(&v.to_le_bytes());
            raw.extend_from_slice(&v.to_le_bytes());
        }
        let mut resampler = Resampler16k::new(48_000);
        let mut out = Vec::new();
        resampler.push_packet(&raw, 480, fmt, false, &mut out);
        assert_eq!(out.len(), 160);
    }

    #[test]
    fn resampler_rejects_aliasing_on_odd_48k_and_44k_packets_and_attenuates_dc_rumble() {
        // 1. 48 kHz with 512-frame packets (not divisible by 3!) + 11 kHz ultrasonic tone must
        // stay >40 dB attenuated after the first ~30 ms filter warm-up (zero linear fallback).
        let fmt48 = NativeFormatInfo {
            sample_rate: 48_000,
            channels: 1,
            block_align: 4,
            kind: NativeSampleKind::F32,
        };
        let mut r48 = Resampler16k::new(48_000);
        let mut y48 = Vec::new();
        let mut out = Vec::new();
        for pkt in 0..6 {
            let base = pkt * 512;
            let mut raw = Vec::with_capacity(512 * 4);
            for i in 0..512 {
                let t = (base + i) as f64 / 48_000.0;
                let s = (0.5 * (2.0 * std::f64::consts::PI * 11_000.0 * t).sin()) as f32;
                raw.extend_from_slice(&s.to_le_bytes());
            }
            r48.push_packet(&raw, 512, fmt48, false, &mut out);
            y48.extend_from_slice(&out);
        }
        assert_eq!(y48.len(), 1024);
        let tail_rms_48 =
            (y48[256..].iter().map(|&s| s * s).sum::<f32>() / (y48.len() - 256) as f32).sqrt();
        assert!(
            tail_rms_48 < 0.004,
            "expected >40 dB 11 kHz rejection on odd 48 kHz packets, got rms={tail_rms_48}"
        );

        // 2. 44.1 kHz with 11 kHz tone must also stay >40 dB attenuated via polyphase FIR.
        let fmt44 = NativeFormatInfo {
            sample_rate: 44_100,
            channels: 1,
            block_align: 4,
            kind: NativeSampleKind::F32,
        };
        let mut r44 = Resampler16k::new(44_100);
        let mut y44 = Vec::new();
        for pkt in 0..8 {
            let base = pkt * 441;
            let mut raw = Vec::with_capacity(441 * 4);
            for i in 0..441 {
                let t = (base + i) as f64 / 44_100.0;
                let s = (0.5 * (2.0 * std::f64::consts::PI * 11_000.0 * t).sin()) as f32;
                raw.extend_from_slice(&s.to_le_bytes());
            }
            r44.push_packet(&raw, 441, fmt44, false, &mut out);
            y44.extend_from_slice(&out);
        }
        let tail_rms_44 =
            (y44[256..].iter().map(|&s| s * s).sum::<f32>() / (y44.len() - 256) as f32).sqrt();
        assert!(
            tail_rms_44 < 0.004,
            "expected >40 dB 11 kHz rejection on 44.1 kHz packets, got rms={tail_rms_44}"
        );

        // 3. 80 Hz HPF kills constant DC offset while passing 1 kHz speech energy near unity.
        let mut hpf = HighPass80Hz::new(16_000.0);
        let mut last_dc = 0.0f32;
        for _ in 0..4_000 {
            last_dc = hpf.process(0.25);
        }
        assert!(
            last_dc.abs() < 1e-4,
            "expected DC offset removed, got {last_dc}"
        );
        let mut speech_sq = 0.0f32;
        for i in 0..1_600 {
            let t = i as f64 / 16_000.0;
            let y = hpf.process((0.5 * (2.0 * std::f64::consts::PI * 1_000.0 * t).sin()) as f32);
            if i >= 800 {
                speech_sq += y * y;
            }
        }
        let speech_rms = (speech_sq / 800.0).sqrt();
        assert!(
            speech_rms > 0.34,
            "expected 1 kHz tone preserved (~0.354 rms), got {speech_rms}"
        );
    }

    #[test]
    fn event_driven_mic_recorder_smoke_if_present() {
        if microphone_device_count() > 0 {
            let rec_res = MicRecorder::start();
            assert!(
                rec_res.is_ok(),
                "mic recorder starts cleanly: {:?}",
                rec_res.as_ref().err()
            );
            if let Ok(rec) = rec_res {
                std::thread::sleep(std::time::Duration::from_millis(60));
                let stop_res = rec.stop();
                assert!(
                    stop_res.is_ok(),
                    "mic recorder stops cleanly: {:?}",
                    stop_res.as_ref().err()
                );
                if let Ok(wav) = stop_res {
                    assert!(wav.len() >= 44);
                }
            }
        }
    }
}
