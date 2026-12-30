//! Lock-free SPSC audio ring buffer (`rtrb`) with zero-on-consume / zero-on-drop slots.
//!
//! Designed for real-time `cpal` audio callbacks: [`AudioRingProducer`] performs zero heap
//! allocations, zero locks, and zero inference, while [`ZeroedSample::drop`] overwrites
//! every consumed or dropped ring slot with `0.0` via `zeroize` with no `unsafe` code.

use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rtrb::{Consumer, Producer, RingBuffer};
use zeroize::Zeroize;

/// Single PCM sample stored in the SPSC ring.
///
/// Wrapping `f32` in a `Drop` type ensures `rtrb::ReadChunk::commit_all()` and ring
/// teardown zeroize every slot before advancing the cursor or releasing memory.
#[repr(transparent)]
#[derive(Debug)]
pub struct ZeroedSample(f32);

impl ZeroedSample {
    #[inline]
    pub const fn new(sample: f32) -> Self {
        Self(sample)
    }

    #[inline]
    pub const fn get(&self) -> f32 {
        self.0
    }
}

impl Drop for ZeroedSample {
    #[inline]
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Real-time-safe SPSC producer side held by the `cpal` audio callback.
pub struct AudioRingProducer {
    producer: Producer<ZeroedSample>,
    dropped_samples: Arc<AtomicUsize>,
}

/// Worker-side SPSC consumer that drains samples and zeroes consumed slots.
pub struct AudioRingConsumer {
    consumer: Consumer<ZeroedSample>,
    dropped_samples: Arc<AtomicUsize>,
}

/// Creates a bounded lock-free SPSC ring with `capacity` mono `f32` sample slots.
pub fn audio_ring(capacity: usize) -> (AudioRingProducer, AudioRingConsumer) {
    let (producer, consumer) = RingBuffer::new(capacity.max(1));
    let dropped_samples = Arc::new(AtomicUsize::new(0));
    (
        AudioRingProducer {
            producer,
            dropped_samples: Arc::clone(&dropped_samples),
        },
        AudioRingConsumer {
            consumer,
            dropped_samples,
        },
    )
}

impl AudioRingProducer {
    /// Writes mono `f32` samples into available ring slots without allocating.
    /// Any overflow beyond free slots is counted in `dropped_samples()`.
    pub fn push_mono_f32(&mut self, samples: &[f32]) -> usize {
        let free = self.producer.slots();
        let to_write = samples.len().min(free);
        let dropped = samples.len().saturating_sub(to_write);
        if dropped > 0 {
            self.dropped_samples.fetch_add(dropped, Ordering::Relaxed);
        }
        if to_write == 0 {
            return 0;
        }
        if let Ok(mut chunk) = self.producer.write_chunk_uninit(to_write) {
            let (first, second) = chunk.as_mut_slices();
            let first_len = first.len();
            for (slot, &sample) in first.iter_mut().zip(&samples[..first_len]) {
                *slot = MaybeUninit::new(ZeroedSample::new(sample));
            }
            for (slot, &sample) in second.iter_mut().zip(&samples[first_len..to_write]) {
                *slot = MaybeUninit::new(ZeroedSample::new(sample));
            }
            // SAFETY: every slot in `first` and `second` was initialized above.
            unsafe { chunk.commit_all() };
            to_write
        } else {
            self.dropped_samples.fetch_add(to_write, Ordering::Relaxed);
            0
        }
    }

    /// Mixes interleaved `channels` directly into ring slots as mono `f32` with zero heap
    /// allocation. Supports any `cpal` sample type via `to_f32`.
    pub fn push_interleaved_to_mono<S>(
        &mut self,
        data: &[S],
        channels: usize,
        to_f32: impl Fn(&S) -> f32,
    ) -> usize {
        let ch = channels.max(1);
        let frames = data.len() / ch;
        if frames == 0 {
            return 0;
        }
        let free = self.producer.slots();
        let to_write = frames.min(free);
        let dropped = frames.saturating_sub(to_write);
        if dropped > 0 {
            self.dropped_samples.fetch_add(dropped, Ordering::Relaxed);
        }
        if to_write == 0 {
            return 0;
        }
        let inv_ch = 1.0f32 / (ch as f32);
        if let Ok(mut chunk) = self.producer.write_chunk_uninit(to_write) {
            let (first, second) = chunk.as_mut_slices();
            for (frame_idx, slot) in first.iter_mut().chain(second.iter_mut()).enumerate() {
                let base = frame_idx * ch;
                let mut sum = 0.0f32;
                for c in 0..ch {
                    sum += to_f32(&data[base + c]);
                }
                *slot = MaybeUninit::new(ZeroedSample::new(sum * inv_ch));
            }
            // SAFETY: every slot in `first` and `second` was initialized above.
            unsafe { chunk.commit_all() };
            to_write
        } else {
            self.dropped_samples.fetch_add(to_write, Ordering::Relaxed);
            0
        }
    }

    pub fn dropped_samples(&self) -> usize {
        self.dropped_samples.load(Ordering::Relaxed)
    }
}

impl AudioRingConsumer {
    /// Drains all currently queued samples into `out` and drops/zeroizes the consumed slots.
    pub fn drain_into(&mut self, out: &mut Vec<f32>) -> usize {
        let avail = self.consumer.slots();
        if avail == 0 {
            return 0;
        }
        let Ok(chunk) = self.consumer.read_chunk(avail) else {
            return 0;
        };
        let (first, second) = chunk.as_slices();
        out.reserve(avail);
        for s in first {
            out.push(s.get());
        }
        for s in second {
            out.push(s.get());
        }
        chunk.commit_all();
        avail
    }

    /// Consumes and zeroizes all queued samples without retaining them (for pause/cancel/wipe).
    pub fn clear_and_zero(&mut self) -> usize {
        let avail = self.consumer.slots();
        if avail == 0 {
            return 0;
        }
        if let Ok(chunk) = self.consumer.read_chunk(avail) {
            chunk.commit_all();
            avail
        } else {
            0
        }
    }

    pub fn dropped_samples(&self) -> usize {
        self.dropped_samples.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{AudioFrame, MONO_CHANNELS, SAMPLE_RATE_HZ};
    use crate::pipeline::PreRollBuffer;

    #[test]
    fn ring_preserves_order_and_counts_drops_when_full() {
        let (mut prod, mut cons) = audio_ring(4);
        assert_eq!(prod.push_mono_f32(&[0.1, 0.2, 0.3, 0.4, 0.5, 0.6]), 4);
        assert_eq!(cons.dropped_samples(), 2);

        let mut out = Vec::new();
        assert_eq!(cons.drain_into(&mut out), 4);
        assert_eq!(out, vec![0.1, 0.2, 0.3, 0.4]);

        // Clear/zero consumes cleanly without leaving anything behind.
        assert_eq!(prod.push_mono_f32(&[0.7, 0.8]), 2);
        assert_eq!(cons.clear_and_zero(), 2);
        out.clear();
        assert_eq!(cons.drain_into(&mut out), 0);
    }

    #[test]
    fn ring_interleaved_mixes_stereo_to_mono() {
        let (mut prod, mut cons) = audio_ring(8);
        let stereo = [0.2f32, 0.6, -0.4, 0.4];
        assert_eq!(prod.push_interleaved_to_mono(&stereo, 2, |&s| s), 2);
        let mut out = Vec::new();
        assert_eq!(cons.drain_into(&mut out), 2);
        assert!((out[0] - 0.4).abs() < 1e-6);
        assert!(out[1].abs() < 1e-6);
    }

    #[test]
    fn pre_roll_split_keeps_speaker_window_and_short_stt_tail_then_wipes() {
        let mut pr = PreRollBuffer::new(4);
        for i in 0..4 {
            pr.push(
                AudioFrame::from_f32(vec![i as f32; 4], SAMPLE_RATE_HZ, MONO_CHANNELS).unwrap(),
            );
        }
        let (speaker, stt_tail) = pr.drain_split(1);
        assert!(pr.is_empty());
        assert_eq!(speaker.len(), 4);
        assert_eq!(stt_tail.len(), 1);
        assert_eq!(stt_tail[0].samples(), &[3.0; 4]);
    }
}
