//! Videos read by FFmpeg (`ffmpeg` and `ffprobe` on the PATH): where the
//! system has no reader of its own, and what that one can't read.

use super::{CHANNELS, Decoder, Frame, Got, Info, RATE, Sound, fit};
use eframe::egui::ColorImage;
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// More pictures a second than this are left out.
const MAX_FPS: f64 = 60.0;

pub(super) struct Reader {
    path: PathBuf,
    info: Info,
    /// The size its pictures are asked for in, and how many a second.
    size: (u32, u32),
    fps: f64,
    /// Where the two started, and how much each has given since.
    from: f64,
    pictures: u64,
    samples: u64,
    video: Option<Child>,
    audio: Option<Child>,
}

fn command(program: &str) -> Command {
    let mut c = Command::new(program);
    c.args(["-v", "error"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// "30000/1001", as FFmpeg gives a rate or a ratio ("4:3" too).
fn ratio(s: &Value) -> Option<f64> {
    let (a, b) = s.as_str()?.split_once(['/', ':'])?;
    let v = a.parse::<f64>().ok()? / b.parse::<f64>().ok()?;
    (v.is_finite() && v > 0.0).then_some(v)
}

impl Reader {
    pub(super) fn open(path: &Path, max_edge: u32) -> Result<Reader, String> {
        let out = command("ffprobe").args(["-protocol_whitelist", "file", "-of", "json", "-show_streams", "-show_format"]).arg(path).output().map_err(|_| "FFmpeg isn't installed".to_string())?;
        let probe: Value = serde_json::from_slice(&out.stdout).map_err(|_| "FFmpeg can't read it".to_string())?;
        let stream = |kind: &str| probe["streams"].as_array().into_iter().flatten().find(|s| s["codec_type"] == kind && s["disposition"]["attached_pic"] != 1);
        let v = stream("video").ok_or("it has no video")?;
        let side = |k: &str| v[k].as_u64().unwrap_or(0) as u32;
        let (mut w, mut h) = (side("width"), side("height"));
        w = (w as f64 * ratio(&v["sample_aspect_ratio"]).unwrap_or(1.0)).round() as u32;
        let turn = v["side_data_list"].as_array().into_iter().flatten().find_map(|d| d["rotation"].as_f64()).unwrap_or(0.0);
        if turn.abs() % 180.0 == 90.0 {
            (w, h) = (h, w);
        }
        let size = fit(w, h, max_edge).ok_or("its size isn't known")?;
        let length = [&probe["format"]["duration"], &v["duration"]].into_iter().find_map(|d| d.as_str()?.parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0)).unwrap_or(0.0);
        let fps = ratio(&v["avg_frame_rate"]).or_else(|| ratio(&v["r_frame_rate"])).unwrap_or(30.0).min(MAX_FPS);
        let info = Info { size: (w, h), length, sound: stream("audio").is_some() };
        Ok(Reader { path: path.to_path_buf(), info, size, fps, from: 0.0, pictures: 0, samples: 0, video: None, audio: None })
    }

    /// `ffmpeg` reading the file from where this is, writing as `how` says.
    fn start(&self, how: &[&str]) -> Result<Child, String> {
        command("ffmpeg")
            .args(["-nostdin", "-ss", &format!("{:.3}", self.from), "-protocol_whitelist", "file", "-i"])
            .arg(&self.path)
            .args(how)
            .arg("-")
            .spawn()
            .map_err(|e| format!("FFmpeg didn't start: {e}"))
    }

    fn stop(&mut self) {
        for mut c in [self.video.take(), self.audio.take()].into_iter().flatten() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Fills `buf` from what `child` writes; how much of it, less only at the end.
fn fill(child: &mut Child, buf: &mut [u8]) -> usize {
    let Some(out) = child.stdout.as_mut() else { return 0 };
    let mut n = 0;
    while n < buf.len() {
        match out.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(got) => n += got,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    n
}

impl Decoder for Reader {
    fn info(&self) -> Info {
        self.info
    }

    fn seek(&mut self, to: f64) -> Result<(), String> {
        self.stop();
        (self.from, self.pictures, self.samples) = (to, 0, 0);
        Ok(())
    }

    fn picture(&mut self, _from: f64) -> Result<Got, String> {
        let (w, h) = self.size;
        if self.video.is_none() {
            self.video = Some(self.start(&["-map", "0:V:0", "-vf", &format!("fps={:.4},scale={w}:{h}", self.fps), "-f", "rawvideo", "-pix_fmt", "rgba"])?);
        }
        let mut buf = vec![0; w as usize * h as usize * 4];
        if fill(self.video.as_mut().unwrap(), &mut buf) < buf.len() {
            return if self.pictures == 0 && self.from == 0.0 { Err("FFmpeg can't read its video".into()) } else { Ok(Got::End) };
        }
        let at = self.from + self.pictures as f64 / self.fps;
        self.pictures += 1;
        Ok(Got::Picture(Frame { at, image: ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &buf) }))
    }

    fn sound(&mut self) -> Result<Option<Sound>, String> {
        if self.audio.is_none() {
            self.audio = Some(self.start(&["-map", "0:a:0", "-f", "f32le", "-ac", &CHANNELS.to_string(), "-ar", &RATE.to_string()])?);
        }
        // A tenth of a second at a time.
        let mut buf = vec![0; RATE as usize / 10 * CHANNELS * 4];
        let n = fill(self.audio.as_mut().unwrap(), &mut buf);
        if n == 0 {
            return Ok(None);
        }
        let samples: Vec<f32> = buf[..n].chunks_exact(4).map(|s| f32::from_le_bytes([s[0], s[1], s[2], s[3]])).collect();
        let at = self.from + self.samples as f64 / RATE as f64;
        self.samples += (samples.len() / CHANNELS) as u64;
        Ok(Some(Sound { at, samples }))
    }
}
