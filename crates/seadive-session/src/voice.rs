use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use seadive_intelligence::{
    LocalMoonshineStt, LocalTranscriptionStats, MoonshineStreamSession, SILERO_VAD_MIN_BYTES,
    SileroVadSession, SpeakerRmsEma, VAD_CHUNK_SAMPLES, VadEvent, VoiceActivityTracker,
    download_moonshine_medium_model, download_silero_vad_model, is_valid_model_file,
    missing_moonshine_model_files, slice_peak, slice_rms,
};
use seadive_runtime::CancelToken;
use seadive_windows::{
    MicRecorder, NotchHandle, NotchStatus, microphone_device_count,
    pin_current_thread_to_primary_p_core,
};

use crate::controller::{SessionEvent, SessionState};

const MAX_CONSECUTIVE_VAD_ERRORS: u32 = 5;
const LOCAL_PREWARM_COOLDOWN_MS: u64 = 15_000;
const HF_PRE_ROLL_FRAMES: usize = 7; // 224 ms (vs old 320 ms)
const HF_ONSET_FRAMES: usize = 3; // 96 ms
const HF_SILENCE_FRAMES: usize = 11; // 352 ms breath tolerance
const HF_TAIL_FORWARD_FRAMES: usize = 3; // 96 ms release kept for unvoiced stops
const HF_SPEC_FINISH_AT_SILENCE: usize = 4; // 128 ms -> 224 ms overlapped with VAD hangover
const PTT_AGC_WARMUP_SAMPLES: usize = 2_560; // 160 ms
const PTT_CHUNK_POOL_SIZE: usize = 128;

fn try_claim_prewarm_slot(last_ms: &AtomicU64, now_ms: u64, cooldown_ms: u64) -> bool {
    let mut prev = last_ms.load(Ordering::Acquire);
    loop {
        if prev != 0 && now_ms >= prev && now_ms.saturating_sub(prev) < cooldown_ms {
            return false;
        }
        match last_ms.compare_exchange_weak(prev, now_ms, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return true,
            Err(actual) => prev = actual,
        }
    }
}

fn current_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(1)
}

fn new_hands_free_tracker() -> VoiceActivityTracker {
    // 3 * 32ms onset (96ms), 11 * 32ms trailing silence (352ms, 224ms overlapped via speculative finish),
    // 7 * 32ms pre-roll (224ms preserves plosives without excessive dead air).
    VoiceActivityTracker::new(0.5, HF_ONSET_FRAMES, HF_SILENCE_FRAMES, HF_PRE_ROLL_FRAMES)
        .with_exit_threshold(0.35)
}

fn stt_epoch_is_current(epoch: u64, current: &AtomicU64) -> bool {
    epoch == current.load(Ordering::Acquire)
}

fn current_stt_epoch(current: &AtomicU64) -> u64 {
    current.load(Ordering::Acquire)
}

fn bump_stt_epoch(current: &AtomicU64) -> u64 {
    current.fetch_add(1, Ordering::AcqRel).wrapping_add(1)
}

fn collect_desktop_bias_titles() -> Vec<String> {
    let mut titles = Vec::new();
    if let Ok(fg) = seadive_windows::active_window() {
        if !fg.title.is_empty() {
            titles.push(fg.title);
        }
        if let Some(proc_name) = fg.process_name {
            titles.push(proc_name);
        }
    }
    if let Ok(wins) = seadive_windows::enumerate_windows() {
        for w in wins.into_iter().take(16) {
            if !w.title.is_empty() {
                titles.push(w.title);
            }
            if let Some(proc_name) = w.process_name {
                titles.push(proc_name);
            }
        }
    }
    titles
}

fn emit_stt_stats(tx: &Sender<SessionEvent>, generation: u64, stats: LocalTranscriptionStats) {
    let trimmed = stats.transcript.trim().to_string();
    if trimmed.is_empty() {
        let _ = tx.send(SessionEvent::VoiceSilence {
            audio_duration_ms: stats.audio_duration_ms,
            inference_ms: stats.inference_ms,
            load_ms: None,
            hands_free_gen: Some(generation),
        });
    } else {
        let _ = tx.send(SessionEvent::VoiceTranscript {
            text: trimmed,
            audio_duration_ms: stats.audio_duration_ms,
            inference_ms: stats.inference_ms,
            load_ms: None,
            hands_free_gen: Some(generation),
        });
    }
}

/// Active incremental push-to-talk streaming session overlapping Moonshine encoding with speech.
pub(crate) struct PushToTalkStream {
    pub(crate) worker: JoinHandle<anyhow::Result<LocalTranscriptionStats>>,
    pub(crate) dropped_chunks: Arc<AtomicBool>,
    pub(crate) abort: Arc<AtomicBool>,
}

/// Background continuous English voice listener (`MicRecorder::start_stream_only` + Silero VAD + Moonshine).
pub struct HandsFreeRuntime {
    stop: Arc<AtomicBool>,
    muted: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    audio_level: Arc<AtomicU32>,
    vad_worker: Option<JoinHandle<()>>,
    stt_worker: Option<JoinHandle<()>>,
    recorder: Option<MicRecorder>,
}

impl HandsFreeRuntime {
    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::SeqCst);
        if muted {
            self.audio_level.store(0.0f32.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
        if paused {
            self.audio_level.store(0.0f32.to_bits(), Ordering::Relaxed);
        }
    }

    #[cfg(test)]
    pub(crate) fn dummy_for_test() -> (Self, Arc<AtomicBool>, Arc<AtomicBool>) {
        let muted = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        (
            Self {
                stop: Arc::new(AtomicBool::new(false)),
                muted: Arc::clone(&muted),
                paused: Arc::clone(&paused),
                audio_level: Arc::new(AtomicU32::new(0)),
                vad_worker: None,
                stt_worker: None,
                recorder: None,
            },
            muted,
            paused,
        )
    }
}

impl std::fmt::Debug for HandsFreeRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HandsFreeRuntime").finish_non_exhaustive()
    }
}

impl Drop for HandsFreeRuntime {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.recorder.take();
        if let Some(worker) = self.vad_worker.take() {
            let _ = worker.join();
        }
        if let Some(worker) = self.stt_worker.take() {
            let _ = worker.join();
        }
    }
}

pub fn drop_hands_free_async(runtime: HandsFreeRuntime) {
    let _ = std::thread::Builder::new()
        .name("seadive-hf-drop".to_string())
        .spawn(move || drop(runtime));
}

fn try_send_with_retry<T>(
    tx: &mpsc::SyncSender<T>,
    mut msg: T,
    stop: &AtomicBool,
    attempts: usize,
) -> bool {
    for _ in 0..attempts {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        match tx.try_send(msg) {
            Ok(()) => return true,
            Err(mpsc::TrySendError::Full(returned)) => {
                msg = returned;
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(mpsc::TrySendError::Disconnected(_)) => return false,
        }
    }
    false
}

/// Downloads (if missing) or preloads the local CPU Moonshine Medium model asynchronously.
pub fn prepare_moonshine_model(
    rt: &Arc<tokio::runtime::Runtime>,
    state: &mut SessionState,
    ev_tx: Sender<SessionEvent>,
) {
    if state.is_busy() || state.recording.is_some() {
        state.push_log("Wait for current operation before preparing Moonshine model.");
        return;
    }
    let model_dir = state.stt_model_dir.clone();
    if missing_moonshine_model_files(&model_dir).is_empty() {
        if state.local_stt.is_some() {
            state.push_log("Moonshine Medium CPU is already downloaded and loaded.");
            return;
        }
        let threads = state.stt_threads;
        let ready_dir = model_dir.clone();
        let cancel = CancelToken::new();
        state.stt_cancel = Some(cancel.clone());
        state.stt_loading = true;
        state.stage = "LOADING STT".to_string();
        state.push_log(format!(
            "Preloading Moonshine Medium CPU ({threads} threads) from {}...",
            model_dir.display()
        ));
        rt.spawn(async move {
            let loaded = tokio::task::spawn_blocking(move || {
                LocalMoonshineStt::load_cpu(&model_dir, threads)
            })
            .await;
            if cancel.is_cancelled() {
                return;
            }
            match loaded {
                Ok(Ok(stt)) => {
                    let _ = ev_tx.send(SessionEvent::VoiceSttLoaded(stt));
                    let _ = ev_tx.send(SessionEvent::VoiceModelReady(ready_dir));
                }
                Ok(Err(err)) => {
                    let _ = ev_tx.send(SessionEvent::VoiceError {
                        error: err.to_string(),
                        hands_free_gen: None,
                    });
                }
                Err(err) => {
                    let _ = ev_tx.send(SessionEvent::VoiceError {
                        error: err.to_string(),
                        hands_free_gen: None,
                    });
                }
            }
        });
        return;
    }

    let cancel = CancelToken::new();
    state.stt_cancel = Some(cancel.clone());
    state.downloading_stt = true;
    state.stage = "DOWNLOADING STT".to_string();
    state.push_log(format!(
        "Downloading Moonshine Medium CPU (~257 MiB) to {}...",
        model_dir.display()
    ));
    rt.spawn(async move {
        match download_moonshine_medium_model(&model_dir, &cancel).await {
            Ok(path) => {
                if !cancel.is_cancelled() {
                    let _ = ev_tx.send(SessionEvent::VoiceModelReady(path));
                }
            }
            Err(err) => {
                if !cancel.is_cancelled() {
                    let _ = ev_tx.send(SessionEvent::VoiceError {
                        error: err.to_string(),
                        hands_free_gen: None,
                    });
                }
            }
        }
    });
}

/// Toggles continuous English Hands-Free mode (`Silero VAD v6.3` + `Moonshine CPU` + notch).
pub fn toggle_hands_free_mode(
    rt: &Arc<tokio::runtime::Runtime>,
    state: &mut SessionState,
    ev_tx: Sender<SessionEvent>,
) {
    if state.hands_free_enabled {
        state.stop_hands_free();
        state.refresh_system_metrics();
        state.push_log("[F7] Hands-Free English OFF — microphone closed (0% background CPU).");
        return;
    }

    if state.recording.is_some() || state.transcribing || state.downloading_stt || state.stt_loading
    {
        state.push_log("Finish active recording or STT transfer before toggling Hands-Free mode.");
        return;
    }
    if state.local_stt.is_none() && !missing_moonshine_model_files(&state.stt_model_dir).is_empty()
    {
        state.stt_ready = false;
        state.push_log(format!(
            "Moonshine English model not installed at {}. Press [F3] first (~257 MiB).",
            state.stt_model_dir.display()
        ));
        return;
    }
    if state.mic_devices == 0 {
        state.mic_devices = microphone_device_count();
    }
    if state.mic_devices == 0 {
        state.push_log("No microphone detected — cannot enable Hands-Free mode.");
        return;
    }

    state.hands_free_gen = state.hands_free_gen.wrapping_add(1);
    let generation = state.hands_free_gen;
    let cancel = CancelToken::new();
    state.hands_free_cancel = Some(cancel.clone());
    state.hands_free_enabled = true;
    state.hands_free_muted = false;
    state.hands_free_paused = false;
    state.voice_auto_paused = false;
    state
        .hands_free_audio_level
        .store(0.0f32.to_bits(), Ordering::Relaxed);
    state.stage = "LOADING HANDS-FREE".to_string();
    if state.hands_free_notch.is_none() {
        let notch_tx = ev_tx.clone();
        match NotchHandle::spawn(Arc::clone(&state.hands_free_audio_level), move |action| {
            let _ = notch_tx.send(SessionEvent::Notch(action));
        }) {
            Ok(handle) => state.hands_free_notch = Some(handle),
            Err(err) => state.push_log(format!("Floating notch unavailable: {err}")),
        }
    }
    state.set_notch("Starting Hands-Free...", NotchStatus::Thinking, false);
    state
        .push_log("Starting [F7] Hands-Free English (Moonshine CPU + Silero VAD v6.3 1.19 MiB)...");

    let cached_stt = state.local_stt.clone();
    let model_dir = state.stt_model_dir.clone();
    let threads = state.stt_threads;
    let vad_path = state.vad_model_path.clone();
    let warm_provider = Arc::clone(&state.warm_provider_slot);
    let rt_handle = rt.handle().clone();
    let audio_level = Arc::clone(&state.hands_free_audio_level);

    rt.spawn(async move {
        if !is_valid_model_file(&vad_path, SILERO_VAD_MIN_BYTES)
            && let Err(err) = download_silero_vad_model(&vad_path, &cancel).await
        {
            if !cancel.is_cancelled() {
                let _ = ev_tx.send(SessionEvent::VoiceError {
                    error: format!("Silero VAD v6.3 download failed: {err}"),
                    hands_free_gen: Some(generation),
                });
            }
            return;
        }
        if cancel.is_cancelled() {
            return;
        }

        let load_tx = ev_tx.clone();
        let worker_tx = ev_tx.clone();
        let startup_cancel = cancel.clone();
        let started = tokio::task::spawn_blocking(move || -> anyhow::Result<HandsFreeRuntime> {
            enum HandsFreeSttMsg {
                Begin {
                    epoch: u64,
                    initial: Vec<f32>,
                    noise_floor_rms: f32,
                    onset_rms: f32,
                    onset_peak: f32,
                    prior_speaker_rms: Option<f32>,
                },
                Frame {
                    epoch: u64,
                    frame: Box<[f32; VAD_CHUNK_SAMPLES]>,
                    vad_prob: f32,
                },
                FlushEncoder {
                    epoch: u64,
                },
                SpeculativeFinish {
                    epoch: u64,
                    spec_id: u64,
                    cancel: Arc<AtomicBool>,
                },
                AbortSpeculative {
                    epoch: u64,
                    spec_id: u64,
                    held_frames: Vec<[f32; VAD_CHUNK_SAMPLES]>,
                },
                CommitSpeculative {
                    epoch: u64,
                    spec_id: u64,
                },
                Finish {
                    epoch: u64,
                },
                Cancel,
            }

            let stt = if let Some(existing) = cached_stt {
                existing
            } else {
                let engine = LocalMoonshineStt::load_cpu(&model_dir, threads)?;
                if startup_cancel.is_cancelled() {
                    anyhow::bail!("hands-free startup cancelled");
                }
                let _ = load_tx.send(SessionEvent::VoiceSttLoaded(Arc::clone(&engine)));
                engine
            };
            if startup_cancel.is_cancelled() {
                anyhow::bail!("hands-free startup cancelled");
            }
            let mut vad = SileroVadSession::load(&vad_path)?;
            if startup_cancel.is_cancelled() {
                anyhow::bail!("hands-free startup cancelled");
            }
            // Seed active-window Trie shallow fusion immediately on startup.
            let initial_bias = collect_desktop_bias_titles();
            stt.update_keyterm_bias(&initial_bias);

            let stop = Arc::new(AtomicBool::new(false));
            let muted = Arc::new(AtomicBool::new(false));
            let paused = Arc::new(AtomicBool::new(false));
            let stream_epoch = Arc::new(AtomicU64::new(0));

            let (frame_tx, frame_rx) = mpsc::sync_channel::<[f32; VAD_CHUNK_SAMPLES]>(64);
            let mut pending = Vec::with_capacity(VAD_CHUNK_SAMPLES * 2);
            let recorder = MicRecorder::start_stream_only(move |chunk: &[f32]| {
                pending.extend_from_slice(chunk);
                while pending.len() >= VAD_CHUNK_SAMPLES {
                    let mut frame = [0.0f32; VAD_CHUNK_SAMPLES];
                    frame.copy_from_slice(&pending[..VAD_CHUNK_SAMPLES]);
                    pending.drain(..VAD_CHUNK_SAMPLES);
                    let _ = frame_tx.try_send(frame);
                }
            })?;

            let (stt_msg_tx, stt_msg_rx) = mpsc::sync_channel::<HandsFreeSttMsg>(128);
            let stt_stop = Arc::clone(&stop);
            let stt_epoch = Arc::clone(&stream_epoch);
            let stt_tx = worker_tx.clone();
            let stt_bias_handle = Arc::clone(&stt);
            let stt_worker = std::thread::Builder::new()
                .name("seadive-handsfree-stt".to_string())
                .spawn(move || {
                    // Pin worker #0 strictly to pool[0]'s single CPU Set ID so ORT workers 1..n
                    // never collide with the calling thread while spinning.
                    pin_current_thread_to_primary_p_core(true);

                    let mut active_stream: Option<(u64, MoonshineStreamSession)> = None;
                    let mut pending_spec: Option<(u64, u64, LocalTranscriptionStats)> = None;
                    while !stt_stop.load(Ordering::Relaxed) {
                        match stt_msg_rx.recv_timeout(Duration::from_millis(80)) {
                            Ok(HandsFreeSttMsg::Begin {
                                epoch,
                                initial,
                                noise_floor_rms,
                                onset_rms,
                                onset_peak,
                                prior_speaker_rms,
                            }) => {
                                if !stt_epoch_is_current(epoch, &stt_epoch) {
                                    continue;
                                }
                                active_stream = None;
                                pending_spec = None;
                                match stt.start_stream_prefiltered() {
                                    Ok(mut stream) => {
                                        stream.seed_agc(
                                            noise_floor_rms,
                                            onset_rms,
                                            onset_peak,
                                            prior_speaker_rms,
                                        );
                                        if let Err(err) = stream.push_samples(&initial) {
                                            let _ = stt_tx.send(SessionEvent::VoiceError {
                                                error: err.to_string(),
                                                hands_free_gen: Some(generation),
                                            });
                                        } else if stt_epoch_is_current(epoch, &stt_epoch) {
                                            active_stream = Some((epoch, stream));
                                        }
                                    }
                                    Err(err) => {
                                        let _ = stt_tx.send(SessionEvent::VoiceError {
                                            error: err.to_string(),
                                            hands_free_gen: Some(generation),
                                        });
                                    }
                                }
                            }
                            Ok(HandsFreeSttMsg::Frame {
                                epoch,
                                frame,
                                vad_prob,
                            }) => {
                                if !stt_epoch_is_current(epoch, &stt_epoch) {
                                    active_stream = None;
                                    pending_spec = None;
                                    continue;
                                }
                                if let Some((active_epoch, stream)) = active_stream.as_mut()
                                    && *active_epoch == epoch
                                {
                                    stream.observe_speech_frame(frame.as_slice(), vad_prob);
                                    if let Err(err) = stream.push_samples(frame.as_slice()) {
                                        active_stream = None;
                                        pending_spec = None;
                                        let _ = stt_tx.send(SessionEvent::VoiceError {
                                            error: err.to_string(),
                                            hands_free_gen: Some(generation),
                                        });
                                    }
                                }
                            }
                            Ok(HandsFreeSttMsg::FlushEncoder { epoch }) => {
                                if stt_epoch_is_current(epoch, &stt_epoch)
                                    && let Some((active_epoch, stream)) = active_stream.as_mut()
                                    && *active_epoch == epoch
                                {
                                    let _ = stream.flush_encoder();
                                }
                            }
                            Ok(HandsFreeSttMsg::SpeculativeFinish {
                                epoch,
                                spec_id,
                                cancel,
                            }) => {
                                if !stt_epoch_is_current(epoch, &stt_epoch)
                                    || cancel.load(Ordering::Relaxed)
                                {
                                    continue;
                                }
                                if let Some((active_epoch, stream)) = active_stream.as_mut()
                                    && *active_epoch == epoch
                                {
                                    match stream.finish_speculative(&cancel) {
                                        Ok(Some(stats)) => {
                                            if stt_epoch_is_current(epoch, &stt_epoch)
                                                && !cancel.load(Ordering::Relaxed)
                                            {
                                                pending_spec = Some((epoch, spec_id, stats));
                                            } else {
                                                stream.rollback_speculative();
                                            }
                                        }
                                        Ok(None) => {
                                            // Rolled back cleanly inside `finish_speculative`.
                                        }
                                        Err(err) => {
                                            let _ = stt_tx.send(SessionEvent::VoiceError {
                                                error: err.to_string(),
                                                hands_free_gen: Some(generation),
                                            });
                                        }
                                    }
                                }
                            }
                            Ok(HandsFreeSttMsg::AbortSpeculative {
                                epoch,
                                spec_id,
                                held_frames,
                            }) => {
                                if pending_spec
                                    .as_ref()
                                    .is_some_and(|(e, s, _)| *e == epoch && *s == spec_id)
                                {
                                    pending_spec = None;
                                }
                                if !stt_epoch_is_current(epoch, &stt_epoch) {
                                    active_stream = None;
                                    continue;
                                }
                                if let Some((active_epoch, stream)) = active_stream.as_mut()
                                    && *active_epoch == epoch
                                {
                                    stream.rollback_speculative();
                                    for f in held_frames {
                                        if let Err(err) = stream.push_samples(&f) {
                                            active_stream = None;
                                            let _ = stt_tx.send(SessionEvent::VoiceError {
                                                error: err.to_string(),
                                                hands_free_gen: Some(generation),
                                            });
                                            break;
                                        }
                                    }
                                }
                            }
                            Ok(HandsFreeSttMsg::CommitSpeculative { epoch, spec_id }) => {
                                if !stt_epoch_is_current(epoch, &stt_epoch) {
                                    active_stream = None;
                                    pending_spec = None;
                                    continue;
                                }
                                if let Some((pe, ps, stats)) = pending_spec.take()
                                    && pe == epoch
                                    && ps == spec_id
                                {
                                    if let Some((_, mut stream)) = active_stream.take() {
                                        stream.commit_speculative();
                                    }
                                    emit_stt_stats(&stt_tx, generation, stats);
                                } else if let Some((active_epoch, stream)) = active_stream.take()
                                    && active_epoch == epoch
                                {
                                    match stream.finish() {
                                        Ok(stats) => {
                                            if stt_epoch_is_current(epoch, &stt_epoch) {
                                                emit_stt_stats(&stt_tx, generation, stats);
                                            }
                                        }
                                        Err(err) => {
                                            let _ = stt_tx.send(SessionEvent::VoiceError {
                                                error: err.to_string(),
                                                hands_free_gen: Some(generation),
                                            });
                                        }
                                    }
                                }
                            }
                            Ok(HandsFreeSttMsg::Finish { epoch }) => {
                                pending_spec = None;
                                if !stt_epoch_is_current(epoch, &stt_epoch) {
                                    active_stream = None;
                                    continue;
                                }
                                if let Some((active_epoch, stream)) = active_stream.take()
                                    && active_epoch == epoch
                                {
                                    match stream.finish() {
                                        Ok(stats) => {
                                            if stt_epoch_is_current(epoch, &stt_epoch) {
                                                emit_stt_stats(&stt_tx, generation, stats);
                                            }
                                        }
                                        Err(err) => {
                                            let _ = stt_tx.send(SessionEvent::VoiceError {
                                                error: err.to_string(),
                                                hands_free_gen: Some(generation),
                                            });
                                        }
                                    }
                                }
                            }
                            Ok(HandsFreeSttMsg::Cancel) => {
                                active_stream = None;
                                pending_spec = None;
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    }
                })?;

            let worker_stop = Arc::clone(&stop);
            let vad_muted = Arc::clone(&muted);
            let vad_paused = Arc::clone(&paused);
            let vad_epoch = Arc::clone(&stream_epoch);
            let vad_audio_level = Arc::clone(&audio_level);
            let vad_tx = worker_tx;
            let vad_worker = std::thread::Builder::new()
                .name("seadive-handsfree".to_string())
                .spawn(move || {
                    // Deliberately NOT pinned to the P-core MLAS inference pool so Silero VAD
                    // (~0.4% of one core) runs freely on E-cores without evicting decoder cache lines.
                    let mut tracker = new_hands_free_tracker();
                    let mut speaker_ema = SpeakerRmsEma::new();
                    let mut held_silence: Vec<[f32; VAD_CHUNK_SAMPLES]> =
                        Vec::with_capacity(HF_SILENCE_FRAMES);
                    let mut spec_seq = 0u64;
                    let mut active_spec: Option<(u64, Arc<AtomicBool>)> = None;
                    let last_local_prewarm_ms = AtomicU64::new(0);
                    let mut active_epoch = 0u64;
                    let mut was_blocked = false;
                    let mut consecutive_vad_errors = 0u32;

                    while !worker_stop.load(Ordering::Relaxed) {
                        match frame_rx.recv_timeout(Duration::from_millis(80)) {
                            Ok(frame) => {
                                let blocked = vad_muted.load(Ordering::Acquire)
                                    || vad_paused.load(Ordering::Acquire);
                                if blocked {
                                    if !was_blocked || tracker.is_in_speech() {
                                        if let Some((_, spec_cancel)) = active_spec.take() {
                                            spec_cancel.store(true, Ordering::Relaxed);
                                        }
                                        held_silence.clear();
                                        active_epoch = bump_stt_epoch(&vad_epoch);
                                        tracker = new_hands_free_tracker();
                                        vad.reset();
                                        let _ = stt_msg_tx.try_send(HandsFreeSttMsg::Cancel);
                                    }
                                    vad_audio_level.store(0.0f32.to_bits(), Ordering::Relaxed);
                                    was_blocked = true;
                                    continue;
                                }
                                if was_blocked {
                                    vad.reset();
                                    was_blocked = false;
                                }

                                let rms = slice_rms(&frame);
                                vad_audio_level.store(rms.to_bits(), Ordering::Relaxed);

                                let was_in_speech = tracker.is_in_speech();
                                let prob = match vad.infer_prob(&frame) {
                                    Ok(p) => {
                                        consecutive_vad_errors = 0;
                                        p
                                    }
                                    Err(err) => {
                                        consecutive_vad_errors =
                                            consecutive_vad_errors.saturating_add(1);
                                        if consecutive_vad_errors == MAX_CONSECUTIVE_VAD_ERRORS {
                                            let _ = vad_tx.send(SessionEvent::VoiceError {
                                                error: format!(
                                                    "Silero VAD inference failed repeatedly: {err}"
                                                ),
                                                hands_free_gen: Some(generation),
                                            });
                                        }
                                        0.0
                                    }
                                };
                                speaker_ema.observe_frame(&frame, prob);

                                match tracker.push_frame(&frame, prob) {
                                    Some(VadEvent::SpeechStart) => {
                                        held_silence.clear();
                                        active_spec = None;
                                        let maybe_provider = warm_provider
                                            .read()
                                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                                            .clone();
                                        if let Some(provider) = maybe_provider {
                                            rt_handle.spawn(async move {
                                                provider.warm_connection().await;
                                            });
                                        }
                                        if try_claim_prewarm_slot(
                                            &last_local_prewarm_ms,
                                            current_epoch_ms(),
                                            LOCAL_PREWARM_COOLDOWN_MS,
                                        ) {
                                            let bias_stt = Arc::clone(&stt_bias_handle);
                                            rt_handle.spawn_blocking(move || {
                                                seadive_windows::warm_shell_caches();
                                                let titles = collect_desktop_bias_titles();
                                                bias_stt.update_keyterm_bias(&titles);
                                            });
                                        }
                                        active_epoch = current_stt_epoch(&vad_epoch);
                                        let initial = tracker.active_samples_slice().to_vec();
                                        let onset_len =
                                            (HF_ONSET_FRAMES * VAD_CHUNK_SAMPLES).min(initial.len());
                                        let pre_roll_end = initial.len() - onset_len;
                                        let noise_floor_rms = slice_rms(&initial[..pre_roll_end]);
                                        let onset_slice = &initial[pre_roll_end..];
                                        let onset_rms = slice_rms(onset_slice);
                                        let onset_peak = slice_peak(onset_slice);

                                        if try_send_with_retry(
                                            &stt_msg_tx,
                                            HandsFreeSttMsg::Begin {
                                                epoch: active_epoch,
                                                initial,
                                                noise_floor_rms,
                                                onset_rms,
                                                onset_peak,
                                                prior_speaker_rms: speaker_ema.value(),
                                            },
                                            &worker_stop,
                                            25,
                                        ) {
                                            let _ = vad_tx.send(
                                                SessionEvent::HandsFreeSpeechStarted { generation },
                                            );
                                        } else {
                                            active_epoch = bump_stt_epoch(&vad_epoch);
                                            tracker = new_hands_free_tracker();
                                            let _ = vad_tx.send(SessionEvent::VoiceError {
                                                error: "STT worker queue saturated; utterance skipped"
                                                    .to_string(),
                                                hands_free_gen: Some(generation),
                                            });
                                        }
                                    }
                                    Some(VadEvent::UtteranceComplete(_)) => {
                                        // Discard held silence frames 4..11 to eliminate ghost insertions!
                                        held_silence.clear();
                                        let msg = if let Some((spec_id, _)) = active_spec.take() {
                                            HandsFreeSttMsg::CommitSpeculative {
                                                epoch: active_epoch,
                                                spec_id,
                                            }
                                        } else {
                                            HandsFreeSttMsg::Finish {
                                                epoch: active_epoch,
                                            }
                                        };
                                        if !try_send_with_retry(&stt_msg_tx, msg, &worker_stop, 25)
                                        {
                                            active_epoch = bump_stt_epoch(&vad_epoch);
                                            let _ = stt_msg_tx.try_send(HandsFreeSttMsg::Cancel);
                                            let _ = vad_tx.send(SessionEvent::VoiceError {
                                                error: "STT worker queue saturated; could not finish utterance"
                                                    .to_string(),
                                                hands_free_gen: Some(generation),
                                            });
                                        }
                                    }
                                    None => {
                                        if !was_in_speech {
                                            continue;
                                        }
                                        let sil = tracker.consecutive_silence_frames();
                                        if sil == 0 {
                                            // Speech resumed! Abort any in-flight speculative finish and
                                            // flush held pause frames so natural cadence is preserved.
                                            if let Some((spec_id, spec_cancel)) = active_spec.take()
                                            {
                                                spec_cancel.store(true, Ordering::Relaxed);
                                                let held_frames = std::mem::take(&mut held_silence);
                                                let _ = try_send_with_retry(
                                                    &stt_msg_tx,
                                                    HandsFreeSttMsg::AbortSpeculative {
                                                        epoch: active_epoch,
                                                        spec_id,
                                                        held_frames,
                                                    },
                                                    &worker_stop,
                                                    10,
                                                );
                                            } else if !held_silence.is_empty() {
                                                for h in held_silence.drain(..) {
                                                    let _ = try_send_with_retry(
                                                        &stt_msg_tx,
                                                        HandsFreeSttMsg::Frame {
                                                            epoch: active_epoch,
                                                            frame: Box::new(h),
                                                            vad_prob: 0.0,
                                                        },
                                                        &worker_stop,
                                                        5,
                                                    );
                                                }
                                            }
                                            if !try_send_with_retry(
                                                &stt_msg_tx,
                                                HandsFreeSttMsg::Frame {
                                                    epoch: active_epoch,
                                                    frame: Box::new(frame),
                                                    vad_prob: prob,
                                                },
                                                &worker_stop,
                                                5,
                                            ) {
                                                active_epoch = bump_stt_epoch(&vad_epoch);
                                                tracker = new_hands_free_tracker();
                                                let _ = stt_msg_tx.try_send(HandsFreeSttMsg::Cancel);
                                                let _ = vad_tx.send(SessionEvent::VoiceError {
                                                    error: "STT worker queue saturated; utterance aborted"
                                                        .to_string(),
                                                    hands_free_gen: Some(generation),
                                                });
                                            }
                                        } else if sil <= HF_TAIL_FORWARD_FRAMES {
                                            // Forward only the first 96 ms (3 frames) of trailing silence
                                            // to preserve unvoiced stops (/t/, /k/, /p/, /s/).
                                            let _ = try_send_with_retry(
                                                &stt_msg_tx,
                                                HandsFreeSttMsg::Frame {
                                                    epoch: active_epoch,
                                                    frame: Box::new(frame),
                                                    vad_prob: prob,
                                                },
                                                &worker_stop,
                                                5,
                                            );
                                            if sil == 1 {
                                                let _ = stt_msg_tx.try_send(
                                                    HandsFreeSttMsg::FlushEncoder {
                                                        epoch: active_epoch,
                                                    },
                                                );
                                            }
                                        } else {
                                            // Acoustic-tail holdback: retain frames 4..11 locally.
                                            held_silence.push(frame);
                                            if sil == HF_SPEC_FINISH_AT_SILENCE {
                                                spec_seq = spec_seq.wrapping_add(1);
                                                let spec_id = spec_seq;
                                                let spec_cancel = Arc::new(AtomicBool::new(false));
                                                active_spec =
                                                    Some((spec_id, Arc::clone(&spec_cancel)));
                                                let _ = stt_msg_tx.try_send(
                                                    HandsFreeSttMsg::SpeculativeFinish {
                                                        epoch: active_epoch,
                                                        spec_id,
                                                        cancel: spec_cancel,
                                                    },
                                                );
                                            } else if sil == 5 {
                                                let bias_stt = Arc::clone(&stt_bias_handle);
                                                rt_handle.spawn_blocking(move || {
                                                    let titles = collect_desktop_bias_titles();
                                                    bias_stt.update_keyterm_bias(&titles);
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => {
                                if !worker_stop.load(Ordering::Relaxed) {
                                    let _ = vad_tx.send(SessionEvent::VoiceError {
                                        error: "Microphone capture stopped unexpectedly; toggle Hands-Free off and on."
                                            .to_string(),
                                        hands_free_gen: Some(generation),
                                    });
                                }
                                break;
                            }
                        }
                    }
                    vad_audio_level.store(0.0f32.to_bits(), Ordering::Relaxed);
                })?;

            Ok(HandsFreeRuntime {
                stop,
                muted,
                paused,
                audio_level,
                vad_worker: Some(vad_worker),
                stt_worker: Some(stt_worker),
                recorder: Some(recorder),
            })
        })
        .await;

        match started {
            Ok(Ok(runtime)) => {
                if cancel.is_cancelled() {
                    drop_hands_free_async(runtime);
                } else {
                    let _ = ev_tx.send(SessionEvent::HandsFreeStarted {
                        generation,
                        runtime: Box::new(runtime),
                    });
                }
            }
            Ok(Err(err)) => {
                if !cancel.is_cancelled() {
                    let _ = ev_tx.send(SessionEvent::VoiceError {
                        error: err.to_string(),
                        hands_free_gen: Some(generation),
                    });
                }
            }
            Err(err) => {
                if !cancel.is_cancelled() {
                    let _ = ev_tx.send(SessionEvent::VoiceError {
                        error: err.to_string(),
                        hands_free_gen: Some(generation),
                    });
                }
            }
        }
    });
}

/// Starts or stops push-to-talk `[F2]` voice capture (or pauses active execution in Hands-Free).
pub fn toggle_voice_capture(
    rt: &Arc<tokio::runtime::Runtime>,
    state: &mut SessionState,
    ev_tx: Sender<SessionEvent>,
) {
    if state.transcribing || state.downloading_stt || state.stt_loading {
        state.push_log("Wait for voice transcription/download to finish.");
        return;
    }
    state.last_voice_activity = Instant::now();

    if state.hands_free_enabled && state.recording.is_none() {
        if state.hands_free_runtime.is_none() {
            state.push_log("Hands-Free English [F7] is still starting — wait a moment.");
            return;
        }
        if state.hands_free_muted || state.hands_free_paused {
            state.push_log(
                "Hands-Free is currently muted/paused — unmute/resume on the notch or press [F7] to turn Hands-Free off.",
            );
            return;
        }
        if let Some(ctrl) = &state.running_control {
            if !ctrl.is_paused() {
                ctrl.pause();
                state.voice_auto_paused = true;
            }
            state.stage = "PAUSED (HANDS-FREE)".to_string();
            state.set_notch(
                "Paused — speak your steering command.",
                NotchStatus::Paused,
                false,
            );
            state.push_log("Task paused — speak your English steering command directly.");
        } else {
            state.push_log("Hands-Free English [F7] is active — just speak your command.");
        }
        return;
    }

    if let Some(recorder) = state.recording.take() {
        let ptt_stream = state.recording_stream.take();
        state.recording_started = None;
        state.stage = "TRANSCRIBING (CPU)".to_string();
        state.transcribing = true;
        let cached_stt = state.local_stt.clone();
        let model_dir = state.stt_model_dir.clone();
        let threads = state.stt_threads;
        state.push_log(if ptt_stream.is_some() {
            "Stopping mic capture and finishing streamed Moonshine CPU decode..."
        } else if cached_stt.is_some() {
            "Stopping mic capture and running Moonshine CPU..."
        } else {
            "Stopping mic capture, loading Moonshine CPU model, and transcribing..."
        });
        rt.spawn(async move {
            let load_tx = ev_tx.clone();
            let result = tokio::task::spawn_blocking(move || -> anyhow::Result<SessionEvent> {
                let wav = recorder.stop()?;
                if let Some(stream) = ptt_stream {
                    let overflowed = stream.dropped_chunks.load(Ordering::Relaxed);
                    if overflowed {
                        stream.abort.store(true, Ordering::Release);
                    }
                    let join_res = stream.worker.join();
                    if !overflowed && let Ok(Ok(stats)) = join_res {
                        if stats.transcript.trim().is_empty() {
                            return Ok(SessionEvent::VoiceSilence {
                                audio_duration_ms: stats.audio_duration_ms,
                                inference_ms: stats.inference_ms,
                                load_ms: None,
                                hands_free_gen: None,
                            });
                        }
                        return Ok(SessionEvent::VoiceTranscript {
                            text: stats.transcript,
                            audio_duration_ms: stats.audio_duration_ms,
                            inference_ms: stats.inference_ms,
                            load_ms: None,
                            hands_free_gen: None,
                        });
                    }
                }
                let (stt, load_ms) = if let Some(existing) = cached_stt {
                    (existing, None)
                } else {
                    let load_started = Instant::now();
                    let engine = LocalMoonshineStt::load_cpu(&model_dir, threads)?;
                    let elapsed = load_started.elapsed().as_millis() as u64;
                    let _ = load_tx.send(SessionEvent::VoiceSttLoaded(Arc::clone(&engine)));
                    (engine, Some(elapsed))
                };
                let stats = stt.transcribe_wav_prefiltered_with_stats(&wav)?;
                if stats.transcript.trim().is_empty() {
                    Ok(SessionEvent::VoiceSilence {
                        audio_duration_ms: stats.audio_duration_ms,
                        inference_ms: stats.inference_ms,
                        load_ms,
                        hands_free_gen: None,
                    })
                } else {
                    Ok(SessionEvent::VoiceTranscript {
                        text: stats.transcript,
                        audio_duration_ms: stats.audio_duration_ms,
                        inference_ms: stats.inference_ms,
                        load_ms,
                        hands_free_gen: None,
                    })
                }
            })
            .await;

            match result {
                Ok(Ok(ev)) => {
                    let _ = ev_tx.send(ev);
                }
                Ok(Err(err)) => {
                    let _ = ev_tx.send(SessionEvent::VoiceError {
                        error: err.to_string(),
                        hands_free_gen: None,
                    });
                }
                Err(err) => {
                    let _ = ev_tx.send(SessionEvent::VoiceError {
                        error: err.to_string(),
                        hands_free_gen: None,
                    });
                }
            }
        });
    } else {
        if state.local_stt.is_none()
            && !missing_moonshine_model_files(&state.stt_model_dir).is_empty()
        {
            state.stt_ready = false;
            state.push_log(format!(
                "Moonshine model not installed at {}. Press [F3] or run `seadive voice download` (~257 MiB).",
                state.stt_model_dir.display()
            ));
            return;
        }
        state.stt_ready = true;
        if let Some(provider) = state.shared_provider.clone() {
            rt.spawn(async move {
                provider.warm_connection().await;
            });
        }
        let steering_active = state.running_control.is_some();
        let mut paused_by_ptt = false;
        if let Some(ctrl) = &state.running_control
            && !ctrl.is_paused()
        {
            ctrl.pause();
            paused_by_ptt = true;
            state.voice_auto_paused = true;
        }
        let start_res = if let Some(stt) = state.local_stt.clone() {
            // Zero-alloc recycled slab pool avoids per-10ms heap allocation on the DMA capture thread.
            let (chunk_tx, chunk_rx) = mpsc::sync_channel::<Vec<f32>>(PTT_CHUNK_POOL_SIZE);
            let (recycle_tx, recycle_rx) = mpsc::sync_channel::<Vec<f32>>(PTT_CHUNK_POOL_SIZE);
            for _ in 0..PTT_CHUNK_POOL_SIZE {
                let _ = recycle_tx.try_send(Vec::with_capacity(512));
            }
            let dropped = Arc::new(AtomicBool::new(false));
            let dropped_cb = Arc::clone(&dropped);
            let abort = Arc::new(AtomicBool::new(false));
            let abort_worker = Arc::clone(&abort);
            let abort_cb = Arc::clone(&abort);
            let titles = collect_desktop_bias_titles();
            let bias_stt = Arc::clone(&stt);
            rt.spawn_blocking(move || {
                bias_stt.update_keyterm_bias(&titles);
            });
            let worker = std::thread::Builder::new()
                .name("seadive-ptt-stream".to_string())
                .spawn(move || -> anyhow::Result<LocalTranscriptionStats> {
                    // Pin worker #0 strictly to pool[0]'s single CPU Set ID.
                    pin_current_thread_to_primary_p_core(true);

                    let mut stream = stt.start_stream_prefiltered()?;
                    // Buffer the first 160 ms before pushing chunk 0 so causal AGC seeds cleanly.
                    let mut warmup = Vec::with_capacity(PTT_AGC_WARMUP_SAMPLES + 512);
                    let mut agc_seeded = false;
                    while let Ok(mut chunk) = chunk_rx.recv() {
                        if abort_worker.load(Ordering::Acquire) {
                            anyhow::bail!("push-to-talk stream aborted due to overflow");
                        }
                        if !agc_seeded {
                            warmup.extend_from_slice(&chunk);
                            chunk.clear();
                            let _ = recycle_tx.try_send(chunk);
                            if warmup.len() >= PTT_AGC_WARMUP_SAMPLES {
                                let rms = slice_rms(&warmup);
                                let peak = slice_peak(&warmup);
                                stream.seed_agc(0.0, rms, peak, None);
                                stream.push_samples(&warmup)?;
                                warmup.clear();
                                agc_seeded = true;
                            }
                        } else {
                            let res = stream.push_samples(&chunk);
                            chunk.clear();
                            let _ = recycle_tx.try_send(chunk);
                            res?;
                        }
                    }
                    if abort_worker.load(Ordering::Acquire) {
                        anyhow::bail!("push-to-talk stream aborted due to overflow");
                    }
                    if !agc_seeded && !warmup.is_empty() {
                        stream.seed_agc(0.0, slice_rms(&warmup), slice_peak(&warmup), None);
                        stream.push_samples(&warmup)?;
                    }
                    Ok(stream.finish()?)
                });
            match worker {
                Ok(handle) => match MicRecorder::start_with_handler(move |chunk: &[f32]| {
                    if chunk.is_empty() {
                        return;
                    }
                    let mut buf = recycle_rx
                        .try_recv()
                        .unwrap_or_else(|_| Vec::with_capacity(chunk.len()));
                    buf.clear();
                    buf.extend_from_slice(chunk);
                    if chunk_tx.try_send(buf).is_err() {
                        dropped_cb.store(true, Ordering::Relaxed);
                        abort_cb.store(true, Ordering::Release);
                    }
                }) {
                    Ok(rec) => Ok((
                        rec,
                        Some(PushToTalkStream {
                            worker: handle,
                            dropped_chunks: dropped,
                            abort,
                        }),
                    )),
                    Err(err) => {
                        abort.store(true, Ordering::Release);
                        let _ = handle.join();
                        Err(err)
                    }
                },
                Err(_) => MicRecorder::start().map(|r| (r, None)),
            }
        } else {
            MicRecorder::start().map(|r| (r, None))
        };

        match start_res {
            Ok((rec, stream)) => {
                state.recording = Some(rec);
                state.recording_stream = stream;
                state.recording_started = Some(Instant::now());
                state.stage = if steering_active {
                    "PAUSED (LISTENING)".to_string()
                } else {
                    "LISTENING".to_string()
                };
                state.push_log(if steering_active {
                    "Task paused — speak your context-aware steering prompt, then press [Enter] or [F2]."
                } else {
                    "Microphone active — speak your command, then press [F2] or [Enter]."
                });
            }
            Err(err) => {
                if paused_by_ptt
                    && let Some(ctrl) = &state.running_control
                    && !state.hands_free_paused
                {
                    ctrl.resume();
                    state.voice_auto_paused = false;
                }
                state.push_log(format!("Mic error: {err}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stt_epoch_invalidates_stale_queued_messages() {
        let epoch = AtomicU64::new(0);
        let first = bump_stt_epoch(&epoch);
        assert_eq!(first, 1);
        assert!(stt_epoch_is_current(first, &epoch));

        let cancelled = bump_stt_epoch(&epoch);
        assert_eq!(cancelled, 2);
        assert!(!stt_epoch_is_current(first, &epoch));
        assert!(stt_epoch_is_current(cancelled, &epoch));
    }

    #[test]
    fn next_utterance_keeps_epoch_valid_so_prior_finish_is_not_dropped() {
        let epoch = AtomicU64::new(0);
        let cancel_epoch = bump_stt_epoch(&epoch);
        let utterance1 = current_stt_epoch(&epoch);
        assert_eq!(utterance1, cancel_epoch);
        assert!(stt_epoch_is_current(utterance1, &epoch));

        let utterance2 = current_stt_epoch(&epoch);
        assert_eq!(utterance2, utterance1);
        assert!(stt_epoch_is_current(utterance1, &epoch));
        assert!(stt_epoch_is_current(utterance2, &epoch));

        let cancelled = bump_stt_epoch(&epoch);
        assert!(!stt_epoch_is_current(utterance1, &epoch));
        assert!(!stt_epoch_is_current(utterance2, &epoch));
        assert!(stt_epoch_is_current(cancelled, &epoch));
    }

    #[test]
    fn speculative_prewarm_slot_enforces_cooldown_and_prevents_duplicates() {
        let last = AtomicU64::new(0);
        assert!(try_claim_prewarm_slot(&last, 1_000, 15_000));
        assert!(!try_claim_prewarm_slot(&last, 10_000, 15_000));
        assert!(!try_claim_prewarm_slot(&last, 15_999, 15_000));
        assert!(try_claim_prewarm_slot(&last, 16_000, 15_000));
        assert!(try_claim_prewarm_slot(&last, 500, 15_000));
    }

    #[test]
    fn hands_free_tracker_uses_trimmed_preroll_and_tail_constants() {
        let mut tracker = new_hands_free_tracker();
        let frame = vec![0.05f32; VAD_CHUNK_SAMPLES];
        for _ in 0..10 {
            assert_eq!(tracker.push_frame(&frame, 0.05), None);
        }
        assert_eq!(tracker.push_frame(&frame, 0.8), None);
        assert_eq!(tracker.push_frame(&frame, 0.8), None);
        assert_eq!(tracker.push_frame(&frame, 0.8), Some(VadEvent::SpeechStart));
        assert_eq!(
            tracker.active_samples_slice().len(),
            (HF_PRE_ROLL_FRAMES + HF_ONSET_FRAMES) * VAD_CHUNK_SAMPLES
        );
    }
}
