//! Pure-Rust direct-speaker `device.ring` synthesizer backed by `cpal`.
//!
//! Lives in `ofod` behind `--features cpal-ring` (NOT in `ofo-voice`) so `target`-only
//! nodes never link or load `ofo-voice`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ofo_target::DeviceRingHook;

/// Pure-Rust phone-ring synthesizer playing a gentle dual-tone ringback
/// (`440 Hz + 480 Hz`, `2.0 s` on / `1.5 s` off, `25 ms` fade envelope, `0.25` amplitude)
/// directly to the OS default output device via `cpal`.
#[derive(Default)]
pub struct CpalDeviceRinger {
    active: Mutex<Option<(Arc<AtomicBool>, Option<JoinHandle<()>>)>>,
}

impl CpalDeviceRinger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start(&self, duration_secs: u32) -> Result<(), String> {
        self.stop();
        // Synthesized audio ignores the `"ring finish"` sentinel (`0`) and uses the default duration.
        let secs =
            if i64::from(duration_secs) == ofo_catalog::constants::DEVICE_RING_FINISH_SENTINEL {
                ofo_catalog::constants::DEVICE_RING_DEFAULT_SECS as u32
            } else {
                duration_secs.clamp(
                    ofo_catalog::constants::DEVICE_RING_MIN_SECS as u32,
                    ofo_catalog::constants::DEVICE_RING_MAX_SECS as u32,
                )
            };
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop_flag);
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);

        let handle = thread::Builder::new()
            .name("ofo-device-ring".to_owned())
            .spawn(move || {
                run_cpal_phone_ring(secs, stop_thread, init_tx);
            })
            .map_err(|e| format!("failed to spawn device ring thread: {e}"))?;

        match init_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => {
                if let Ok(mut guard) = self.active.lock() {
                    *guard = Some((stop_flag, Some(handle)));
                }
                Ok(())
            }
            Ok(Err(err)) => {
                stop_flag.store(true, Ordering::SeqCst);
                let _ = handle.join();
                Err(err)
            }
            Err(_) => {
                stop_flag.store(true, Ordering::SeqCst);
                let _ = handle.join();
                Err("timed out opening audio output device".to_owned())
            }
        }
    }

    pub fn stop(&self) {
        let prev = self.active.lock().ok().and_then(|mut g| g.take());
        if let Some((flag, thread)) = prev {
            flag.store(true, Ordering::SeqCst);
            if let Some(h) = thread {
                let _ = h.join();
            }
        }
    }
}

impl DeviceRingHook for CpalDeviceRinger {
    fn start_ring(&self, duration_secs: u32) -> Result<(), String> {
        self.start(duration_secs)
    }

    fn stop_ring(&self) {
        self.stop();
    }
}

impl Drop for CpalDeviceRinger {
    fn drop(&mut self) {
        self.stop();
    }
}

fn phone_ring_sample(frame_idx: u64, sample_rate: f32) -> f32 {
    const RING_ON_SECS: f32 = 2.0;
    const CYCLE_SECS: f32 = 3.5; // 2.0 s ring + 1.5 s silence
    const FADE_SECS: f32 = 0.025;
    const AMPLITUDE: f32 = 0.25;
    const F1: f32 = 440.0;
    const F2: f32 = 480.0;

    let t_total = frame_idx as f32 / sample_rate;
    let t_cycle = t_total % CYCLE_SECS;
    if t_cycle >= RING_ON_SECS {
        return 0.0;
    }
    let env = if t_cycle < FADE_SECS {
        t_cycle / FADE_SECS
    } else if t_cycle > RING_ON_SECS - FADE_SECS {
        ((RING_ON_SECS - t_cycle) / FADE_SECS).max(0.0)
    } else {
        1.0
    };
    let s1 = (std::f32::consts::TAU * F1 * t_total).sin();
    let s2 = (std::f32::consts::TAU * F2 * t_total).sin();
    AMPLITUDE * env * 0.5 * (s1 + s2)
}

fn run_cpal_phone_ring(
    duration_secs: u32,
    stop_flag: Arc<AtomicBool>,
    init_tx: mpsc::SyncSender<Result<(), String>>,
) {
    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        let _ = init_tx.send(Err("no default audio output device found".to_owned()));
        return;
    };
    let default_cfg = match device.default_output_config() {
        Ok(c) => c,
        Err(err) => {
            let _ = init_tx.send(Err(format!("failed to query output config: {err}")));
            return;
        }
    };
    let sample_rate = default_cfg.sample_rate() as f32;
    let channels = usize::from(default_cfg.channels()).max(1);
    let sample_format = default_cfg.sample_format();
    let config: cpal::StreamConfig = default_cfg.into();
    let mut frame_idx = 0u64;
    let err_flag = Arc::clone(&stop_flag);
    let err_cb = move |err| {
        eprintln!("ofo device.ring output stream error: {err}");
        err_flag.store(true, Ordering::SeqCst);
    };

    let stream_res = match sample_format {
        cpal::SampleFormat::F32 => device.build_output_stream(
            config,
            move |out: &mut [f32], _| {
                for frame in out.chunks_mut(channels) {
                    let s = phone_ring_sample(frame_idx, sample_rate);
                    frame_idx = frame_idx.wrapping_add(1);
                    for ch in frame.iter_mut() {
                        *ch = s;
                    }
                }
            },
            err_cb,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_output_stream(
            config,
            move |out: &mut [i16], _| {
                for frame in out.chunks_mut(channels) {
                    let s = (phone_ring_sample(frame_idx, sample_rate) * i16::MAX as f32) as i16;
                    frame_idx = frame_idx.wrapping_add(1);
                    for ch in frame.iter_mut() {
                        *ch = s;
                    }
                }
            },
            err_cb,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_output_stream(
            config,
            move |out: &mut [u16], _| {
                for frame in out.chunks_mut(channels) {
                    let s = ((phone_ring_sample(frame_idx, sample_rate) * 0.5 + 0.5)
                        * u16::MAX as f32) as u16;
                    frame_idx = frame_idx.wrapping_add(1);
                    for ch in frame.iter_mut() {
                        *ch = s;
                    }
                }
            },
            err_cb,
            None,
        ),
        other => {
            let _ = init_tx.send(Err(format!("unsupported output sample format: {other}")));
            return;
        }
    };

    let stream = match stream_res {
        Ok(s) => s,
        Err(err) => {
            let _ = init_tx.send(Err(format!("failed to open output stream: {err}")));
            return;
        }
    };
    if let Err(err) = stream.play() {
        let _ = init_tx.send(Err(format!("failed to start output stream: {err}")));
        return;
    }
    let _ = init_tx.send(Ok(()));

    let deadline = std::time::Instant::now() + Duration::from_secs(u64::from(duration_secs));
    while !stop_flag.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
        thread::sleep(Duration::from_millis(25));
    }
    drop(stream);
}
