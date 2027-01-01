//! Shared `cpal` 0.18.2 lock-free ring capture & KWS listener helpers for `ofo-ffi` and `ofod`.
//!
//! Keeps all `cpal` format negotiation, zero-alloc `rtrb` callbacks, `LinearResampler` state,
//! `PreRollBuffer` management, and exponential-backoff stream restarts in one place.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Sample, SampleFormat};
use sherpa_onnx::LinearResampler;
use zeroize::{Zeroize, Zeroizing};

use crate::audio::{AudioFrame, MONO_CHANNELS, SAMPLE_RATE_HZ, wipe_frames};
use crate::models::{ExecutionProvider, VerifiedVoicePack, VoicePackFeatures};
use crate::pipeline::PreRollBuffer;
use crate::ring::{AudioRingConsumer, audio_ring};
use crate::sherpa::SttKeywordSpotter;
use crate::wake::KwsMonitor;

/// ~2 seconds of mono 16 kHz audio in the lock-free callback ring.
pub const AUDIO_RING_CAPACITY_SAMPLES: usize = 32_768;
pub const WORKER_POLL_INTERVAL: Duration = Duration::from_millis(15);

/// Active `cpal` microphone stream feeding a lock-free `rtrb` ring consumer.
pub struct OpenedRingStream {
    pub stream: cpal::Stream,
    pub consumer: AudioRingConsumer,
    pub resampler: Option<LinearResampler>,
}

/// Opens the default input microphone device and wires its `cpal` callback directly into
/// a zero-allocation `ofo_voice::audio_ring`.
pub fn open_cpal_ring_stream(
    ring_capacity: usize,
    prefer_16k_f32: bool,
    err_flag: Arc<AtomicBool>,
) -> Result<OpenedRingStream, String> {
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or_else(|| "no default input microphone device found".to_owned())?;

    let preferred = if prefer_16k_f32 {
        device.supported_input_configs().ok().and_then(|configs| {
            let mut best: Option<cpal::SupportedStreamConfig> = None;
            for range in configs {
                if range.min_sample_rate() <= SAMPLE_RATE_HZ
                    && range.max_sample_rate() >= SAMPLE_RATE_HZ
                    && range.sample_format() == SampleFormat::F32
                {
                    let cfg = range.with_sample_rate(SAMPLE_RATE_HZ);
                    if cfg.channels() == 1 {
                        best = Some(cfg);
                        break;
                    }
                    if best.is_none() {
                        best = Some(cfg);
                    }
                }
            }
            best
        })
    } else {
        None
    };

    let supported = preferred
        .or_else(|| device.default_input_config().ok())
        .ok_or_else(|| "failed to query microphone format".to_owned())?;

    let input_rate = supported.sample_rate();
    let input_channels = usize::from(supported.channels()).max(1);
    let sample_format = supported.sample_format();

    let resampler = if input_rate != SAMPLE_RATE_HZ {
        let r =
            LinearResampler::create(input_rate as i32, SAMPLE_RATE_HZ as i32).ok_or_else(|| {
                format!("failed to initialize resampler ({input_rate} Hz -> {SAMPLE_RATE_HZ} Hz)")
            })?;
        Some(r)
    } else {
        None
    };

    let (mut producer, consumer) = audio_ring(ring_capacity);
    let err_fn = move |err: cpal::Error| {
        eprintln!("ofo microphone stream error: {err}");
        err_flag.store(true, Ordering::SeqCst);
    };

    let stream_res = match sample_format {
        SampleFormat::F32 => device.build_input_stream(
            supported.into(),
            move |data: &[f32], _| {
                producer.push_interleaved_to_mono(data, input_channels, |&s| s);
            },
            err_fn,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            supported.into(),
            move |data: &[i16], _| {
                producer.push_interleaved_to_mono(data, input_channels, |&s| f32::from_sample(s));
            },
            err_fn,
            None,
        ),
        SampleFormat::I32 => device.build_input_stream(
            supported.into(),
            move |data: &[i32], _| {
                producer.push_interleaved_to_mono(data, input_channels, |&s| f32::from_sample(s));
            },
            err_fn,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            supported.into(),
            move |data: &[u16], _| {
                producer.push_interleaved_to_mono(data, input_channels, |&s| f32::from_sample(s));
            },
            err_fn,
            None,
        ),
        SampleFormat::I8 => device.build_input_stream(
            supported.into(),
            move |data: &[i8], _| {
                producer.push_interleaved_to_mono(data, input_channels, |&s| f32::from_sample(s));
            },
            err_fn,
            None,
        ),
        other => {
            return Err(format!("unsupported microphone sample format: {other}"));
        }
    };

    let stream = stream_res.map_err(|err| format!("failed to open microphone stream: {err}"))?;
    stream
        .play()
        .map_err(|err| format!("failed to start microphone stream: {err}"))?;
    Ok(OpenedRingStream {
        stream,
        consumer,
        resampler,
    })
}

/// Runs the shared capture loop until `stop_flag` is set or `on_frame` returns `false`,
/// wiping all local scratch/ring/resampler state and dropping the `cpal::Stream` on exit.
/// Returns the number of dropped samples reported by the ring.
pub fn run_ring_capture_loop(
    prefer_16k_f32: bool,
    stop_flag: &AtomicBool,
    init_tx: &mpsc::SyncSender<Result<(), String>>,
    mut on_frame: impl FnMut(AudioFrame) -> bool,
) -> usize {
    let err_flag = Arc::new(AtomicBool::new(false));
    let mut opened = match open_cpal_ring_stream(
        AUDIO_RING_CAPACITY_SAMPLES,
        prefer_16k_f32,
        Arc::clone(&err_flag),
    ) {
        Ok(o) => o,
        Err(msg) => {
            let _ = init_tx.send(Err(msg));
            return 0;
        }
    };
    let _ = init_tx.send(Ok(()));

    let mut mono = Zeroizing::new(Vec::with_capacity(2048));
    while !stop_flag.load(Ordering::SeqCst) && !err_flag.load(Ordering::SeqCst) {
        mono.zeroize();
        mono.clear();
        if opened.consumer.drain_into(&mut mono) == 0 {
            thread::sleep(WORKER_POLL_INTERVAL);
            continue;
        }
        let mut samples_16k = if let Some(r) = &opened.resampler {
            let resampled = Zeroizing::new(r.resample(&mono, false));
            mono.zeroize();
            resampled
        } else {
            Zeroizing::new(std::mem::take(&mut *mono))
        };
        if samples_16k.is_empty() {
            continue;
        }
        let Ok(frame) = AudioFrame::from_f32(
            std::mem::take(&mut *samples_16k),
            SAMPLE_RATE_HZ,
            MONO_CHANNELS,
        ) else {
            continue;
        };
        if !on_frame(frame) {
            break;
        }
    }

    mono.zeroize();
    let dropped = opened.consumer.dropped_samples();
    opened.consumer.clear_and_zero();
    if let Some(r) = &opened.resampler {
        r.reset();
    }
    drop(opened.stream);
    dropped
}

/// Loads the verified STT-backed keyword spotter + [`KwsMonitor`] pinned to `1` thread.
pub fn open_stt_kws_monitor(
    models_root: &Path,
    wake_phrase: &str,
    enabled: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    cooldown_frames: usize,
) -> Result<(KwsMonitor, SttKeywordSpotter), String> {
    let pack = VerifiedVoicePack::load_with_threads(
        models_root,
        true,
        ExecutionProvider::CpuXnnpack,
        VoicePackFeatures {
            enable_kws: false,
            enable_speaker_verification: false,
            enable_vad: false,
        },
        1,
    )
    .map_err(|e| {
        format!(
            "failed to verify voice models at {}: {e}",
            models_root.display()
        )
    })?;
    let spotter = SttKeywordSpotter::from_verified(true, &pack.stt, wake_phrase)
        .map_err(|e| format!("failed to initialize STT-backed KWS spotter: {e}"))?;
    Ok((KwsMonitor::new(enabled, paused, cooldown_frames), spotter))
}

/// Running handle for a background wake-word (KWS) capture thread.
///
/// Drops the `cpal` stream and joins the thread cleanly on [`Self::stop`] or `Drop`.
pub struct KwsListenerHandle {
    enabled: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    stream_open: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl KwsListenerHandle {
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::SeqCst);
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
    }

    /// Returns `true` while the KWS background thread currently holds an open `cpal::Stream`.
    pub fn is_stream_open(&self) -> bool {
        self.stream_open.load(Ordering::SeqCst)
    }

    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for KwsListenerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Spawns a background `cpal` ring thread feeding 16 kHz mono frames into
/// [`KwsMonitor::process_frame`], maintaining a rolling pre-roll window and calling
/// `on_wake(stt_tail)` on each wake match outside cooldown.
pub fn start_stt_kws_listener(
    thread_name: &str,
    models_root: &Path,
    wake_phrase: &str,
    enabled: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    cooldown_frames: usize,
    on_wake: impl Fn(Vec<AudioFrame>) + Send + 'static,
) -> Result<KwsListenerHandle, String> {
    let (mut monitor, mut spotter) = open_stt_kws_monitor(
        models_root,
        wake_phrase,
        Arc::clone(&enabled),
        Arc::clone(&paused),
        cooldown_frames,
    )?;
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop_flag);
    let stream_open = Arc::new(AtomicBool::new(false));
    let stream_open_thread = Arc::clone(&stream_open);
    let enabled_thread = Arc::clone(&enabled);
    let paused_thread = Arc::clone(&paused);
    let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);

    let thread = thread::Builder::new()
        .name(thread_name.to_owned())
        .spawn(move || {
            let stream_err = Arc::new(AtomicBool::new(false));
            let mut opened = match open_cpal_ring_stream(
                AUDIO_RING_CAPACITY_SAMPLES,
                false,
                Arc::clone(&stream_err),
            ) {
                Ok(o) => {
                    stream_open_thread.store(true, Ordering::SeqCst);
                    Some(o)
                }
                Err(msg) => {
                    let _ = init_tx.send(Err(msg));
                    return;
                }
            };
            let _ = init_tx.send(Ok(()));

            let mut pre_roll = PreRollBuffer::new(16);
            let mut mono = Zeroizing::new(Vec::with_capacity(2048));
            let mut backoff_ms = 100u64;
            let mut retries = 0u8;

            while !stop_thread.load(Ordering::SeqCst) {
                if paused_thread.load(Ordering::SeqCst) || !enabled_thread.load(Ordering::SeqCst) {
                    pre_roll.wipe();
                    spotter.reset();
                    if let Some(mut o) = opened.take() {
                        o.consumer.clear_and_zero();
                        if let Some(r) = &o.resampler {
                            r.reset();
                        }
                        drop(o.stream);
                        stream_open_thread.store(false, Ordering::SeqCst);
                    }
                    thread::sleep(Duration::from_millis(40));
                    continue;
                }

                if stream_err.swap(false, Ordering::SeqCst) {
                    pre_roll.wipe();
                    if let Some(mut o) = opened.take() {
                        o.consumer.clear_and_zero();
                        drop(o.stream);
                        stream_open_thread.store(false, Ordering::SeqCst);
                    }
                    if retries >= 3 {
                        eprintln!("ofo-kws-loop: microphone stream disconnected; stopping.");
                        enabled_thread.store(false, Ordering::SeqCst);
                        break;
                    }
                    thread::sleep(Duration::from_millis(backoff_ms));
                    backoff_ms = (backoff_ms * 2).min(2_000);
                    retries += 1;
                }

                let Some(cur) = opened.as_mut() else {
                    match open_cpal_ring_stream(
                        AUDIO_RING_CAPACITY_SAMPLES,
                        false,
                        Arc::clone(&stream_err),
                    ) {
                        Ok(o) => {
                            opened = Some(o);
                            stream_open_thread.store(true, Ordering::SeqCst);
                            backoff_ms = 100;
                            retries = 0;
                        }
                        Err(err) => {
                            if retries >= 6 {
                                eprintln!(
                                    "ofo-kws-loop: failed to reopen microphone after {retries} retries: {err}"
                                );
                                enabled_thread.store(false, Ordering::SeqCst);
                                break;
                            }
                            eprintln!(
                                "ofo-kws-loop: failed to reopen microphone (attempt {}): {err}",
                                retries + 1
                            );
                            thread::sleep(Duration::from_millis(backoff_ms));
                            backoff_ms = (backoff_ms * 2).min(2_000);
                            retries += 1;
                        }
                    }
                    continue;
                };

                mono.zeroize();
                mono.clear();
                if cur.consumer.drain_into(&mut mono) == 0 {
                    thread::sleep(WORKER_POLL_INTERVAL);
                    continue;
                }
                let samples_16k = if let Some(r) = &cur.resampler {
                    let resampled = Zeroizing::new(r.resample(&mono, false));
                    mono.zeroize();
                    resampled
                } else {
                    Zeroizing::new(std::mem::take(&mut *mono))
                };
                if samples_16k.is_empty() {
                    continue;
                }
                let Ok(mut eval_frame) =
                    AudioFrame::from_f32(samples_16k.to_vec(), SAMPLE_RATE_HZ, MONO_CHANNELS)
                else {
                    continue;
                };
                if matches!(
                    monitor.process_frame(&mut spotter, &mut eval_frame),
                    Ok(true)
                ) {
                    let (mut speaker_preroll, stt_tail) = pre_roll.drain_split(4);
                    wipe_frames(&mut speaker_preroll);
                    on_wake(stt_tail);
                } else if let Ok(frame) =
                    AudioFrame::from_f32(samples_16k.to_vec(), SAMPLE_RATE_HZ, MONO_CHANNELS)
                {
                    pre_roll.push(frame);
                }
            }

            mono.zeroize();
            pre_roll.wipe();
            if let Some(mut o) = opened {
                o.consumer.clear_and_zero();
                if let Some(r) = &o.resampler {
                    r.reset();
                }
                drop(o.stream);
            }
            stream_open_thread.store(false, Ordering::SeqCst);
        })
        .map_err(|e| format!("failed to spawn KWS loop thread: {e}"))?;

    match init_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(KwsListenerHandle {
            enabled,
            paused,
            stop_flag,
            stream_open,
            thread: Some(thread),
        }),
        Ok(Err(msg)) => {
            stop_flag.store(true, Ordering::SeqCst);
            let _ = thread.join();
            Err(msg)
        }
        Err(_) => {
            stop_flag.store(true, Ordering::SeqCst);
            let _ = thread.join();
            Err("timed out waiting for KWS microphone stream".to_owned())
        }
    }
}
