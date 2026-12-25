//! The default microphone, on a thread of its own (its stream can't leave
//! the thread it was opened on), heard at 16 kHz in one channel.

use super::{Heard, RATE};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

pub(super) struct Mic {
    /// Dropped, it ends the thread and the recording.
    open: Option<(mpsc::Sender<()>, std::thread::JoinHandle<()>)>,
    raw: Arc<Mutex<Vec<f32>>>,
    rate: f64,
    /// What came in and isn't used up, and where in it the next sample
    /// starts.
    rest: Vec<f32>,
    at: f64,
}

impl Mic {
    pub(super) fn open(h: Arc<Heard>) -> Result<Mic, String> {
        let raw = Arc::new(Mutex::new(vec![]));
        let (opened, is_open) = mpsc::channel();
        let (end, ended) = mpsc::channel::<()>();
        let to = raw.clone();
        let thread = std::thread::spawn(move || {
            #[cfg(debug_assertions)]
            if let Some(path) = std::env::var_os("OAK_DICTATION_WAV") {
                let _ = opened.send(Ok(RATE as u32));
                return play(&path, &to, &h, &ended);
            }
            match stream(to, h) {
                Ok((stream, rate)) => {
                    let _ = opened.send(Ok(rate));
                    let _ = ended.recv();
                    drop(stream);
                }
                Err(e) => {
                    let _ = opened.send(Err(e));
                }
            }
        });
        let rate = is_open.recv_timeout(Duration::from_secs(10)).map_err(|_| "the microphone didn't open".to_string())??;
        Ok(Mic { open: Some((end, thread)), raw, rate: rate as f64, rest: vec![], at: 0.0 })
    }

    /// What was heard since the last call. (Each sample is the mean of
    /// those it stands for, which is filter enough for speech.)
    pub(super) fn take(&mut self) -> Vec<f32> {
        self.rest.append(&mut self.raw.lock().unwrap());
        let step = self.rate / RATE as f64;
        let mut out = vec![];
        while (self.at + step.max(1.0)).ceil() as usize <= self.rest.len() {
            let (a, b) = (self.at as usize, ((self.at + step) as usize).max(self.at as usize + 1));
            out.push(self.rest[a..b].iter().sum::<f32>() / (b - a) as f32);
            self.at += step;
        }
        let used = (self.at as usize).min(self.rest.len());
        self.rest.drain(..used);
        self.at -= used as f64;
        out
    }

    /// Stops recording; what was heard can still be taken.
    pub(super) fn close(&mut self) {
        if let Some((end, thread)) = self.open.take() {
            drop(end);
            let _ = thread.join();
        }
    }
}

/// How loud speech is, 0 to 1: -48 to -12 dB.
fn note_level(h: &Heard, sum: f32, n: usize) {
    if n > 0 {
        let db = 20.0 * ((sum / n as f32).sqrt() + 1e-6).log10();
        h.level.store(((db + 48.0) / 36.0).clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

fn stream(to: Arc<Mutex<Vec<f32>>>, h: Arc<Heard>) -> Result<(cpal::Stream, u32), String> {
    let device = cpal::default_host().default_input_device().ok_or("no microphone was found")?;
    let config = device.default_input_config().map_err(|e| format!("the microphone can't be used: {e}"))?;
    let rate = config.sample_rate();
    let format = config.sample_format();
    let config: cpal::StreamConfig = config.into();
    let stream = match format {
        SampleFormat::F32 => record::<f32>(&device, config, to, h),
        SampleFormat::I16 => record::<i16>(&device, config, to, h),
        SampleFormat::U16 => record::<u16>(&device, config, to, h),
        SampleFormat::I32 => record::<i32>(&device, config, to, h),
        f => Err(format!("the microphone's format ({f}) isn't known")),
    }?;
    stream.play().map_err(|e| format!("the microphone didn't start: {e}"))?;
    Ok((stream, rate))
}

fn record<T>(device: &cpal::Device, config: cpal::StreamConfig, to: Arc<Mutex<Vec<f32>>>, h: Arc<Heard>) -> Result<cpal::Stream, String>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let channels = (config.channels as usize).max(1);
    let hear = move |data: &[T], _: &cpal::InputCallbackInfo| {
        let mut to = to.lock().unwrap();
        let from = to.len();
        to.extend(data.chunks(channels).map(|c| c.iter().map(|s| s.to_sample::<f32>()).sum::<f32>() / c.len() as f32));
        note_level(&h, to[from..].iter().map(|v| v * v).sum(), to.len() - from);
    };
    device.build_input_stream(config, hear, |_| {}, None).map_err(|e| format!("the microphone can't record: {e}"))
}

/// Debug builds: a 16 kHz mono 16-bit WAV heard as if it were said now, to
/// try the whole of it without speaking.
#[cfg(debug_assertions)]
fn play(path: &std::ffi::OsStr, to: &Mutex<Vec<f32>>, h: &Heard, ended: &mpsc::Receiver<()>) {
    let bytes = std::fs::read(path).unwrap_or_default();
    let all: Vec<f32> = bytes.get(44..).unwrap_or_default().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
    let start = std::time::Instant::now();
    let mut at = 0;
    while ended.recv_timeout(Duration::from_millis(20)) == Err(mpsc::RecvTimeoutError::Timeout) {
        let due = (start.elapsed().as_secs_f32() * RATE as f32) as usize;
        let piece: Vec<f32> = (at..due).map(|i| all.get(i).copied().unwrap_or(0.0)).collect();
        note_level(h, piece.iter().map(|v| v * v).sum(), piece.len());
        to.lock().unwrap().extend(piece);
        at = due;
    }
}
