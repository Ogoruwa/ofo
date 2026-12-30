//! Thin-slice push-to-talk STT runner using verified `stt-zipformer-en-2023-06-26`
//! and upstream `k2-fsa` `sherpa-onnx` v2.0.4 on CPU.
//!
//! Usage:
//!   SHERPA_ONNX_LIB_DIR=third_party/sherpa-onnx/sherpa-onnx-v2.0.4-linux-x64-static-lib/lib \
//!     cargo run --offline -p ofo-voice --features sherpa-onnx --example stt_thin_slice -- \
//!     --models-root models/extracted --wav third_party/command.wav

use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use ofo_voice::{
    AudioFrame, ExecutionProvider, MONO_CHANNELS, SAMPLE_RATE_HZ, SherpaStreamingStt, StreamingStt,
    VerifiedVoicePack, VoicePackFeatures, compile_hotwords, wipe_frames,
};
use sherpa_onnx::Wave;

fn read_arg(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn read_vm_hwm_kib() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            return rest.split_whitespace().next()?.parse::<u64>().ok();
        }
    }
    None
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let models_root = PathBuf::from(
        read_arg(&args, "--models-root").unwrap_or_else(|| "models/extracted".to_owned()),
    );
    let wav_path = read_arg(&args, "--wav").unwrap_or_else(|| "third_party/command.wav".to_owned());

    let pack = VerifiedVoicePack::load(
        &models_root,
        true,
        ExecutionProvider::CpuXnnpack,
        VoicePackFeatures::default(),
    )
    .expect("failed to verify STT voice model against BLAKE3 manifest");

    let hotwords = compile_hotwords(
        &[
            "mute",
            "unmute",
            "office laptop",
            "workstation",
            "shut down",
            "restart",
            "lock screen",
            "battery status",
            "cancel",
        ],
        pack.stt.hotwords_score,
    );

    let mut stt = SherpaStreamingStt::from_verified(true, &pack.stt, Some(hotwords))
        .expect("failed to initialize sherpa-onnx OnlineRecognizer");

    let wave = Wave::read(&wav_path).expect("failed to read input WAV");
    let sr = wave.sample_rate() as u32;
    assert_eq!(sr, SAMPLE_RATE_HZ, "expected 16 kHz WAV input, got {sr} Hz");
    let samples = wave.samples().to_vec();
    drop(wave);

    let mut frames = vec![
        AudioFrame::from_f32(samples, SAMPLE_RATE_HZ, MONO_CHANNELS)
            .expect("failed to construct AudioFrame"),
    ];

    let start = Instant::now();
    let hypotheses = stt
        .transcribe(&frames)
        .expect("sherpa-onnx transcription failed");
    let stt_ms = start.elapsed().as_millis();

    wipe_frames(&mut frames);

    let transcript = hypotheses
        .first()
        .map(|h| h.text.as_str())
        .unwrap_or("<empty>");

    println!("wav: {wav_path}");
    println!("provider: {}", pack.stt.provider.sherpa_provider_name());
    println!("decoding_method: {}", pack.stt.decoding_method);
    println!("stt_ms: {stt_ms}");
    println!("hypotheses_count: {}", hypotheses.len());
    println!("transcript: {transcript}");
    if let Some(hwm_kib) = read_vm_hwm_kib() {
        let hwm_mib = (hwm_kib as f64) / 1024.0;
        println!("peak_rss_vmhwm: {hwm_kib} KiB ({hwm_mib:.1} MiB)");
    } else {
        println!("peak_rss_vmhwm: unavailable");
    }
}
