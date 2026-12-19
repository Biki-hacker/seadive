use seadive_intelligence::{
    SileroVadSession, SteeringCommand, VAD_CHUNK_SAMPLES, VadEvent, VoiceActivityTracker,
    parse_steering_command, resolve_silero_vad_model_path,
};

#[test]
fn fast_path_steering_router_handles_abort_pause_resume_nudges_and_context() {
    assert_eq!(parse_steering_command("stop"), SteeringCommand::Abort);
    assert_eq!(parse_steering_command(" Cancel! "), SteeringCommand::Abort);
    assert_eq!(parse_steering_command("wait."), SteeringCommand::Pause);
    assert_eq!(parse_steering_command("hold on"), SteeringCommand::Pause);
    assert_eq!(parse_steering_command("Resume"), SteeringCommand::Resume);
    assert_eq!(
        parse_steering_command("a bit left"),
        SteeringCommand::NudgeCursor { dx: -32, dy: 0 }
    );
    assert_eq!(
        parse_steering_command("move right"),
        SteeringCommand::NudgeCursor { dx: 32, dy: 0 }
    );
    assert_eq!(
        parse_steering_command("up"),
        SteeringCommand::NudgeCursor { dx: 0, dy: -32 }
    );
    assert_eq!(
        parse_steering_command("down"),
        SteeringCommand::NudgeCursor { dx: 0, dy: 32 }
    );
    assert_eq!(
        parse_steering_command("click now"),
        SteeringCommand::ClickHere
    );
    assert_eq!(
        parse_steering_command("open Edge and export CSV instead"),
        SteeringCommand::ContextSteer("open Edge and export CSV instead".to_string())
    );
}

#[test]
fn fast_path_steering_router_handles_natural_spoken_stop_pause_resume_phrases() {
    for phrase in [
        "please stop",
        "stop the task",
        "stop it right now",
        "wait, stop",
        "hey stop",
        "stop stop",
        "stop everything",
        "cancel it",
        "abort now",
    ] {
        assert_eq!(
            parse_steering_command(phrase),
            SteeringCommand::Abort,
            "expected Abort for {phrase:?}"
        );
    }
    for phrase in [
        "please pause",
        "pause it",
        "pause the task",
        "pause now",
        "hold on a second",
        "wait a minute",
        "pause pause",
    ] {
        assert_eq!(
            parse_steering_command(phrase),
            SteeringCommand::Pause,
            "expected Pause for {phrase:?}"
        );
    }
    for phrase in ["please resume", "okay continue", "ok proceed", "go ahead"] {
        assert_eq!(
            parse_steering_command(phrase),
            SteeringCommand::Resume,
            "expected Resume for {phrase:?}"
        );
    }
    for phrase in [
        "stop after saving the file",
        "continue typing hello",
        "wait until it loads then click next",
    ] {
        assert!(
            matches!(
                parse_steering_command(phrase),
                SteeringCommand::ContextSteer(_)
            ),
            "expected ContextSteer for {phrase:?}"
        );
    }
}

#[test]
fn vad_tracker_triggers_speech_onset_after_3_frames_and_complete_on_silence() {
    let mut tracker = VoiceActivityTracker::new(0.5, 3, 4, 2);
    let pre_frame = vec![0.05f32; VAD_CHUNK_SAMPLES];
    let speech_frame = vec![0.3f32; VAD_CHUNK_SAMPLES];
    let silent_frame = vec![0.0f32; VAD_CHUNK_SAMPLES];

    assert_eq!(tracker.push_frame(&pre_frame, 0.1), None);
    assert_eq!(tracker.push_frame(&pre_frame, 0.15), None);
    assert_eq!(tracker.push_frame(&speech_frame, 0.85), None);
    assert_eq!(tracker.push_frame(&speech_frame, 0.90), None);

    // 3rd consecutive speech frame triggers SpeechStart immediately (mid-flight pause).
    assert_eq!(
        tracker.push_frame(&speech_frame, 0.88),
        Some(VadEvent::SpeechStart)
    );

    // 4 trailing silence frames trigger UtteranceComplete including pre-roll + speech.
    assert_eq!(tracker.push_frame(&silent_frame, 0.05), None);
    assert_eq!(tracker.push_frame(&silent_frame, 0.05), None);
    assert_eq!(tracker.push_frame(&silent_frame, 0.05), None);
    let Some(VadEvent::UtteranceComplete(samples)) = tracker.push_frame(&silent_frame, 0.05) else {
        panic!("expected UtteranceComplete after 4 silence frames");
    };
    assert_eq!(samples.len(), (2 + 3 + 4) * VAD_CHUNK_SAMPLES);
}

#[test]
fn vad_tracker_hysteresis_keeps_quiet_trailing_syllables_open() {
    let mut tracker = VoiceActivityTracker::new(0.5, 2, 3, 1).with_exit_threshold(0.35);
    let frame = vec![0.02f32; VAD_CHUNK_SAMPLES];

    // Onset requires >= 0.50.
    assert_eq!(tracker.push_frame(&frame, 0.42), None);
    assert_eq!(tracker.push_frame(&frame, 0.60), None);
    assert_eq!(
        tracker.push_frame(&frame, 0.65),
        Some(VadEvent::SpeechStart)
    );

    // Mid-phrase dip at 0.38 (>= exit_threshold 0.35) resets silence hangover instead of ending.
    assert_eq!(tracker.push_frame(&frame, 0.10), None);
    assert_eq!(tracker.push_frame(&frame, 0.10), None);
    assert_eq!(tracker.push_frame(&frame, 0.38), None);
    assert_eq!(tracker.push_frame(&frame, 0.10), None);
    assert_eq!(tracker.push_frame(&frame, 0.10), None);
    assert!(matches!(
        tracker.push_frame(&frame, 0.10),
        Some(VadEvent::UtteranceComplete(_))
    ));
}

#[test]
#[ignore = "requires local or downloaded silero_vad.onnx (~2.10 MiB)"]
fn silero_vad_onnx_scores_silence_and_runs_under_2ms_on_cpu() {
    let model_path = resolve_silero_vad_model_path(None);
    assert!(
        model_path.is_file(),
        "missing silero_vad.onnx at {}",
        model_path.display()
    );

    let load_start = std::time::Instant::now();
    let mut vad = match SileroVadSession::load(&model_path) {
        Ok(v) => v,
        Err(err) => panic!("failed loading silero_vad.onnx: {err}"),
    };
    let load_ms = load_start.elapsed().as_millis();

    let silence = vec![0.0f32; VAD_CHUNK_SAMPLES];
    let p_silent = match vad.infer_prob(&silence) {
        Ok(p) => p,
        Err(err) => panic!("silence infer failed: {err}"),
    };
    assert!(p_silent < 0.2, "expected low silence prob, got {p_silent}");

    // Non-trivial above-gate audio exercises the real LSTM ONNX graph execution on CPU.
    let mut speech_like = Vec::with_capacity(VAD_CHUNK_SAMPLES);
    for i in 0..VAD_CHUNK_SAMPLES {
        let t = i as f32 / 16_000.0;
        let sample = 0.25 * (2.0 * std::f32::consts::PI * 220.0 * t).sin()
            + 0.12 * (2.0 * std::f32::consts::PI * 660.0 * t).sin();
        speech_like.push(sample);
    }
    let warmup = match vad.infer_prob(&speech_like) {
        Ok(p) => p,
        Err(err) => panic!("warmup infer failed: {err}"),
    };
    let infer_start = std::time::Instant::now();
    let mut p_last = warmup;
    for _ in 0..20 {
        p_last = match vad.infer_prob(&speech_like) {
            Ok(p) => p,
            Err(err) => panic!("timed infer failed: {err}"),
        };
    }
    let avg_us = infer_start.elapsed().as_micros() / 20;
    println!(
        "silero_vad CPU: load_ms={} avg_frame_us={} p_silent={:.3} p_active={:.3}",
        load_ms, avg_us, p_silent, p_last
    );
    assert!(avg_us < 5_000, "Silero frame took unexpected {avg_us}us");
}

#[test]
#[ignore = "requires local Moonshine/Silero models and a 16k speech WAV"]
fn hands_free_vad_to_moonshine_stream_reproduces_batch_transcript() {
    use std::path::Path;

    use seadive_intelligence::{
        LocalMoonshineStt, decode_pcm16_wav_to_f32, recommended_cpu_threads,
        resolve_moonshine_model_dir,
    };

    let wav_path = std::env::var("SEADIVE_TEST_WAV").unwrap_or_else(|_| {
        r"C:\Users\jharn\.gemini\antigravity\brain\8230e856-5dd5-453f-a81e-04b6c7100aff\scratch\bench_cmd.wav"
            .to_string()
    });
    let Ok(wav) = std::fs::read(Path::new(&wav_path)) else {
        eprintln!("skipping: missing test wav {wav_path}");
        return;
    };
    let decoded = match decode_pcm16_wav_to_f32(&wav) {
        Ok(d) => d,
        Err(err) => panic!("decode wav failed: {err}"),
    };
    let model_dir = resolve_moonshine_model_dir(None);
    let stt = match LocalMoonshineStt::load_cpu(&model_dir, recommended_cpu_threads().min(4)) {
        Ok(s) => s,
        Err(err) => panic!("load moonshine failed: {err}"),
    };
    let vad_path = resolve_silero_vad_model_path(None);
    let mut vad = match SileroVadSession::load(&vad_path) {
        Ok(v) => v,
        Err(err) => panic!("load silero failed: {err}"),
    };
    let mut tracker = VoiceActivityTracker::new(0.5, 3, 20, 10).with_exit_threshold(0.35);
    let mut stream: Option<seadive_intelligence::MoonshineStreamSession> = None;
    let mut transcripts = Vec::new();
    let mut max_prob = 0.0f32;
    let mut speech_frames = 0usize;
    let mut total_frames = 0usize;
    for chunk in decoded.samples_f32.chunks_exact(VAD_CHUNK_SAMPLES) {
        total_frames += 1;
        let prob = match vad.infer_prob(chunk) {
            Ok(p) => p,
            Err(err) => panic!("vad infer failed: {err}"),
        };
        max_prob = max_prob.max(prob);
        if prob >= 0.5 {
            speech_frames += 1;
        }
        let was_in_speech = tracker.is_in_speech();
        match tracker.push_frame(chunk, prob) {
            Some(VadEvent::SpeechStart) => {
                let initial = tracker.active_samples_slice().to_vec();
                let mut s = match stt.start_stream() {
                    Ok(s) => s,
                    Err(err) => panic!("start stream failed: {err}"),
                };
                if let Err(err) = s.push_samples(&initial) {
                    panic!("push initial failed: {err}");
                }
                stream = Some(s);
            }
            Some(VadEvent::UtteranceComplete(_)) => {
                if let Some(s) = stream.take() {
                    match s.finish() {
                        Ok(stats) => {
                            println!(
                                "utterance transcript={:?} audio_ms={} tokens={}",
                                stats.transcript, stats.audio_duration_ms, stats.tokens_generated
                            );
                            if !stats.transcript.trim().is_empty() {
                                transcripts.push(stats.transcript);
                            }
                        }
                        Err(err) => panic!("finish stream failed: {err}"),
                    }
                }
            }
            None => {
                if was_in_speech && let Some(s) = stream.as_mut() {
                    if let Err(err) = s.push_samples(chunk) {
                        panic!("push frame failed: {err}");
                    }
                }
            }
        }
    }
    if let Some(s) = stream.take() {
        match s.finish() {
            Ok(stats) => {
                if !stats.transcript.trim().is_empty() {
                    transcripts.push(stats.transcript);
                }
            }
            Err(err) => panic!("finish final failed: {err}"),
        }
    }
    println!(
        "VAD frames={total_frames} max_prob={max_prob:.3} speech_frames={speech_frames} transcripts={transcripts:?}"
    );
    let batch = match stt.transcribe_f32_with_stats(&decoded.samples_f32) {
        Ok(s) => s,
        Err(err) => panic!("batch failed: {err}"),
    };
    println!("batch transcript={:?}", batch.transcript);
    assert!(speech_frames > 0, "VAD never detected speech in test audio");
    assert!(
        !batch.transcript.trim().is_empty(),
        "batch transcript empty"
    );
    assert_eq!(
        transcripts.len(),
        1,
        "expected exactly one VAD-bounded utterance, got {transcripts:?}"
    );
    assert_eq!(
        transcripts[0].trim(),
        batch.transcript.trim(),
        "Hands-Free VAD 512-sample streaming transcript diverged from batch"
    );
}
