pub use crate::audio_stream::LoopRegion;
use crate::audio_stream::{BufferedAudio, StreamStatus};
use rodio::{
    cpal::{
        self,
        traits::{DeviceTrait, HostTrait},
    },
    OutputStream, OutputStreamBuilder, Sink, Source,
};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Duration,
};

const FADE_MS: f64 = 0.005;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    pub name: String,
    pub is_default: bool,
}

pub fn list_audio_devices() -> Result<Vec<AudioDevice>, String> {
    let host = cpal::default_host();
    let default_name = host.default_output_device().and_then(|d| d.name().ok());
    let devices = host
        .output_devices()
        .map_err(|e| format!("No se pudieron listar las salidas de audio: {e}"))?;
    let mut out = Vec::new();
    for device in devices {
        if let Ok(name) = device.name() {
            let is_default = default_name.as_deref() == Some(name.as_str());
            if !out.iter().any(|d: &AudioDevice| d.name == name) {
                out.push(AudioDevice { name, is_default });
            }
        }
    }
    out.sort_by(|a, b| b.is_default.cmp(&a.is_default).then(a.name.cmp(&b.name)));
    Ok(out)
}

fn open_output_stream(
    selected: Option<&str>,
    stream_error: Arc<Mutex<Option<String>>>,
) -> Result<OutputStream, String> {
    let cb = move |err: cpal::StreamError| {
        if let Ok(mut slot) = stream_error.lock() {
            *slot = Some(format!("Error en la salida de audio: {err}"));
        }
    };
    if let Some(target_name) = selected {
        let host = cpal::default_host();
        let device = host
            .output_devices()
            .map_err(|e| format!("No se pudieron consultar las salidas de audio: {e}"))?
            .find(|d| d.name().ok().as_deref() == Some(target_name))
            .ok_or_else(|| {
                format!("Salida de audio \"{target_name}\" no disponible; elige otra salida")
            })?;
        OutputStreamBuilder::from_device(device)
            .map_err(|e| format!("No se pudo configurar \"{target_name}\": {e}"))?
            .with_error_callback(cb)
            .open_stream_or_fallback()
            .map_err(|e| format!("No se pudo abrir \"{target_name}\": {e}"))
    } else {
        OutputStreamBuilder::from_default_device()
            .map_err(|e| format!("No se pudo abrir la salida predeterminada: {e}"))?
            .with_error_callback(cb)
            .open_stream_or_fallback()
            .map_err(|e| format!("No se pudo abrir la salida de audio: {e}"))
    }
}

/// Real-time-safe linear fade-in / fade-out wrapper to suppress clicks on start, seek, pause, and stop.
struct FadeSource<S> {
    inner: S,
    channels: u16,
    fade_frames: u32,
    frame_in: u32,
    fade_out_flag: Arc<AtomicBool>,
    fade_out_done: bool,
    fade_out_remaining: u32,
    channel_index: u16,
    current_gain: f32,
}

impl<S: Source<Item = f32>> FadeSource<S> {
    fn new(inner: S, fade_out_flag: Arc<AtomicBool>) -> Self {
        let channels = inner.channels().max(1);
        let rate = inner.sample_rate().max(1);
        let fade_frames = ((rate as f64 * FADE_MS).round() as u32).max(16);
        Self {
            inner,
            channels,
            fade_frames,
            frame_in: 0,
            fade_out_flag,
            fade_out_done: false,
            fade_out_remaining: fade_frames,
            channel_index: 0,
            current_gain: 0.0,
        }
    }

    fn next_gain(&mut self) -> Option<f32> {
        if self.fade_out_done {
            return None;
        }
        if self.fade_out_flag.load(Ordering::Relaxed) {
            if self.fade_out_remaining == 0 {
                self.fade_out_done = true;
                return None;
            }
            let ratio = self.fade_out_remaining as f32 / self.fade_frames as f32;
            self.fade_out_remaining -= 1;
            let in_gain = (self.frame_in as f32 / self.fade_frames as f32).min(1.0);
            return Some(in_gain * ratio);
        }
        if self.frame_in < self.fade_frames {
            let gain = self.frame_in as f32 / self.fade_frames as f32;
            self.frame_in += 1;
            return Some(gain);
        }
        Some(1.0)
    }
}

impl<S: Source<Item = f32>> Iterator for FadeSource<S> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.channel_index == 0 {
            self.current_gain = self.next_gain()?;
        }
        let sample = self.inner.next()?;
        self.channel_index = (self.channel_index + 1) % self.channels;
        Some(sample * self.current_gain)
    }
}

impl<S: Source<Item = f32>> Source for FadeSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }
    fn channels(&self) -> u16 {
        self.inner.channels()
    }
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerState {
    pub file_id: Option<String>,
    pub playing: bool,
    pub position: f64,
    pub duration: f64,
    pub volume: f32,
    pub device: Option<String>,
    pub loop_region: Option<LoopRegion>,
    pub underrun_frames: u64,
    pub error: Option<String>,
}
#[derive(Deserialize)]
#[serde(tag = "action", content = "value", rename_all = "camelCase")]
pub enum Control {
    Pause,
    Resume,
    Seek(f64),
    Volume(f32),
    SetDevice(Option<String>),
    Stop,
    #[serde(rename_all = "camelCase")]
    SetLoop {
        file_id: String,
        region: Option<LoopRegion>,
    },
}
enum Message {
    Play(String, PathBuf, mpsc::Sender<Result<(), String>>),
    Control(Control, mpsc::Sender<Result<(), String>>),
    State(mpsc::Sender<PlayerState>),
}
#[derive(Clone)]
pub struct Playback {
    sender: mpsc::Sender<Message>,
}
struct Engine {
    stream: Option<OutputStream>,
    stream_error: Arc<Mutex<Option<String>>>,
    sink: Option<Sink>,
    fade_out: Option<Arc<AtomicBool>>,
    status: Option<Arc<StreamStatus>>,
    path: Option<PathBuf>,
    rate: u32,
    state: PlayerState,
}
impl Engine {
    fn snapshot(&mut self) -> PlayerState {
        if let Some(status) = &self.status {
            self.state.position = status.position.load(Ordering::Relaxed) as f64 / self.rate as f64;
            if self.state.duration > 0.0 {
                self.state.position = self.state.position.min(self.state.duration);
            }
            self.state.underrun_frames = status.underruns.load(Ordering::Relaxed);
            self.state.error = status.error.lock().unwrap().clone();
        }
        if let Some(err) = self.stream_error.lock().unwrap().clone() {
            self.state.error = Some(err);
        }
        self.state.playing = self
            .sink
            .as_ref()
            .is_some_and(|s| !s.is_paused() && !s.empty());
        self.state.clone()
    }
    fn fade_out_current(&mut self) {
        if let Some(flag) = self.fade_out.take() {
            if self
                .sink
                .as_ref()
                .is_some_and(|s| !s.is_paused() && !s.empty())
            {
                flag.store(true, Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(8));
            }
        }
    }
    fn ensure_stream(&mut self) -> Result<(), String> {
        let had_stream_error = self.stream_error.lock().unwrap().take().is_some();
        if self.stream.is_none() || had_stream_error {
            self.stream = None;
            let error_slot = Arc::new(Mutex::new(None));
            let stream = open_output_stream(self.state.device.as_deref(), error_slot.clone())?;
            self.stream_error = error_slot;
            self.stream = Some(stream);
        }
        Ok(())
    }
    fn load(
        &mut self,
        id: String,
        path: PathBuf,
        start: f64,
        region: Option<LoopRegion>,
        paused: bool,
    ) -> Result<(), String> {
        // Prefill on the decoder worker before replacing a working source.
        let source = BufferedAudio::open(path.clone(), start, region)?;
        self.ensure_stream()?;
        let next = Sink::connect_new(self.stream.as_ref().unwrap().mixer());
        next.pause();
        next.set_volume(self.state.volume);
        self.rate = source.sample_rate();
        self.state.duration = source.duration;
        let next_status = source.status.clone();
        let next_fade = Arc::new(AtomicBool::new(false));
        let faded = FadeSource::new(source, next_fade.clone());
        self.fade_out_current();
        if let Some(old) = self.sink.take() {
            old.stop();
        }
        next.append(faded);
        if !paused {
            next.play();
        }
        self.status = Some(next_status);
        self.fade_out = Some(next_fade);
        self.sink = Some(next);
        self.path = Some(path);
        self.state.file_id = Some(id);
        self.state.loop_region = region;
        self.state.error = None;
        self.snapshot();
        Ok(())
    }
    fn reload(
        &mut self,
        start: f64,
        region: Option<LoopRegion>,
        paused: bool,
    ) -> Result<(), String> {
        self.load(
            self.state
                .file_id
                .clone()
                .ok_or("Selecciona un audio primero")?,
            self.path.clone().ok_or("Selecciona un audio primero")?,
            start,
            region,
            paused,
        )
    }
    fn control(&mut self, control: Control) -> Result<(), String> {
        let current = self.snapshot();
        match control {
            Control::Volume(volume) => {
                if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
                    return Err("Volumen no válido".into());
                }
                self.state.volume = volume;
                if let Some(s) = &self.sink {
                    s.set_volume(volume);
                }
                Ok(())
            }
            Control::SetDevice(device) => {
                let normalized = device.and_then(|s| {
                    let t = s.trim().to_string();
                    (!t.is_empty()).then_some(t)
                });
                let error_slot = Arc::new(Mutex::new(None));
                let next_stream = open_output_stream(normalized.as_deref(), error_slot.clone())?;
                self.fade_out_current();
                if let Some(old) = self.sink.take() {
                    old.stop();
                }
                self.stream = Some(next_stream);
                self.stream_error = error_slot;
                self.state.device = normalized;
                self.state.error = None;
                if current.file_id.is_some() && self.path.is_some() {
                    self.reload(current.position, current.loop_region, !current.playing)?;
                }
                Ok(())
            }
            Control::Stop => {
                self.fade_out_current();
                if let Some(s) = self.sink.take() {
                    s.stop();
                }
                self.fade_out = None;
                self.status = None;
                self.path = None;
                self.state = PlayerState {
                    volume: self.state.volume,
                    device: self.state.device.clone(),
                    ..Default::default()
                };
                Ok(())
            }
            Control::Pause => {
                self.sink.as_ref().ok_or("Selecciona un audio primero")?;
                // Fade out and park at current position when seek is supported;
                // fall back to instant pause on non-seekable streams.
                if self
                    .reload(current.position, current.loop_region, true)
                    .is_err()
                {
                    if let Some(s) = &self.sink {
                        s.pause();
                    }
                }
                Ok(())
            }
            Control::Resume => {
                let sink = self.sink.as_ref().ok_or("Selecciona un audio primero")?;
                if sink.empty() {
                    self.reload(
                        current.loop_region.map(|r| r.start).unwrap_or(0.0),
                        current.loop_region,
                        false,
                    )
                } else if self
                    .reload(current.position, current.loop_region, false)
                    .is_err()
                {
                    if let Some(s) = &self.sink {
                        s.play();
                    }
                    Ok(())
                } else {
                    Ok(())
                }
            }
            Control::Seek(seconds) => {
                if !seconds.is_finite() || seconds < 0.0 {
                    return Err("Posición no válida".into());
                }
                let seconds = if current.duration > 0.0 {
                    seconds.min(current.duration)
                } else {
                    seconds
                };
                let paused = self.sink.as_ref().is_none_or(|s| s.is_paused());
                self.reload(seconds, current.loop_region, paused)
            }
            Control::SetLoop { file_id, region } => {
                if current.file_id.as_ref() != Some(&file_id) {
                    return Err("El sonido ha cambiado; vuelve a elegir el loop".into());
                }
                let region = region.map(|r| r.validate(current.duration)).transpose()?;
                let paused = !current.playing;
                self.reload(current.position, region, paused)
            }
        }
    }
}
impl Playback {
    pub fn start() -> Self {
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut engine = Engine {
                stream: None,
                stream_error: Arc::new(Mutex::new(None)),
                sink: None,
                fade_out: None,
                status: None,
                path: None,
                rate: 1,
                state: PlayerState {
                    volume: 0.6,
                    ..Default::default()
                },
            };
            while let Ok(message) = receiver.recv() {
                match message {
                    Message::Play(id, path, reply) => {
                        let _ = reply.send(engine.load(id, path, 0.0, None, false));
                    }
                    Message::Control(control, reply) => {
                        let _ = reply.send(engine.control(control));
                    }
                    Message::State(reply) => {
                        let _ = reply.send(engine.snapshot());
                    }
                }
            }
        });
        Self { sender }
    }
    pub fn play(&self, id: String, path: PathBuf) -> Result<(), String> {
        let (tx, rx) = mpsc::channel();
        self.sender
            .send(Message::Play(id, path, tx))
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(Duration::from_secs(12))
            .map_err(|e| e.to_string())?
    }
    pub fn control(&self, control: Control) -> Result<(), String> {
        let (tx, rx) = mpsc::channel();
        self.sender
            .send(Message::Control(control, tx))
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(Duration::from_secs(12))
            .map_err(|e| e.to_string())?
    }
    pub fn state(&self) -> Result<PlayerState, String> {
        let (tx, rx) = mpsc::channel();
        self.sender
            .send(Message::State(tx))
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(Duration::from_secs(12))
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ConstantSource {
        channels: u16,
        rate: u32,
        remaining: usize,
    }
    impl Iterator for ConstantSource {
        type Item = f32;
        fn next(&mut self) -> Option<f32> {
            if self.remaining == 0 {
                None
            } else {
                self.remaining -= 1;
                Some(1.0)
            }
        }
    }
    impl Source for ConstantSource {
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

    #[test]
    fn fade_source_ramps_in_and_out_preserving_stereo_pairs() {
        let flag = Arc::new(AtomicBool::new(false));
        let mut src = FadeSource::new(
            ConstantSource {
                channels: 2,
                rate: 8000,
                remaining: 4000,
            },
            flag.clone(),
        );
        // 5 ms at 8 kHz = 40 frames
        assert_eq!(src.fade_frames, 40);
        let first_l = src.next().unwrap();
        let first_r = src.next().unwrap();
        assert_eq!(first_l, 0.0);
        assert_eq!(first_r, 0.0);

        for _ in 1..40 {
            let l = src.next().unwrap();
            let r = src.next().unwrap();
            assert_eq!(l, r);
            assert!((0.0..=1.0).contains(&l));
        }
        // After fade-in finishes, steady state must be 1.0.
        assert_eq!(src.next(), Some(1.0));
        assert_eq!(src.next(), Some(1.0));

        flag.store(true, Ordering::Relaxed);
        let mut prev = 1.0f32;
        let mut out_frames = 0;
        while let Some(l) = src.next() {
            let r = src.next().unwrap();
            assert_eq!(l, r);
            assert!(l <= prev);
            prev = l;
            out_frames += 1;
        }
        assert_eq!(out_frames, 40);
        assert!(prev < 0.05);
    }

    #[test]
    fn list_audio_devices_succeeds_without_panicking() {
        let _ = list_audio_devices();
    }
}
