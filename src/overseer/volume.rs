//! The computer's own volume: on Windows that of the output it plays through
//! (`IAudioEndpointVolume`, called through its table as `uia.rs` calls its
//! interfaces).

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);

    const ENUMERATOR: Guid = Guid(0xbcde_0395, 0xe52f, 0x467c, [0x8e, 0x3d, 0xc4, 0x57, 0x92, 0x91, 0x69, 0x2e]);
    const I_ENUMERATOR: Guid = Guid(0xa956_64d2, 0x9614, 0x4f35, [0xa7, 0x46, 0xde, 0x8d, 0xb6, 0x36, 0x17, 0xe6]);
    const I_VOLUME: Guid = Guid(0x5cdf_2c82, 0x841e, 0x4546, [0x97, 0x22, 0x0c, 0xf7, 0x40, 0x78, 0x22, 0x9a]);
    const ALL: u32 = 0x17;

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, how: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(class: *const Guid, outer: *mut c_void, context: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
    }

    /// An interface, let go when dropped.
    struct Com(*mut c_void);

    impl Com {
        /// The function at `i` of its table.
        unsafe fn at<F: Copy>(&self, i: usize) -> F {
            unsafe { std::mem::transmute_copy(&*(*(self.0 as *const *const *const c_void)).add(i)) }
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { self.at::<unsafe extern "system" fn(*mut c_void) -> u32>(2)(self.0) };
        }
    }

    struct Joined(bool);

    impl Drop for Joined {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn ok(code: i32, what: &str) -> Result<(), String> {
        if code >= 0 { Ok(()) } else { Err(format!("Windows wouldn't {what} ({:#010x}).", code as u32)) }
    }

    /// The volume (0 to 1) and whether it is muted, after `set` and `mute`
    /// were done, if given.
    pub(crate) fn with(set: impl FnOnce(f32) -> Option<f32>, mute: Option<bool>) -> Result<(f32, bool), String> {
        // SAFETY: each call as the interfaces' headers have it, on what the
        // call before it gave.
        unsafe {
            let _joined = Joined(CoInitializeEx(null_mut(), 0) >= 0);
            let mut p = null_mut();
            ok(CoCreateInstance(&ENUMERATOR, null_mut(), ALL, &I_ENUMERATOR, &mut p), "list its sound outputs")?;
            let devices = Com(p);
            let mut p = null_mut();
            ok(devices.at::<unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> i32>(4)(devices.0, 0, 1, &mut p), "name a sound output")?;
            let device = Com(p);
            let mut p = null_mut();
            ok(device.at::<unsafe extern "system" fn(*mut c_void, *const Guid, u32, *mut c_void, *mut *mut c_void) -> i32>(3)(device.0, &I_VOLUME, ALL, null_mut(), &mut p), "open its volume")?;
            let v = Com(p);
            let get = || {
                let mut now = 0.0f32;
                ok(v.at::<unsafe extern "system" fn(*mut c_void, *mut f32) -> i32>(9)(v.0, &mut now), "say its volume").map(|_| now)
            };
            if let Some(to) = set(get()?) {
                ok(v.at::<unsafe extern "system" fn(*mut c_void, f32, *const Guid) -> i32>(7)(v.0, to.clamp(0.0, 1.0), std::ptr::null()), "change its volume")?;
            }
            if let Some(on) = mute {
                ok(v.at::<unsafe extern "system" fn(*mut c_void, i32, *const Guid) -> i32>(14)(v.0, on as i32, std::ptr::null()), "mute")?;
            }
            let mut muted = 0;
            ok(v.at::<unsafe extern "system" fn(*mut c_void, *mut i32) -> i32>(15)(v.0, &mut muted), "say whether it is muted")?;
            Ok((get()?, muted != 0))
        }
    }

    #[cfg(test)]
    #[test]
    fn the_volume_can_be_read() {
        // (A machine without a sound output says so; nothing is changed.)
        match with(|_| None, None) {
            Ok((v, _)) => assert!((0.0..=1.0).contains(&v)),
            Err(e) => assert!(e.contains("Windows")),
        }
    }
}

/// Elsewhere the sound server's own command: PulseAudio's `pactl` (PipeWire
/// answers it too), else PipeWire's `wpctl`.
#[cfg(not(windows))]
mod imp {
    use std::process::Command;

    /// What a command said, or None where there is no such program.
    fn run(command: &str) -> Result<Option<String>, String> {
        let mut words = command.split(' ');
        let out = Command::new(words.next().unwrap_or_default()).args(words).env("LC_ALL", "C").stdin(std::process::Stdio::null()).output();
        match out {
            Ok(o) if o.status.success() => Ok(Some(String::from_utf8_lossy(&o.stdout).into_owned())),
            Ok(o) => Err(format!("The sound server refused: {}", String::from_utf8_lossy(&o.stderr).trim())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("The sound server can't be asked: {e}")),
        }
    }

    /// pactl's "Volume: front-left: 29491 /  45% / -20.81 dB, ...": the first.
    fn percent(said: &str) -> Option<f32> {
        said.split_whitespace().find_map(|w| w.strip_suffix('%')?.parse::<f32>().ok()).map(|p| p / 100.0)
    }

    /// wpctl's "Volume: 0.45 [MUTED]".
    fn level(said: &str) -> Option<(f32, bool)> {
        Some((said.split_whitespace().nth(1)?.parse().ok()?, said.contains("[MUTED]")))
    }

    fn pactl() -> Result<Option<(f32, bool)>, String> {
        let Some(said) = run("pactl get-sink-volume @DEFAULT_SINK@")? else { return Ok(None) };
        let muted = run("pactl get-sink-mute @DEFAULT_SINK@")?.is_some_and(|m| m.contains("yes"));
        percent(&said).map(|v| Some((v, muted))).ok_or_else(|| "The sound server didn't say its volume.".into())
    }

    fn wpctl() -> Result<Option<(f32, bool)>, String> {
        let Some(said) = run("wpctl get-volume @DEFAULT_AUDIO_SINK@")? else { return Ok(None) };
        level(&said).map(Some).ok_or_else(|| "The sound server didn't say its volume.".into())
    }

    /// The volume (0 to 1) and whether it is muted, after `set` and `mute`
    /// were done, if given.
    pub(crate) fn with(set: impl FnOnce(f32) -> Option<f32>, mute: Option<bool>) -> Result<(f32, bool), String> {
        let (now, by_pactl) = match pactl() {
            Ok(Some(now)) => (now, true),
            // (An error of pactl's stands where there is no wpctl.)
            r => match (wpctl(), r) {
                (Ok(Some(now)), _) => (now, false),
                (_, Err(e)) | (Err(e), _) => return Err(e),
                _ => return Err("Oak changes this computer's volume with pactl or wpctl, and neither is installed.".into()),
            },
        };
        if let Some(to) = set(now.0) {
            let to = to.clamp(0.0, 1.0);
            run(&if by_pactl { format!("pactl set-sink-volume @DEFAULT_SINK@ {:.0}%", to * 100.0) } else { format!("wpctl set-volume @DEFAULT_AUDIO_SINK@ {to:.2}") })?;
        }
        if let Some(on) = mute {
            let on = on as u8;
            run(&if by_pactl { format!("pactl set-sink-mute @DEFAULT_SINK@ {on}") } else { format!("wpctl set-mute @DEFAULT_AUDIO_SINK@ {on}") })?;
        }
        if by_pactl { pactl() } else { wpctl() }?.ok_or_else(|| "The sound server went away.".into())
    }

    #[cfg(test)]
    #[test]
    fn volumes_are_read() {
        assert_eq!(percent("Volume: front-left: 29491 /  45% / -20.81 dB,   front-right: 32768 /  50% / -18.06 dB\n        balance 0.10"), Some(0.45));
        assert_eq!(percent("Volume: none"), None);
        assert_eq!(level("Volume: 0.45 [MUTED]\n"), Some((0.45, true)));
        assert_eq!(level("Volume: 1.00\n"), Some((1.0, false)));
    }
}

pub(crate) use imp::with;

#[cfg(test)]
#[test]
#[ignore = "changes the computer's volume for a moment, and needs a sound output"]
fn sets_the_volume_live() {
    let (was, muted) = with(|_| None, None).unwrap();
    let (now, on) = with(|_| Some(0.4), Some(true)).unwrap();
    with(|_| Some(was), Some(muted)).unwrap();
    assert!((now - 0.4).abs() < 0.02 && on, "{now} {on}");
    let (back, on) = with(|_| None, None).unwrap();
    assert!((back - was).abs() < 0.02 && on == muted, "{back} {on}");
}
