//! Oak's command line on Android (`oak-size`, `oak-notify`), where Oak is a
//! library: loads `liboak.so` beside this program and runs it.

#[cfg(target_os = "android")]
fn main() {
    use std::os::unix::ffi::OsStrExt;
    let run = || -> Option<i32> {
        let lib = std::env::current_exe().ok()?.with_file_name("liboak.so");
        let lib = std::ffi::CString::new(lib.as_os_str().as_bytes()).ok()?;
        // SAFETY: Oak's own library; the function has this type there.
        unsafe {
            let lib = libc::dlopen(lib.as_ptr(), libc::RTLD_NOW);
            if lib.is_null() {
                eprintln!("oak: {}", std::ffi::CStr::from_ptr(libc::dlerror()).to_string_lossy());
                return None;
            }
            let f = libc::dlsym(lib, c"oak_command_line".as_ptr());
            if f.is_null() {
                return None;
            }
            let f: extern "C" fn() -> i32 = std::mem::transmute(f);
            Some(f())
        }
    };
    std::process::exit(run().unwrap_or(127));
}

#[cfg(not(target_os = "android"))]
fn main() {
    eprintln!("Android's; elsewhere the program is `oak`.");
}
