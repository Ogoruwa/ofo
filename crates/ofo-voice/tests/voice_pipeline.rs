use ofo_catalog::Tier;
use ofo_controller::PeerDirectory;
use ofo_voice::{
    AudioFrame, ConfirmationChannel, DEFAULT_WAKE_PHRASE, ExecutionProvider, FrameDenoiser,
    HypothesisGateDecision, KeywordSpotter, ListeningMode, MONO_CHANNELS,
    REQUIRED_CALIBRATION_TAKES, SAMPLE_RATE_HZ, SpeakerEmbedding, SpeakerGateDecision,
    SpeakerMatchOutcome, SpeakerVerifier, StandbyState, StreamingStt, SttHypothesis, TriggerSource,
    VerifiedVoicePack, VoiceActivityDetector, VoiceLifecycleEvent, VoicePackFeatures,
    VoicePipeline, VoicePipelineError, VoiceTimingTelemetry, WakePhraseCalibrator,
    WakePhraseConfig, compile_hotwords, ensure_controller_role, evaluate_hypothesis_gate,
    evaluate_local_halt, evaluate_speaker_gate, validate_wake_phrase,
};
use tempfile::TempDir;

struct TestDenoiser {
    calls: usize,
}

impl FrameDenoiser for TestDenoiser {
    fn denoise(&mut self, frame: &mut AudioFrame) -> Result<(), VoicePipelineError> {
        self.calls += 1;
        for s in frame.samples_mut() {
            *s *= 0.9;
        }
        Ok(())
    }
}

struct TestVad {
    speech: bool,
}

impl VoiceActivityDetector for TestVad {
    fn is_speech(&mut self, frame: &AudioFrame) -> Result<bool, VoicePipelineError> {
        Ok(self.speech && !frame.is_empty())
    }
}

struct TestKws {
    detect: bool,
}

impl KeywordSpotter for TestKws {
    fn detect(&mut self, _frame: &AudioFrame) -> Result<bool, VoicePipelineError> {
        Ok(self.detect)
    }
}

struct TestStt {
    should_fail: bool,
    single_result: bool,
    seen_first_samples: Vec<f32>,
    seen_frame_count: usize,
}

impl TestStt {
    fn new(should_fail: bool) -> Self {
        Self {
            should_fail,
            single_result: false,
            seen_first_samples: Vec::new(),
            seen_frame_count: 0,
        }
    }
}

impl StreamingStt for TestStt {
    fn transcribe(
        &mut self,
        frames: &[AudioFrame],
    ) -> Result<Vec<SttHypothesis>, VoicePipelineError> {
        self.seen_frame_count = frames.len();
        self.seen_first_samples = frames
            .iter()
            .filter_map(|f| f.samples().first().copied())
            .collect();

        if self.should_fail {
            return Err(VoicePipelineError::Backend {
                stage: "stt",
                message: "simulated failure".to_owned(),
            });
        }
        if self.single_result {
            return Ok(vec![SttHypothesis {
                text: "mute office laptop".to_owned(),
                confidence: Some(0.91),
            }]);
        }
        Ok(vec![
            SttHypothesis {
                text: "mute office laptop".to_owned(),
                confidence: Some(0.72),
            },
            SttHypothesis {
                text: "mute office desktop".to_owned(),
                confidence: Some(0.94),
            },
            SttHypothesis {
                text: "pause office laptop".to_owned(),
                confidence: None,
            },
            SttHypothesis {
                text: "extra fourth hypothesis".to_owned(),
                confidence: Some(0.10),
            },
        ])
    }
}

struct TestSpeaker {
    embedding: Vec<f32>,
}

impl SpeakerVerifier for TestSpeaker {
    fn extract_embedding(
        &mut self,
        _frames: &[AudioFrame],
    ) -> Result<SpeakerEmbedding, VoicePipelineError> {
        Ok(SpeakerEmbedding::new(self.embedding.clone()))
    }
}

fn make_frame(samples: Vec<f32>) -> AudioFrame {
    AudioFrame::from_f32(samples, SAMPLE_RATE_HZ, MONO_CHANNELS).unwrap()
}

#[test]
fn target_only_node_is_rejected_before_loading_voice_or_models() {
    assert!(matches!(
        ensure_controller_role(false),
        Err(VoicePipelineError::ControllerRoleRequired)
    ));
    assert!(ensure_controller_role(true).is_ok());

    let dir = TempDir::new().unwrap();
    let pack_err = VerifiedVoicePack::load(
        dir.path(),
        false,
        ExecutionProvider::CpuXnnpack,
        VoicePackFeatures::default(),
    )
    .unwrap_err();
    assert!(matches!(
        pack_err,
        VoicePipelineError::ControllerRoleRequired
    ));

    let pipe_err = VoicePipeline::new(
        false,
        TestDenoiser { calls: 0 },
        TestVad { speech: true },
        TestKws { detect: false },
        TestStt::new(false),
        TestSpeaker {
            embedding: vec![1.0, 0.0],
        },
        0.55,
    );
    assert!(matches!(
        pipe_err,
        Err(VoicePipelineError::ControllerRoleRequired)
    ));
}

#[test]
fn audio_frame_validates_format_wipes_pcm_input_and_redacts_debug() {
    let err = AudioFrame::from_f32(vec![0.5; 4], 44_100, MONO_CHANNELS).unwrap_err();
    assert!(matches!(
        err,
        VoicePipelineError::UnsupportedAudioFormat { .. }
    ));

    let mut raw_pcm = vec![16_384i16, -16_384i16, 8_192i16];
    let mut frame = AudioFrame::from_pcm_i16(&mut raw_pcm, SAMPLE_RATE_HZ, MONO_CHANNELS).unwrap();
    assert!(
        raw_pcm.iter().all(|&s| s == 0),
        "input PCM buffer must be wiped immediately"
    );
    assert_eq!(frame.len(), 3);

    let dbg = format!("{frame:?}");
    assert!(
        !dbg.contains("0.5"),
        "AudioFrame Debug must not leak sample values"
    );
    assert!(dbg.contains("sample_count: 3"));

    frame.wipe();
    assert!(frame.is_empty());
}

#[test]
fn hotword_compiler_normalizes_sorts_and_deduplicates() {
    let compiled = compile_hotwords(&["  office   laptop ", "Mute", "OFFICE LAPTOP", ""], 1.5);
    assert_eq!(compiled, "MUTE :1.50\nOFFICE LAPTOP :1.50");
}

#[test]
fn wake_phrase_validation_and_three_speak_calibration_wipe_audio() {
    let directory = PeerDirectory::new([0u8; 32], "controller-phone", true);
    let default_cfg = WakePhraseConfig::default();
    assert_eq!(default_cfg.phrase, DEFAULT_WAKE_PHRASE);
    assert!(!default_cfg.warning.battery_impact.is_empty());
    assert!(!default_cfg.warning.android_mic_indicator.is_empty());

    // Safety keyword is strictly blocked.
    let err = validate_wake_phrase("cancel", &directory, &[]).unwrap_err();
    assert!(matches!(err, VoicePipelineError::InvalidWakePhrase(_)));

    // Too short (< 3 syllables / < 2 words) is rejected.
    let err = validate_wake_phrase("hey", &directory, &[]).unwrap_err();
    assert!(matches!(err, VoicePipelineError::InvalidWakePhrase(_)));

    let mut calibrator = WakePhraseCalibrator::new("hey lagos node", &directory, &[], 0.6).unwrap();
    assert_eq!(calibrator.remaining_takes(), REQUIRED_CALIBRATION_TAKES);

    // Rejected take still wipes frame immediately.
    let mut bad_frame = make_frame(vec![0.4; 16]);
    let err = calibrator
        .record_take(&mut bad_frame, true, 0.2)
        .unwrap_err();
    assert!(matches!(
        err,
        VoicePipelineError::CalibrationRejected { take: 1, .. }
    ));
    assert!(
        bad_frame.is_empty(),
        "rejected calibration frame must be wiped"
    );

    for expected_remaining in [2, 1] {
        let mut f = make_frame(vec![0.3; 16]);
        let res = calibrator.record_take(&mut f, true, 0.8).unwrap();
        assert!(res.is_none());
        assert!(f.is_empty());
        assert_eq!(calibrator.remaining_takes(), expected_remaining);
    }

    let mut final_frame = make_frame(vec![0.3; 16]);
    let calibrated = calibrator
        .record_take(&mut final_frame, true, 0.9)
        .unwrap()
        .expect("third accepted take completes calibration");
    assert!(final_frame.is_empty());
    assert!(calibrated.config.is_custom);
    assert!(calibrated.average_confidence > 0.8);
}

#[test]
fn speaker_gate_enforces_all_fail_closed_rules_and_tier9_no_otp() {
    // 1. In-session cancel is always allowed regardless of mismatch or wake word.
    assert_eq!(
        evaluate_speaker_gate(
            Tier::Read,
            true,
            SpeakerMatchOutcome::Mismatch { similarity: 0.1 },
            TriggerSource::WakeWord,
            Some(ConfirmationChannel::Voice),
        ),
        SpeakerGateDecision::Allow
    );

    // 2. Local Halt requires neither fresh unlock nor OTP.
    assert_eq!(evaluate_local_halt(), SpeakerGateDecision::Allow);

    // 3. Remote Tier 9 Kill requires fresh unlock ONLY (no OTP).
    assert_eq!(
        evaluate_speaker_gate(
            Tier::Kill,
            false,
            SpeakerMatchOutcome::Matched { similarity: 0.99 },
            TriggerSource::PushToTalk,
            Some(ConfirmationChannel::TapOrText),
        ),
        SpeakerGateDecision::RequireFreshUnlock { tier: Tier::Kill }
    );

    // 4. Tiers 3 and 4 require fresh unlock + OTP.
    for tier in [Tier::Destructive, Tier::Privileged] {
        assert_eq!(
            evaluate_speaker_gate(
                tier,
                false,
                SpeakerMatchOutcome::Matched { similarity: 0.99 },
                TriggerSource::PushToTalk,
                Some(ConfirmationChannel::TapOrText),
            ),
            SpeakerGateDecision::RequireFreshUnlockAndOtp { tier }
        );
    }

    // 5. Enrolled voice + mismatch fails closed at Tiers 0-1 and refuses Tier 2 voice/PTT confirmation.
    let mismatch = SpeakerMatchOutcome::Mismatch { similarity: 0.2 };
    assert!(matches!(
        evaluate_speaker_gate(Tier::Read, false, mismatch, TriggerSource::PushToTalk, None),
        SpeakerGateDecision::Refuse { .. }
    ));
    assert!(matches!(
        evaluate_speaker_gate(
            Tier::Reversible,
            false,
            mismatch,
            TriggerSource::PushToTalk,
            None,
        ),
        SpeakerGateDecision::Refuse { .. }
    ));
    assert!(matches!(
        evaluate_speaker_gate(
            Tier::Disruptive,
            false,
            mismatch,
            TriggerSource::PushToTalk,
            Some(ConfirmationChannel::Voice),
        ),
        SpeakerGateDecision::Refuse { .. }
    ));
    assert!(matches!(
        evaluate_speaker_gate(
            Tier::Disruptive,
            false,
            mismatch,
            TriggerSource::PushToTalk,
            Some(ConfirmationChannel::VoiceAfterPushToTalk),
        ),
        SpeakerGateDecision::Refuse { .. }
    ));
    assert_eq!(
        evaluate_speaker_gate(
            Tier::Disruptive,
            false,
            mismatch,
            TriggerSource::PushToTalk,
            Some(ConfirmationChannel::TapOrText),
        ),
        SpeakerGateDecision::Allow
    );

    // 6. No enrolled voice or wake-word initiation requires tap, typed text, or physical PTT for Tier 2.
    assert!(matches!(
        evaluate_speaker_gate(
            Tier::Disruptive,
            false,
            SpeakerMatchOutcome::NotEnrolled,
            TriggerSource::PushToTalk,
            Some(ConfirmationChannel::Voice),
        ),
        SpeakerGateDecision::RequireTapOrTextOrPtt { .. }
    ));
    assert!(matches!(
        evaluate_speaker_gate(
            Tier::Disruptive,
            false,
            SpeakerMatchOutcome::Matched { similarity: 0.95 },
            TriggerSource::WakeWord,
            Some(ConfirmationChannel::Voice),
        ),
        SpeakerGateDecision::RequireTapOrTextOrPtt { .. }
    ));
    assert_eq!(
        evaluate_speaker_gate(
            Tier::Disruptive,
            false,
            SpeakerMatchOutcome::Matched { similarity: 0.95 },
            TriggerSource::WakeWord,
            Some(ConfirmationChannel::VoiceAfterPushToTalk),
        ),
        SpeakerGateDecision::Allow
    );
    assert_eq!(
        evaluate_speaker_gate(
            Tier::Disruptive,
            false,
            SpeakerMatchOutcome::Matched { similarity: 0.95 },
            TriggerSource::WakeWord,
            Some(ConfirmationChannel::TapOrText),
        ),
        SpeakerGateDecision::Allow
    );
}

#[test]
fn voice_pipeline_returns_top3_emits_timing_events_handles_warm_pause_and_wipes_frames() {
    let mut pipeline = VoicePipeline::new(
        true,
        TestDenoiser { calls: 0 },
        TestVad { speech: true },
        TestKws { detect: true },
        TestStt::new(false),
        TestSpeaker {
            embedding: vec![1.0, 0.0],
        },
        0.55,
    )
    .unwrap();
    assert_eq!(pipeline.listening_mode(), ListeningMode::PushToTalk);
    assert_eq!(pipeline.standby_state(), StandbyState::Active);

    // Warm pause drops & wipes frames without emitting events.
    pipeline.pause_listening();
    assert_eq!(pipeline.standby_state(), StandbyState::PausedWarm);
    let mut paused_frames = vec![make_frame(vec![0.5; 16])];
    let mut events = Vec::new();
    let res = pipeline
        .process_utterance(&mut paused_frames, None, &mut |e| events.push(e))
        .unwrap();
    assert!(res.is_none());
    assert!(events.is_empty());
    assert!(paused_frames[0].is_empty());

    // Resume into wake-word mode and verify top-3 hypotheses + WakeDetected + speaker match.
    pipeline.resume_listening();
    pipeline.set_listening_mode(ListeningMode::WakeWord);
    let enrolled = SpeakerEmbedding::new(vec![1.0, 0.0]);
    let mut frames = vec![make_frame(vec![0.5; 16])];
    let result = pipeline
        .process_utterance(&mut frames, Some(&enrolled), &mut |e| events.push(e))
        .unwrap()
        .expect("utterance should succeed");

    assert!(frames[0].is_empty(), "frames must be wiped after inference");
    assert_eq!(result.trigger_source, TriggerSource::WakeWord);
    assert_eq!(result.hypotheses.len(), 3);
    assert_eq!(result.hypotheses[0].text, "mute office desktop");
    assert_eq!(result.hypotheses[0].confidence, Some(0.94));
    assert_eq!(result.hypotheses[1].confidence, Some(0.72));
    assert_eq!(result.hypotheses[2].confidence, Some(0.10));
    assert!(matches!(
        result.speaker_match,
        SpeakerMatchOutcome::Matched { .. }
    ));

    let dbg = format!("{:?}", result.hypotheses[0]);
    assert!(
        !dbg.contains("mute office desktop"),
        "SttHypothesis Debug must redact transcript"
    );
    assert!(dbg.contains("[redacted]"));

    assert!(matches!(events[0], VoiceLifecycleEvent::WakeDetected));
    assert!(matches!(events[1], VoiceLifecycleEvent::ListeningStarted));
    assert!(matches!(
        events[2],
        VoiceLifecycleEvent::ListeningEnded { .. }
    ));
    assert!(matches!(
        events[3],
        VoiceLifecycleEvent::Parsed {
            hypothesis_count: 3,
            ..
        }
    ));

    let timing = VoiceTimingTelemetry {
        vad_ms: 12,
        stt_ms: 180,
        noise_rtt_ms: Some(15),
        exec_ms: Some(45),
    };
    assert_eq!(timing.total_ms(), 252);
}

#[test]
fn voice_pipeline_accepts_single_stt_hypothesis() {
    let mut stt = TestStt::new(false);
    stt.single_result = true;

    let mut pipeline = VoicePipeline::new(
        true,
        TestDenoiser { calls: 0 },
        TestVad { speech: true },
        TestKws { detect: false },
        stt,
        TestSpeaker {
            embedding: vec![1.0, 0.0],
        },
        0.55,
    )
    .unwrap();

    let mut frames = vec![make_frame(vec![0.4; 8])];
    let result = pipeline
        .process_utterance(&mut frames, None, &mut |_| {})
        .unwrap()
        .expect("single-result utterance should succeed");
    assert_eq!(result.hypotheses.len(), 1);
    assert!(frames[0].is_empty());
}

#[test]
fn pre_roll_buffer_reaches_stt_and_is_wiped_after_utterance() {
    use std::cell::RefCell;
    use std::rc::Rc;

    struct CaptureStt(Rc<RefCell<Vec<f32>>>);

    impl StreamingStt for CaptureStt {
        fn transcribe(
            &mut self,
            frames: &[AudioFrame],
        ) -> Result<Vec<SttHypothesis>, VoicePipelineError> {
            let mut captured = self.0.borrow_mut();
            captured.extend(frames.iter().filter_map(|f| f.samples().first().copied()));
            Ok(vec![SttHypothesis {
                text: "mute office laptop".to_owned(),
                confidence: Some(0.9),
            }])
        }
    }

    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut pipeline = VoicePipeline::new(
        true,
        TestDenoiser { calls: 0 },
        TestVad { speech: true },
        TestKws { detect: false },
        CaptureStt(Rc::clone(&seen)),
        TestSpeaker {
            embedding: vec![1.0, 0.0],
        },
        0.55,
    )
    .unwrap()
    .with_pre_roll_frames(2);

    // Push 3 pre-roll frames; oldest (0.1) is evicted, leaving [0.2, 0.3].
    pipeline.push_pre_roll(make_frame(vec![0.1; 4]));
    pipeline.push_pre_roll(make_frame(vec![0.2; 4]));
    pipeline.push_pre_roll(make_frame(vec![0.3; 4]));
    assert_eq!(pipeline.pre_roll_len(), 2);

    let mut speech_frames = vec![make_frame(vec![1.0; 4])];
    let result = pipeline
        .process_utterance(&mut speech_frames, None, &mut |_| {})
        .unwrap()
        .expect("utterance should succeed");
    assert_eq!(result.hypotheses.len(), 1);

    // Verify STT received retained pre-roll frames [0.2, 0.3] before denoised speech frame [0.9].
    let got = seen.borrow();
    assert_eq!(got.len(), 3);
    assert!((got[0] - 0.2).abs() < 1e-6);
    assert!((got[1] - 0.3).abs() < 1e-6);
    assert!((got[2] - 0.9).abs() < 1e-6);

    // Both caller frames and pre-roll buffer are wiped after inference.
    assert!(speech_frames[0].is_empty());
    assert_eq!(pipeline.pre_roll_len(), 0);

    // Pausing also wipes any retained pre-roll frames.
    pipeline.push_pre_roll(make_frame(vec![0.6; 4]));
    assert_eq!(pipeline.pre_roll_len(), 1);
    pipeline.pause_listening();
    assert_eq!(pipeline.pre_roll_len(), 0);
}

#[test]
fn voice_pipeline_wipes_frames_even_when_backend_fails() {
    let mut pipeline = VoicePipeline::new(
        true,
        TestDenoiser { calls: 0 },
        TestVad { speech: true },
        TestKws { detect: false },
        TestStt::new(true),
        TestSpeaker {
            embedding: vec![1.0, 0.0],
        },
        0.55,
    )
    .unwrap();

    pipeline.push_pre_roll(make_frame(vec![0.25; 8]));
    let mut frames = vec![make_frame(vec![0.75; 16])];
    let err = pipeline
        .process_utterance(&mut frames, None, &mut |_| {})
        .unwrap_err();
    assert!(matches!(
        err,
        VoicePipelineError::Backend { stage: "stt", .. }
    ));
    assert!(
        frames[0].is_empty(),
        "frames must be wiped even on backend error"
    );
    assert_eq!(
        pipeline.pre_roll_len(),
        0,
        "pre-roll buffer must be wiped even on backend error"
    );
}

#[test]
fn hypothesis_gate_treats_missing_confidence_as_unknown_and_requires_exact_match_tier2_plus() {
    // Tier 2+ non-exact match is always refused even with high confidence.
    assert_eq!(
        evaluate_hypothesis_gate(Tier::Disruptive, Some(0.99), 0.85, false),
        HypothesisGateDecision::Refuse
    );
    // Tier 2+ exact match with missing confidence (`None`) requires confirmation (never auto-pass).
    assert_eq!(
        evaluate_hypothesis_gate(Tier::Disruptive, None, 0.85, true),
        HypothesisGateDecision::RequireConfirmation
    );
    // Tier 2+ exact match with low confidence requires confirmation.
    assert_eq!(
        evaluate_hypothesis_gate(Tier::Destructive, Some(0.50), 0.85, true),
        HypothesisGateDecision::RequireConfirmation
    );
    // Tier 2+ exact match with sufficient confidence passes this gate (still subject to speaker/OTP policy).
    assert_eq!(
        evaluate_hypothesis_gate(Tier::Disruptive, Some(0.92), 0.85, true),
        HypothesisGateDecision::Pass
    );
    // Tiers 0–1 pass this gate regardless of missing confidence.
    assert_eq!(
        evaluate_hypothesis_gate(Tier::Read, None, 0.85, false),
        HypothesisGateDecision::Pass
    );
}

#[test]
fn end_of_speech_tracker_stops_after_2_seconds_of_post_speech_silence() {
    use ofo_voice::{END_OF_SPEECH_SILENCE_MS, EndOfSpeechTracker};

    assert_eq!(END_OF_SPEECH_SILENCE_MS, 1_800);
    let mut tracker = EndOfSpeechTracker::with_default_silence();

    // Silence before any speech never triggers auto-stop (10 s of silence at 16 kHz).
    for _ in 0..10 {
        assert!(!tracker.observe(false, 16_000));
    }
    assert!(!tracker.saw_speech());

    // Speech begins and resets any silence counter.
    assert!(!tracker.observe(true, 1_600));
    assert!(tracker.saw_speech());

    // 1.5 s of silence does not stop yet.
    assert!(!tracker.observe(false, 24_000));

    // Resuming speech resets the trailing silence countdown.
    assert!(!tracker.observe(true, 1_600));
    assert!(!tracker.observe(false, 16_000)); // 1.0 s
    assert!(!tracker.observe(false, 12_799)); // 1.7999375 s
    assert!(tracker.observe(false, 1)); // hits exactly 1.8 s (28,800 samples)
}
