use super::*;

fn state(info: Info) -> State {
    State {
        playing: true,
        ready: true,
        heard: true,
        at: 0.0,
        since: None,
        seek: None,
        pictures: VecDeque::new(),
        fresh: false,
        sound: VecDeque::new(),
        sound_at: 0.0,
        muted: false,
        last: 0.0,
        pictures_end: false,
        sound_end: false,
        info: Some(info),
        failed: None,
        close: false,
    }
}

const INFO: Info = Info { size: (4, 4), length: 0.0, sound: true };

#[test]
fn sizes_and_times() {
    assert_eq!(fit(3840, 2160, 1920), Some((1920, 1080)));
    assert_eq!(fit(1081, 7, 1920), Some((1082, 8)));
    assert_eq!(fit(0, 7, 1920), None);
    assert_eq!([clock(5.9), clock(65.0), clock(3725.0)], ["0:05", "1:05", "1:02:05"]);
    assert!(is_video_path(Path::new("a/Clip.MP4")) && !is_video_path(Path::new("a/main.ts")) && !is_video_path(Path::new("mp4")));
}

/// Sound that is late is left out, sound that is early waits, and nothing
/// is heard while the clock stands.
#[test]
fn sound_follows_the_clock() {
    let mut s = state(INFO);
    let second = || std::iter::repeat_n(0.5, RATE as usize * CHANNELS);
    let mut out = [1.0; 480];
    s.sound.extend(second());
    s.fill(&mut out);
    assert_eq!((out[0], s.sound.len()), (0.0, RATE as usize * CHANNELS), "the clock stands");
    s.run();
    s.fill(&mut out);
    assert_eq!((out[0], out[479], s.sound.len()), (0.5, 0.5, RATE as usize * CHANNELS - 480));
    s.at = 0.5;
    s.muted = true;
    s.fill(&mut out);
    assert!(out[0] == 0.0 && s.sound_at > 0.5 && s.sound_at < 0.6, "caught up, muted: {}", s.sound_at);
    s.muted = false;
    s.sound_at = 5.0;
    let left = s.sound.len();
    s.fill(&mut out);
    assert_eq!((out[0], s.sound.len()), (0.0, left), "too early");
}

/// Reads clips of many kinds, made with FFmpeg (which has to be on the
/// PATH), with each reader, and plays one: `cargo test live_videos -- --ignored --nocapture`.
#[test]
#[ignore]
fn live_videos_are_read() {
    let dir = crate::temp_dir().join("oak video #1 100% é");
    std::fs::create_dir_all(&dir).unwrap();
    // Blue, its top left quarter red and its bottom right one green.
    let make = |name: &str, size: &str, args: &str| {
        let path = dir.join(name);
        let picture = format!("color=blue:s={size}:r=30:d=4,drawbox=0:0:iw/2:ih/2:red:fill,drawbox=iw/2:ih/2:iw/2:ih/2:lime:fill");
        let out = std::process::Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "lavfi", "-i", &picture, "-f", "lavfi", "-i", "sine=440:r=44100:d=4"]).args(args.split_whitespace()).arg(&path).output().unwrap();
        assert!(out.status.success(), "{name}: {}", String::from_utf8_lossy(&out.stderr));
        path
    };
    let h264 = "-c:v libx264 -pix_fmt yuv420p -c:a aac -ac 1";
    let plain = make("plain.mp4", "1920x1080", h264);
    let turned = dir.join("turned.mp4");
    assert!(std::process::Command::new("ffmpeg").args(["-v", "error", "-y", "-display_rotation", "90", "-i"]).arg(&plain).args(["-c", "copy"]).arg(&turned).status().unwrap().success());
    let clips = [
        (plain.clone(), (1920, 1080), true),
        (turned, (1080, 1920), true),
        (make("large.mp4", "3840x2160", h264), (3840, 2160), true),
        (make("odd.mov", "322x242", h264), (322, 242), true),
        (make("wide pixels.mp4", "720x576", &format!("{h264} -vf setsar=2")), (1440, 576), true),
        (make("silent.mp4", "640x360", "-c:v libx264 -pix_fmt yuv420p -an"), (640, 360), false),
        (make("surround.mkv", "640x360", "-c:v libx264 -pix_fmt yuv420p -c:a ac3 -ac 6"), (640, 360), true),
        (make("surround.mp4", "640x360", "-c:v libx264 -pix_fmt yuv420p -c:a aac -ac 6"), (640, 360), true),
        (make("vp9.webm", "640x360", "-c:v libvpx-vp9 -c:a libopus"), (640, 360), true),
        (make("vp8.webm", "640x360", "-c:v libvpx -c:a libvorbis"), (640, 360), true),
        (make("av1.mp4", "640x360", "-c:v libsvtav1 -c:a aac"), (640, 360), true),
        (make("hevc.mp4", "640x360", "-c:v libx265 -x265-params log-level=error -tag:v hvc1 -c:a aac"), (640, 360), true),
        (make("old.avi", "640x360", "-c:v mpeg4 -c:a mp3"), (640, 360), true),
        (make("old.wmv", "640x360", "-c:v wmv2 -c:a wmav2"), (640, 360), true),
    ];
    let read = |reader: &str, mut d: Box<dyn Decoder>, size: (u32, u32), sound: bool, turned: bool| -> Result<(), String> {
        let info = d.info();
        let check = |ok: bool, what: String| if ok { Ok(()) } else { Err(format!("{reader}: {what}")) };
        check(info.size == size && info.sound == sound && (info.length - 4.0).abs() < 0.2, format!("{info:?}"))?;
        for to in [0.0, 2.5, 1.0] {
            d.seek(to)?;
            let f = loop {
                match d.picture(to)? {
                    Got::Picture(f) => break f,
                    Got::Skipped => {}
                    Got::End => return Err(format!("{reader}: ended at {to}")),
                }
            };
            check((f.at - to).abs() < 0.07, format!("at {} for {to}", f.at))?;
            let [w, h] = f.image.size;
            check(w.max(h) <= MAX_EDGE as usize && ((w as f64 / h as f64) / (size.0 as f64 / size.1 as f64) - 1.0).abs() < 0.02, format!("{w}x{h}"))?;
            let at = |x: usize, y: usize| {
                let p = f.image.pixels[y * h / 4 * w + x * w / 4];
                [p.r(), p.g(), p.b()].map(|v| if v > 128 { 1 } else { 0 })
            };
            // (Turned a quarter against the clock: the red goes bottom left.)
            let corners = [at(1, 1), at(3, 1), at(1, 3), at(3, 3)];
            let (r, g, b) = ([1, 0, 0], [0, 1, 0], [0, 0, 1]);
            check(corners == if turned { [b, g, r, b] } else { [r, b, b, g] }, format!("colors {corners:?}"))?;
            if sound {
                let (mut loud, mut first) = (0f32, None);
                // (It may start before, as the pictures do.)
                while first.is_none_or(|f| f < to + 0.2) {
                    let Some(s) = d.sound()? else { break };
                    if s.at + ((s.samples.len() / CHANNELS) as f64 / RATE as f64) <= to {
                        continue;
                    }
                    if first.is_some_and(|f| s.at > f + 0.3) {
                        break;
                    }
                    first.get_or_insert(s.at);
                    loud = s.samples.iter().fold(loud, |l, v| l.max(v.abs()));
                }
                check(loud > 0.02 && loud < 1.0 && first.is_some_and(|f| (f - to).abs() < 0.3), format!("sound {loud} from {first:?} for {to}"))?;
            }
        }
        Ok(())
    };
    let mut bad = vec![];
    for (path, size, sound) in &clips {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let turned = name.starts_with("turned");
        #[cfg(windows)]
        match media_foundation::Reader::open(path, MAX_EDGE) {
            Ok(d) if d.mute => println!("{name}: Windows can't read its sound"),
            Ok(d) => {
                let r = read("Windows", Box::new(d), *size, *sound, turned);
                println!("{name}: Windows {r:?}");
                bad.extend(r.err().map(|e| format!("{name}: {e}")));
            }
            Err(e) => println!("{name}: Windows can't: {e}"),
        }
        let r = ffmpeg::Reader::open(path, MAX_EDGE).and_then(|d| read("FFmpeg", Box::new(d), *size, *sound, turned));
        println!("{name}: FFmpeg {r:?}");
        bad.extend(r.err().map(|e| format!("{name}: {e}")));
        match probe(path) {
            Ok(i) if i.sound == *sound => {}
            r => bad.push(format!("{name}: {r:?}")),
        }
    }

    let invalid = dir.join("not a video.mp4");
    std::fs::write(&invalid, "not a video").unwrap();
    let (_, files) = crate::tools::display(&dir, &serde_json::json!({"paths": ["plain.mp4", "not a video.mp4"]})).unwrap();
    assert_eq!(files[0]["video"]["size"], serde_json::json!([1920, 1080]));
    assert!(files[1].get("video").is_none() && files[1].get("text").is_none());

    // Played: its clock runs with real time, its pictures come, it ends, and
    // starts over. The file can be written meanwhile.
    let ctx = egui::Context::default();
    let mut p = Player::new(&ctx, &plain, 0.0, true);
    let until = |p: &mut Player, what: &str, f: &dyn Fn(&State) -> bool| {
        let start = Instant::now();
        while !f(&p.shared.lock()) {
            assert!(start.elapsed() < Duration::from_secs(10), "{what}");
            p.tick(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        start.elapsed().as_secs_f64()
    };
    until(&mut p, "it opens", &|s| s.ready);
    p.toggle();
    let took = until(&mut p, "it plays", &|s| s.now() > 1.0);
    let behind = { let s = p.shared.lock(); (s.pictures.front().map(|f| f.at - s.now()), s.sound_at - s.now()) };
    println!("a second took {took:.2} s; the next picture and sound are due in {behind:?}");
    assert!((0.95..1.5).contains(&took) && p.texture.is_some());
    p.seek(3.5);
    until(&mut p, "it ends", &|s| !s.playing);
    {
        let s = p.shared.lock();
        assert_eq!(Some(s.at), s.end());
    }
    std::fs::OpenOptions::new().write(true).truncate(true).open(&plain).expect("others can write the file");
    std::fs::remove_file(&plain).expect("and delete it");
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(bad.is_empty(), "{bad:#?}");
}
