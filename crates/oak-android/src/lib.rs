//! `liboak.so`: Oak as Android starts it (`oak::android`), and its
//! command line for the launcher (`bin/oakrun.rs`).
#![cfg(target_os = "android")]

#[path = "../../oak-app/src/stamp.rs"]
mod stamp;

#[unsafe(no_mangle)]
fn android_main(app: oak::android::AndroidApp) {
    stamp::set();
    oak::android::main(app);
}

/// Oak's command line (`oak --size`): the arguments are the process's own.
#[unsafe(no_mangle)]
extern "C" fn oak_command_line() -> i32 {
    stamp::set();
    // (Every command ends the process itself; what is left would be the
    // window, which only Android opens.)
    if std::env::args().len() < 2 {
        eprintln!("oak: open the app for Oak's window; `oak --help` has the commands");
        return 2;
    }
    oak::main().is_err() as i32
}
