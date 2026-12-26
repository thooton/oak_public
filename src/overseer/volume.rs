//! The computer's own volume: that of the output Windows plays through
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

#[cfg(not(windows))]
mod imp {
    pub(crate) fn with(_set: impl FnOnce(f32) -> Option<f32>, _mute: Option<bool>) -> Result<(f32, bool), String> {
        Err("Oak can change the computer's volume on Windows only: use a command.".into())
    }
}

pub(crate) use imp::with;
