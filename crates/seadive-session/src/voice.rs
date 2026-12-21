use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use seadive_intelligence::{
    LocalMoonshineStt, LocalTranscriptionStats, MoonshineStreamSession, SILERO_VAD_MIN_BYTES,
    SileroVadSession, VAD_CHUNK_SAMPLES, VadEvent, VoiceActivityTracker,
    download_moonshine_medium_model, download_silero_vad_model, is_valid_model_file,
    missing_moonshine_model_files,
};
use seadive_runtime::CancelToken;
use seadive_windows::{MicRecorder, NotchHandle, NotchStatus, microphone_device_count};

use crate::controller::{SessionEvent, SessionState};

const MAX_CONSECUTIVE_VAD_ERRORS: u32 = 5;
const LOCAL_PREWARM_COOLDOWN_MS: u64 = 15_000;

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
    VoiceActivityTracker::new(0.5, 3, 20, 10).with_exit_threshold(0.35)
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
    /// Toggles microphone ingestion without tearing down Moonshine or Silero VAD.
    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::SeqCst);
        if muted {
            self.audio_level.store(0.0f32.to_bits(), Ordering::Relaxed);
        }
    }

    /// Pauses or resumes voice activity detection without closing the floating notch.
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
        // Close the microphone stream first so the VAD worker exits and drops its utterance sender.
        self.recorder.take();
        if let Some(worker) = self.vad_worker.take() {
            let _ = worker.join();
        }
        if let Some(worker) = self.stt_worker.take() {
            let _ = worker.join();
        }
    }
}

/// Drops a [`HandsFreeRuntime`] on a detached helper thread so shutting down mic/VAD/STT workers
/// never stalls the UI event loop.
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

/// Toggles continuous English Hands-Free mode (`Silero VAD` + `Moonshine CPU` + floating notch).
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
    state.push_log("Starting [F7] Hands-Free English (Moonshine CPU + Silero VAD 2.10 MiB)...");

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
                    error: format!("Silero VAD download failed: {err}"),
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
                },
                Frame {
                    epoch: u64,
                    frame: Box<[f32; VAD_CHUNK_SAMPLES]>,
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
            let stop = Arc::new(AtomicBool::new(false));
            let muted = Arc::new(AtomicBool::new(false));
            let paused = Arc::new(AtomicBool::new(false));
            let stream_epoch = Arc::new(AtomicU64::new(0));

            let (frame_tx, frame_rx) = mpsc::sync_channel::<[f32; VAD_CHUNK_SAMPLES]>(64);
            let mut pending = Vec::with_capacity(VAD_CHUNK_SAMPLES * 2);
            // Stream-only mode prevents unbounded 32 KB/s PCM accumulation during continuous listening.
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
            let stt_worker = std::thread::Builder::new()
                .name("seadive-handsfree-stt".to_string())
                .spawn(move || {
                    let mut active_stream: Option<(u64, MoonshineStreamSession)> = None;
                    while !stt_stop.load(Ordering::Relaxed) {
                        match stt_msg_rx.recv_timeout(Duration::from_millis(80)) {
                            Ok(HandsFreeSttMsg::Begin { epoch, initial }) => {
                                if !stt_epoch_is_current(epoch, &stt_epoch) {
                                    continue;
                                }
                                active_stream = None;
                                match stt.start_stream_prefiltered() {
                                    Ok(mut stream) => {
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
                            Ok(HandsFreeSttMsg::Frame { epoch, frame }) => {
                                if !stt_epoch_is_current(epoch, &stt_epoch) {
                                    active_stream = None;
                                    continue;
                                }
                                if let Some((active_epoch, stream)) = active_stream.as_mut()
                                    && *active_epoch == epoch
                                    && let Err(err) = stream.push_samples(frame.as_slice())
                                {
                                    active_stream = None;
                                    let _ = stt_tx.send(SessionEvent::VoiceError {
                                        error: err.to_string(),
                                        hands_free_gen: Some(generation),
                                    });
                                }
                            }
                            Ok(HandsFreeSttMsg::Finish { epoch }) => {
                                if !stt_epoch_is_current(epoch, &stt_epoch) {
                                    active_stream = None;
                                    continue;
                                }
                                if let Some((active_epoch, stream)) = active_stream.take()
                                    && active_epoch == epoch
                                {
                                    match stream.finish() {
                                        Ok(stats) => {
                                            if !stt_epoch_is_current(epoch, &stt_epoch) {
                                                continue;
                                            }
                                            let trimmed = stats.transcript.trim().to_string();
                                            if trimmed.is_empty() {
                                                let _ = stt_tx.send(SessionEvent::VoiceSilence {
                                                    audio_duration_ms: stats.audio_duration_ms,
                                                    inference_ms: stats.inference_ms,
                                                    load_ms: None,
                                                    hands_free_gen: Some(generation),
                                                });
                                            } else {
                                                let _ =
                                                    stt_tx.send(SessionEvent::VoiceTranscript {
                                                        text: trimmed,
                                                        audio_duration_ms: stats.audio_duration_ms,
                                                        inference_ms: stats.inference_ms,
                                                        load_ms: None,
                                                        hands_free_gen: Some(generation),
                                                    });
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
                    let mut tracker = new_hands_free_tracker();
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

                                let sum_sq: f32 = frame.iter().map(|s| s * s).sum();
                                let rms = (sum_sq / frame.len() as f32).sqrt();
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
                                match tracker.push_frame(&frame, prob) {
                                    Some(VadEvent::SpeechStart) => {
                                        let maybe_provider = warm_provider
                                            .read()
                                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                                            .clone();
                                        if let Some(provider) = maybe_provider {
                                            rt_handle.spawn(async move {
                                                provider.warm_connection().await;
                                            });
                                        }
                                        // Local-only speculative pre-warm: refresh Start Menu / browser / window
                                        // caches during speech onset (zero LLM calls, zero actuation).
                                        if try_claim_prewarm_slot(
                                            &last_local_prewarm_ms,
                                            current_epoch_ms(),
                                            LOCAL_PREWARM_COOLDOWN_MS,
                                        ) {
                                            rt_handle.spawn_blocking(|| {
                                                seadive_windows::warm_shell_caches();
                                                let _ = seadive_windows::enumerate_windows();
                                            });
                                        }
                                        // Do NOT bump the cancellation epoch on normal utterance onset:
                                        // a previous utterance's queued Finish may still be decoding
                                        // and must not be discarded when the user speaks again quickly.
                                        active_epoch = current_stt_epoch(&vad_epoch);
                                        let initial = tracker.active_samples_slice().to_vec();
                                        if try_send_with_retry(
                                            &stt_msg_tx,
                                            HandsFreeSttMsg::Begin {
                                                epoch: active_epoch,
                                                initial,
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
                                        if !try_send_with_retry(
                                            &stt_msg_tx,
                                            HandsFreeSttMsg::Finish {
                                                epoch: active_epoch,
                                            },
                                            &worker_stop,
                                            25,
                                        ) {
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
                                        if was_in_speech
                                            && !try_send_with_retry(
                                                &stt_msg_tx,
                                                HandsFreeSttMsg::Frame {
                                                    epoch: active_epoch,
                                                    frame: Box::new(frame),
                                                },
                                                &worker_stop,
                                                5,
                                            )
                                        {
                                            active_epoch = bump_stt_epoch(&vad_epoch);
                                            tracker = new_hands_free_tracker();
                                            let _ = stt_msg_tx.try_send(HandsFreeSttMsg::Cancel);
                                            let _ = vad_tx.send(SessionEvent::VoiceError {
                                                error: "STT worker queue saturated; utterance aborted"
                                                    .to_string(),
                                                hands_free_gen: Some(generation),
                                            });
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
            let (chunk_tx, chunk_rx) = mpsc::sync_channel::<Vec<f32>>(128);
            let dropped = Arc::new(AtomicBool::new(false));
            let dropped_cb = Arc::clone(&dropped);
            let abort = Arc::new(AtomicBool::new(false));
            let abort_worker = Arc::clone(&abort);
            let abort_cb = Arc::clone(&abort);
            let worker = std::thread::Builder::new()
                .name("seadive-ptt-stream".to_string())
                .spawn(move || -> anyhow::Result<LocalTranscriptionStats> {
                    let mut stream = stt.start_stream_prefiltered()?;
                    while let Ok(chunk) = chunk_rx.recv() {
                        if abort_worker.load(Ordering::Acquire) {
                            anyhow::bail!("push-to-talk stream aborted due to overflow");
                        }
                        stream.push_samples(&chunk)?;
                    }
                    if abort_worker.load(Ordering::Acquire) {
                        anyhow::bail!("push-to-talk stream aborted due to overflow");
                    }
                    Ok(stream.finish()?)
                });
            match worker {
                Ok(handle) => match MicRecorder::start_with_handler(move |chunk: &[f32]| {
                    if !chunk.is_empty() && chunk_tx.try_send(chunk.to_vec()).is_err() {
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
    #[ignore = "requires local models and a Windows microphone"]
    fn live_hands_free_startup_and_shutdown_smoke() {
        let rt = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
        {
            Ok(rt) => Arc::new(rt),
            Err(err) => panic!("runtime build failed: {err}"),
        };
        let mut state = crate::controller::SessionState::new(
            &seadive_core::AppConfig::default(),
            Some("sk-test"),
            0,
            0,
            false,
            seadive_safety::ApprovalMode::Confirm,
        );
        let (tx, rx) = mpsc::channel();
        toggle_hands_free_mode(&rt, &mut state, tx.clone());
        let deadline = Instant::now() + Duration::from_secs(10);
        while state.hands_free_runtime.is_none() && Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(ev) => {
                    let _ = state.apply_event(ev);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        assert!(
            state.hands_free_runtime.is_some(),
            "hands-free never started; logs: {:?}",
            state.logs
        );
        state.stop_hands_free();
        assert!(!state.hands_free_enabled);
        std::thread::sleep(Duration::from_millis(100));
    }

    #[test]
    fn next_utterance_keeps_epoch_valid_so_prior_finish_is_not_dropped() {
        let epoch = AtomicU64::new(0);
        let cancel_epoch = bump_stt_epoch(&epoch);
        let utterance1 = current_stt_epoch(&epoch);
        assert_eq!(utterance1, cancel_epoch);
        assert!(stt_epoch_is_current(utterance1, &epoch));

        // A new utterance starts while utterance 1's Finish is still queued/decoding.
        let utterance2 = current_stt_epoch(&epoch);
        assert_eq!(utterance2, utterance1);
        assert!(
            stt_epoch_is_current(utterance1, &epoch),
            "starting a new utterance must not invalidate the previous finish"
        );
        assert!(stt_epoch_is_current(utterance2, &epoch));

        // Only explicit cancel/mute/pause resets bump the epoch and drop stale queued audio.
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
        // Clock jump backward should also permit re-warming rather than stalling forever.
        assert!(try_claim_prewarm_slot(&last, 500, 15_000));
    }
}
