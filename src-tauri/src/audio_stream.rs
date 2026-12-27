//! Decode on a worker; the audio callback only consumes a fixed, lock-free FIFO.
use ringbuf::{
    traits::{Consumer, Producer, Split},
    HeapCons, HeapRb,
};
use rodio::{Decoder, Source};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Duration,
};

const BUFFER_FRAMES: usize = 16_384;
const MAX_SOURCE_CHANNELS: u16 = 16;

/// Fold 3..=16 interleaved channels down to stereo for auditioning without clipping
/// or altering original files. Mono (1ch) and stereo (2ch) pass through untouched.
fn downmix_to_stereo(samples: &[f32]) -> [f32; 2] {
    use std::f32::consts::FRAC_1_SQRT_2;
    match samples.len() {
        0 => [0.0, 0.0],
        1 => [samples[0], 0.0],
        2 => [samples[0], samples[1]],
        3 => {
            // 3.0 (L, R, C)
            let scale = 1.0 / (1.0 + FRAC_1_SQRT_2);
            let center = FRAC_1_SQRT_2 * samples[2];
            [(samples[0] + center) * scale, (samples[1] + center) * scale]
        }
        4 => {
            // Quad (FL, FR, RL, RR)
            [
                0.5 * (samples[0] + samples[2]),
                0.5 * (samples[1] + samples[3]),
            ]
        }
        6 => {
            // 5.1 SMPTE/WAV (L, R, C, LFE, SL, SR); LFE is omitted in audition downmix.
            let scale = 1.0 / (1.0 + 2.0 * FRAC_1_SQRT_2);
            let center = FRAC_1_SQRT_2 * samples[2];
            [
                (samples[0] + center + FRAC_1_SQRT_2 * samples[4]) * scale,
                (samples[1] + center + FRAC_1_SQRT_2 * samples[5]) * scale,
            ]
        }
        n => {
            let (mut l_sum, mut r_sum) = (0.0f32, 0.0f32);
            let (mut l_cnt, mut r_cnt) = (0usize, 0usize);
            for (idx, &sample) in samples.iter().take(n).enumerate() {
                if idx % 2 == 0 {
                    l_sum += sample;
                    l_cnt += 1;
                } else {
                    r_sum += sample;
                    r_cnt += 1;
                }
            }
            [
                if l_cnt > 0 { l_sum / l_cnt as f32 } else { 0.0 },
                if r_cnt > 0 { r_sum / r_cnt as f32 } else { 0.0 },
            ]
        }
    }
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
pub struct LoopRegion {
    pub start: f64,
    pub end: f64,
}
impl LoopRegion {
    pub fn validate(self, duration: f64) -> Result<Self, String> {
        if !self.start.is_finite()
            || !self.end.is_finite()
            || self.start < 0.0
            || self.end - self.start < 0.05
            || self.end > duration
            || !duration.is_finite()
        {
            return Err("El loop debe durar al menos 0,05 s y quedar dentro del audio".into());
        }
        Ok(self)
    }
}
#[derive(Clone, Copy, Default)]
struct Frame {
    samples: [f32; 2],
    position: u64,
}
#[derive(Default)]
pub struct StreamStatus {
    pub position: AtomicU64,
    pub underruns: AtomicU64,
    finished: AtomicBool,
    cancel: AtomicBool,
    pub error: Mutex<Option<String>>,
}
pub struct BufferedAudio {
    consumer: HeapCons<Frame>,
    pub status: Arc<StreamStatus>,
    channels: u16,
    rate: u32,
    pub duration: f64,
    frame: Frame,
    channel: u16,
}
impl BufferedAudio {
    pub fn open(path: PathBuf, start: f64, region: Option<LoopRegion>) -> Result<Self, String> {
        let (mut producer, consumer) = HeapRb::<Frame>::new(BUFFER_FRAMES).split();
        let status = Arc::new(StreamStatus::default());
        let worker_status = status.clone();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut ready = Some(ready_tx);
            let result = (|| -> Result<(), String> {
                let mut decoder = Decoder::try_from(File::open(path).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
                let source_channels = decoder.channels();
                let rate = decoder.sample_rate();
                if !(1..=MAX_SOURCE_CHANNELS).contains(&source_channels) || rate == 0 {
                    return Err("La preescucha admite entre 1 y 16 canales".into());
                }
                let out_channels = source_channels.min(2);
                let duration = decoder
                    .total_duration()
                    .map(|d| d.as_secs_f64())
                    .unwrap_or(0.0);
                let region = region.map(|r| r.validate(duration)).transpose()?;
                if !start.is_finite() || start < 0.0 {
                    return Err("Posición no válida".into());
                }
                let start = region
                    .map(|r| {
                        if start < r.start || start >= r.end {
                            r.start
                        } else {
                            start
                        }
                    })
                    .unwrap_or(start);
                if duration > 0.0 && start > duration {
                    return Err("Posición no válida".into());
                }
                if start > 0.0 {
                    decoder
                        .try_seek(
                            Duration::try_from_secs_f64(start)
                                .map_err(|_| "Posición fuera de rango")?,
                        )
                        .map_err(|e| e.to_string())?;
                }
                let mut frame_index = (start * rate as f64).round() as u64;
                worker_status.position.store(frame_index, Ordering::Relaxed);
                let bounds = region.map(|r| {
                    (
                        (r.start * rate as f64).round() as u64,
                        (r.end * rate as f64).round() as u64,
                    )
                });
                let mut buffered = 0;
                loop {
                    if worker_status.cancel.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    if let Some((a, b)) = bounds {
                        if frame_index >= b {
                            decoder
                                .try_seek(Duration::from_secs_f64(a as f64 / rate as f64))
                                .map_err(|e| e.to_string())?;
                            frame_index = a;
                        }
                    }
                    let Some(first) = decoder.next() else {
                        if bounds.is_some() {
                            return Err("El audio terminó antes del final del loop".into());
                        }
                        break;
                    };
                    let samples = if source_channels == 1 {
                        [first, 0.0]
                    } else if source_channels == 2 {
                        let second = decoder.next().ok_or("Frame estéreo incompleto")?;
                        [first, second]
                    } else {
                        let mut raw = [0.0f32; MAX_SOURCE_CHANNELS as usize];
                        raw[0] = first;
                        for slot in raw.iter_mut().take(source_channels as usize).skip(1) {
                            *slot = decoder.next().ok_or("Frame multicanal incompleto")?;
                        }
                        downmix_to_stereo(&raw[..source_channels as usize])
                    };
                    frame_index += 1;
                    let mut frame = Frame {
                        samples,
                        position: frame_index,
                    };
                    loop {
                        match producer.try_push(frame) {
                            Ok(()) => break,
                            Err(pending) => frame = pending,
                        }
                        if worker_status.cancel.load(Ordering::Relaxed) {
                            return Ok(());
                        }
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    buffered += 1;
                    if buffered == 1024 {
                        if let Some(tx) = ready.take() {
                            let _ = tx.send(Ok((out_channels, rate, duration)));
                        }
                    }
                }
                if let Some(tx) = ready.take() {
                    let _ = tx.send(Ok((out_channels, rate, duration)));
                }
                Ok(())
            })();
            if let Err(error) = result {
                if let Some(tx) = ready.take() {
                    let _ = tx.send(Err(error.clone()));
                }
                *worker_status.error.lock().unwrap() = Some(error);
            }
            worker_status.finished.store(true, Ordering::Release);
        });
        let metadata = ready_rx
            .recv_timeout(Duration::from_secs(8))
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        match metadata {
            Ok((channels, rate, duration)) => Ok(Self {
                consumer,
                status,
                channels,
                rate,
                duration,
                frame: Frame::default(),
                channel: 0,
            }),
            Err(error) => {
                status.cancel.store(true, Ordering::Relaxed);
                Err(error)
            }
        }
    }
}
impl Drop for BufferedAudio {
    fn drop(&mut self) {
        self.status.cancel.store(true, Ordering::Relaxed);
    }
}
impl Iterator for BufferedAudio {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.channel == 0 {
            self.frame = match self.consumer.try_pop() {
                Some(frame) => frame,
                None => {
                    if self.status.finished.load(Ordering::Acquire) {
                        // Recheck after the producer's release to avoid dropping its last frame.
                        self.consumer.try_pop()?
                    } else {
                        self.status.underruns.fetch_add(1, Ordering::Relaxed);
                        Frame {
                            samples: [0.0; 2],
                            position: self.status.position.load(Ordering::Relaxed),
                        }
                    }
                }
            };
        }
        let value = self.frame.samples[self.channel as usize];
        self.channel = (self.channel + 1) % self.channels;
        if self.channel == 0 {
            self.status
                .position
                .store(self.frame.position, Ordering::Relaxed);
        }
        Some(value)
    }
}
impl Source for BufferedAudio {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(path: &std::path::Path, channels: u16) {
        let mut w = hound::WavWriter::create(
            path,
            hound::WavSpec {
                channels,
                sample_rate: 8000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..8000 {
            w.write_sample(i as i16).unwrap();
            if channels == 2 {
                w.write_sample(-(i as i16)).unwrap();
            }
        }
        w.finalize().unwrap();
    }
    #[test]
    fn loops_exact_frames_without_growing_buffer_and_preserves_channels() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("stereo.wav");
        fixture(&path, 2);
        let mut source = BufferedAudio::open(
            path,
            0.0,
            Some(LoopRegion {
                start: 0.1,
                end: 0.2,
            }),
        )
        .unwrap();
        use ringbuf::traits::Observer;
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while source.consumer.occupied_len() < 2400 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(source.consumer.occupied_len() >= 2400);
        for i in 0..2400 {
            let expected = (800 + i % 800) as f32 / 32768.0;
            assert_eq!(source.next(), Some(expected), "frame {i}");
            assert_eq!(source.next(), Some(-expected));
        }
        assert_eq!(source.status.position.load(Ordering::Relaxed), 1600);
    }
    #[test]
    fn empty_fifo_returns_silence_without_advancing_source_time() {
        let (_producer, consumer) = HeapRb::<Frame>::new(2).split();
        let status = Arc::new(StreamStatus::default());
        status.position.store(8000, Ordering::Relaxed);
        let mut source = BufferedAudio {
            consumer,
            status: status.clone(),
            channels: 2,
            rate: 8000,
            duration: 2.0,
            frame: Frame::default(),
            channel: 0,
        };
        for _ in 0..100 {
            assert_eq!(source.next(), Some(0.0));
        }
        assert_eq!(status.position.load(Ordering::Relaxed), 8000);
        assert_eq!(status.underruns.load(Ordering::Relaxed), 50);
        status.finished.store(true, Ordering::Release);
        assert_eq!(source.next(), None);
    }
    #[test]
    fn seeking_starts_at_requested_frame_and_rejects_invalid_ranges() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("mono.wav");
        fixture(&path, 1);
        let mut source = BufferedAudio::open(path.clone(), 0.5, None).unwrap();
        assert_eq!(source.next(), Some(4000.0 / 32768.0));
        assert!(BufferedAudio::open(path.clone(), f64::NAN, None).is_err());
        let mut loop_after_end = BufferedAudio::open(
            path.clone(),
            1.1,
            Some(LoopRegion {
                start: 0.1,
                end: 0.2,
            }),
        )
        .unwrap();
        assert_eq!(loop_after_end.next(), Some(800.0 / 32768.0));
        for range in [
            LoopRegion {
                start: 0.2,
                end: 0.1,
            },
            LoopRegion {
                start: -1.0,
                end: 0.5,
            },
            LoopRegion {
                start: 0.0,
                end: 1.1,
            },
            LoopRegion {
                start: 0.0,
                end: f64::NAN,
            },
        ] {
            assert!(range.validate(1.0).is_err());
        }
    }

    #[test]
    fn multichannel_downmixes_quad_and_5_1_to_stereo_without_clipping() {
        let temp = tempfile::tempdir().unwrap();
        let quad = temp.path().join("quad.wav");
        {
            let mut w = hound::WavWriter::create(
                &quad,
                hound::WavSpec {
                    channels: 4,
                    sample_rate: 8000,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )
            .unwrap();
            for _ in 0..2048 {
                for ch in [16384i16, -16384, 16384, -16384] {
                    w.write_sample(ch).unwrap();
                }
            }
            w.finalize().unwrap();
        }
        let mut quad_src = BufferedAudio::open(quad, 0.0, None).unwrap();
        assert_eq!(quad_src.channels(), 2);
        let l = quad_src.next().unwrap();
        let r = quad_src.next().unwrap();
        assert!((l - 0.5).abs() < 1e-4);
        assert!((r + 0.5).abs() < 1e-4);

        let surround = temp.path().join("surround51.wav");
        {
            let mut w = hound::WavWriter::create(
                &surround,
                hound::WavSpec {
                    channels: 6,
                    sample_rate: 8000,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )
            .unwrap();
            for _ in 0..2048 {
                for _ in 0..6 {
                    w.write_sample(i16::MAX).unwrap();
                }
            }
            w.finalize().unwrap();
        }
        let mut sur_src = BufferedAudio::open(surround, 0.0, None).unwrap();
        assert_eq!(sur_src.channels(), 2);
        let sl = sur_src.next().unwrap();
        let sr = sur_src.next().unwrap();
        assert!((0.99..=1.0).contains(&sl));
        assert!((0.99..=1.0).contains(&sr));
    }
}
