//! A video's sound, through the player the system has: PulseAudio's `pacat`,
//! PipeWire's `pw-play`, else ALSA's `aplay`. (Not linked with ALSA, for the
//! reason `dictation/mic_command.rs` gives.)

use super::{CHANNELS, RATE};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Each plays 48 kHz stereo 32-bit float samples from its stdin.
const PLAYERS: [&[&str]; 3] = [
    &["pacat", "--playback", "--raw", "--format=float32le", "--rate=48000", "--channels=2", "--latency-msec=60", "--client-name=Oak"],
    &["pw-play", "--raw", "--format=f32", "--rate=48000", "--channels=2", "--latency=60ms", "-"],
    &["aplay", "-q", "-t", "raw", "-f", "FLOAT_LE", "-r", "48000", "-c", "2"],
];
const _: () = assert!(RATE == 48_000 && CHANNELS == 2);
/// How much is written at a time.
const STEP: Duration = Duration::from_millis(20);

/// Plays while it lives.
pub(super) struct Speaker {
    stop: Arc<AtomicBool>,
}

impl Speaker {
    /// Plays what `fill` puts in, asked for a little at a time.
    pub(super) fn open(fill: impl FnMut(&mut [f32]) + Send + 'static) -> Option<Speaker> {
        Speaker::open_with(&PLAYERS, fill)
    }

    fn open_with(players: &[&[&str]], mut fill: impl FnMut(&mut [f32]) + Send + 'static) -> Option<Speaker> {
        let mut child = players.iter().find_map(|p| Command::new(p[0]).args(&p[1..]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok())?;
        let mut to = child.stdin.take()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            let mut samples = vec![0f32; (RATE as u128 * STEP.as_millis() / 1000) as usize * CHANNELS];
            let mut due = Instant::now();
            // Written as it is due, so that no more than the player's own
            // delay lies between the picture and its sound.
            while !stopped.load(Ordering::Relaxed) {
                fill(&mut samples);
                let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
                if to.write_all(&bytes).is_err() {
                    break;
                }
                due = (due + STEP).max(Instant::now() - STEP * 2);
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
            }
            drop(to);
            let _ = child.kill();
            let _ = child.wait();
        });
        Some(Speaker { stop })
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
