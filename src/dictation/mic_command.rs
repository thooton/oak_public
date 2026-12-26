//! The default microphone, through the recorder the system has: PipeWire's
//! and PulseAudio's `parec` (or `pw-record`), else ALSA's `arecord`. Linked
//! with ALSA instead, Oak wouldn't start on a machine without its library.

use super::{Heard, RATE, note_level};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

/// Each writes 16 kHz mono 16-bit samples, and nothing else, to stdout.
const RECORDERS: [&[&str]; 3] = [
    &["parec", "--raw", "--format=s16le", "--rate=16000", "--channels=1", "--latency-msec=50", "--client-name=Oak"],
    &["pw-record", "--raw", "--format=s16", "--rate=16000", "--channels=1", "-"],
    &["arecord", "-q", "-t", "raw", "-f", "S16_LE", "-r", "16000", "-c", "1"],
];
/// A recorder that gave nothing for this long doesn't work.
const FIRST: Duration = Duration::from_secs(4);
const _: () = assert!(RATE == 16_000);

pub(super) struct Mic {
    /// The recorder, and the thread reading it, which ends with it.
    open: Option<(Child, std::thread::JoinHandle<()>)>,
    raw: Arc<Mutex<Vec<f32>>>,
}

impl Mic {
    pub(super) fn open(h: Arc<Heard>) -> Result<Mic, String> {
        Mic::open_with(h, &RECORDERS)
    }

    fn open_with(h: Arc<Heard>, recorders: &[&[&str]]) -> Result<Mic, String> {
        let mut why = None;
        for r in recorders {
            match record(r, h.clone()) {
                Ok(mic) => return Ok(mic),
                Err(Some(e)) => why = why.or(Some(e)),
                Err(None) => {}
            }
        }
        Err(why.unwrap_or_else(|| "nothing here can record: install pulseaudio-utils (parec), PipeWire's tools (pw-record) or alsa-utils (arecord)".into()))
    }

    /// What was heard since the last call.
    pub(super) fn take(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.raw.lock().unwrap())
    }

    /// Stops recording; what was heard can still be taken.
    pub(super) fn close(&mut self) {
        if let Some((mut child, reader)) = self.open.take() {
            // Its whole group: a child of its own would keep the pipe open.
            // SAFETY: the group is the recorder's, which wasn't waited for yet.
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            let _ = child.wait();
            let _ = reader.join();
        }
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.close();
    }
}

/// `command` recording, once it has given its first sound; or why not
/// (nothing for a program that isn't there).
fn record(command: &[&str], h: Arc<Heard>) -> Result<Mic, Option<String>> {
    let mut child = Command::new(command[0]).args(&command[1..]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).spawn().map_err(|e| {
        (e.kind() != std::io::ErrorKind::NotFound).then(|| format!("the microphone can't be used: {e}"))
    })?;
    let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let raw = Arc::new(Mutex::new(vec![]));
    let (first, is_first) = mpsc::channel();
    let to = raw.clone();
    let reader = std::thread::spawn(move || {
        let mut buf = [0u8; 3200];
        // (A read can end inside a sample.)
        let mut have = 0;
        while let Ok(n @ 1..) = out.read(&mut buf[have..]) {
            have += n;
            let whole = have & !1;
            let samples: Vec<f32> = buf[..whole].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
            note_level(&h, samples.iter().map(|v| v * v).sum(), samples.len());
            to.lock().unwrap().extend(samples);
            buf.copy_within(whole..have, 0);
            have -= whole;
            let _ = first.send(());
        }
    });
    // What it complains of, read to the end so that it never waits for room.
    let (said, says) = mpsc::channel();
    std::thread::spawn(move || {
        let mut s = vec![];
        let _ = err.read_to_end(&mut s);
        let _ = said.send(String::from_utf8_lossy(&s).lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().to_string());
    });
    let heard = is_first.recv_timeout(FIRST);
    let mut mic = Mic { open: Some((child, reader)), raw };
    if heard.is_ok() {
        return Ok(mic);
    }
    mic.close();
    let why = says.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    Err(Some(if why.is_empty() { "no sound came from the microphone".into() } else { format!("the microphone can't be used: {why}") }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recorder_is_heard_and_a_failing_one_passed_over() {
        let h = Arc::new(Heard::default());
        // (Three bytes at first: half a sample waits for its other half.)
        let works = "printf '\\000\\100\\000'; sleep 0.2; printf '\\300'; sleep 30";
        let mut mic = Mic::open_with(h.clone(), &[&["oak-no-such-recorder"], &["sh", "-c", "echo no device >&2; exit 1"], &["sh", "-c", works]]).unwrap();
        let mut heard = mic.take();
        for _ in 0..100 {
            if heard.len() < 2 {
                std::thread::sleep(Duration::from_millis(20));
                heard.extend(mic.take());
            }
        }
        assert_eq!(heard, [0.5, -0.5]);
        assert!(h.level() > 0.9);
        let t = std::time::Instant::now();
        mic.close();
        assert!(t.elapsed() < Duration::from_secs(5));
        let why = |r: &[&[&str]]| Mic::open_with(h.clone(), r).err().unwrap();
        assert_eq!(why(&[&["sh", "-c", "echo no device >&2; exit 1"], &["oak-no-such-recorder"]]), "the microphone can't be used: no device");
        assert!(why(&[&["oak-no-such-recorder"]]).starts_with("nothing here can record"));
    }
}
