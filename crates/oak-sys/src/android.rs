//! Android, for the rest of Oak: what only Java can do (the keyboard, the
//! clipboard, file dialogs, other apps, staying alive in the background),
//! asked of `OakActivity` (`android/java`) through `call`, and what happened
//! there, which comes back as `Event`s for the window to take each frame
//! (`take_events`).

use jni::objects::{JClass, JObject, JString, JValue};
use jni::refs::Global;
use jni::{EnvUnowned, JavaVM, jni_sig, jni_str};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// What Java tells of (`OakActivity.event`).
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The status bar, notch and navigation bar (left, top, right, bottom)
    /// and the keyboard's height from the bottom edge, in physical pixels.
    Insets { bars: [f32; 4], keyboard: f32 },
    /// The word the keyboard is composing.
    Preedit(String),
    Commit(String),
    /// Characters to delete before and after the cursor.
    Delete { before: usize, after: usize },
    Newline,
    /// A key by name ("backspace", "enter", "left").
    Key(String),
    /// "copy", "cut", "paste" or "all", from the keyboard's own buttons.
    Edit(String),
    /// A file another app gave, copied to where Oak can read it.
    File(PathBuf),
    /// Text another app shared.
    Shared(String),
    /// A tapped notification's conversation or address.
    Open(String),
    /// Something to tell the user.
    Toast(String),
    /// From the phone's speech recognizer (`Ear.java`).
    Speech(Speech),
    Resume,
    Stop,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Speech {
    /// What is being said, which may still change.
    Saying(String),
    /// What was said up to a pause.
    Said(String),
    /// How loud it is, 0 to 1.
    Level(f32),
    End(Result<(), String>),
}

type Hook = Arc<dyn Fn() + Send + Sync>;

static VM: OnceLock<JavaVM> = OnceLock::new();
static ACTIVITY: Mutex<Option<Arc<Global<JObject<'static>>>>> = Mutex::new(None);
static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static AWAY: AtomicBool = AtomicBool::new(false);
static WAKE: Mutex<Option<Hook>> = Mutex::new(None);
static CLOSING: Mutex<Option<Hook>> = Mutex::new(None);

/// Before anything else here, as the app starts.
///
/// # Safety
/// `vm` is the process's `JavaVM` and `activity` a live JNI reference to
/// its `OakActivity` (`AndroidApp::vm_as_ptr`, `activity_as_ptr`).
pub unsafe fn init(vm: *mut c_void, activity: *mut c_void) {
    // SAFETY: the caller's promise.
    let vm = VM.get_or_init(|| unsafe { JavaVM::from_raw(vm.cast()) });
    let kept = vm.attach_current_thread(|env| -> jni::errors::Result<_> {
        // SAFETY: the caller's promise; borrowed, so not deleted here.
        let activity = std::mem::ManuallyDrop::new(unsafe { JObject::from_raw(env, activity.cast()) });
        env.new_global_ref(&*activity)
    });
    match kept {
        Ok(a) => *ACTIVITY.lock().unwrap() = Some(Arc::new(a)),
        Err(e) => eprintln!("oak: no activity: {e}"),
    }
}

/// `wake` runs when an event came (on Java's threads); `closing` as the
/// window goes for good, before the process ends.
pub fn hooks(wake: impl Fn() + Send + Sync + 'static, closing: impl Fn() + Send + Sync + 'static) {
    *WAKE.lock().unwrap() = Some(Arc::new(wake));
    *CLOSING.lock().unwrap() = Some(Arc::new(closing));
}

/// The process's `JavaVM` and a reference to the activity that stays good:
/// what a plugin's own libraries need of Java (`oak_plugin_android`).
pub fn pointers() -> Option<(*mut c_void, *mut c_void)> {
    let vm = VM.get()?.get_raw().cast();
    // (The process ends with its activity, so the reference outlives use.)
    let activity = ACTIVITY.lock().unwrap().as_ref()?.as_obj().as_raw().cast();
    Some((vm, activity))
}

/// Whether Oak isn't on the screen, where nothing of it is drawn.
pub fn away() -> bool {
    AWAY.load(Ordering::Relaxed)
}

/// What happened since this was last asked.
pub fn take_events() -> Vec<Event> {
    std::mem::take(&mut *EVENTS.lock().unwrap())
}

/// Asks `OakActivity.call`. None when it answers no, or couldn't.
pub fn call(what: &str, arg: &str) -> Option<String> {
    let vm = VM.get()?;
    // (Not held during the call: a file dialog keeps it waiting for long.)
    let activity = ACTIVITY.lock().unwrap().clone()?;
    let answer = vm.attach_current_thread(|env| -> jni::errors::Result<Option<String>> {
        let what = env.new_string(what)?;
        let arg = env.new_string(arg)?;
        let got = env
            .call_method(
                activity.as_obj(),
                jni_str!("call"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"),
                &[JValue::Object(&what), JValue::Object(&arg)],
            )?
            .l()?;
        if got.is_null() {
            return Ok(None);
        }
        let got = env.cast_local::<JString>(got)?;
        Ok(Some(got.try_to_string(env)?))
    });
    answer.unwrap_or_else(|e| {
        eprintln!("oak: Android refused {what}: {e}");
        None
    })
}

/// Tells the user something, from any thread.
pub fn tell(text: &str) {
    happened(Event::Toast(text.into()));
}

/// Opens a web address, or a file or folder by its path, as `open::that`
/// does elsewhere.
pub fn open(what: &str) -> std::io::Result<()> {
    let path = what.strip_prefix("file://").unwrap_or(what);
    if Path::new(path).is_dir() {
        call("folder", path);
        return Ok(());
    }
    call("view", path).map(|_| ()).ok_or_else(|| std::io::Error::other("no app opens this"))
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_thooton_oak_OakActivity_event<'l>(mut env: EnvUnowned<'l>, _: JClass<'l>, kind: JString<'l>, text: JString<'l>, a: i32, b: i32) {
    let said = env
        .with_env(|env| -> jni::errors::Result<(String, String)> { Ok((kind.try_to_string(env)?, text.try_to_string(env)?)) })
        .into_outcome();
    let jni::Outcome::Ok((kind, text)) = said else { return };
    let n = |v: i32| v.max(0) as usize;
    let event = match kind.as_str() {
        "insets" => {
            let mut bars = [0.0; 4];
            for (to, v) in bars.iter_mut().zip(text.split(' ')) {
                *to = v.parse().unwrap_or(0.0);
            }
            Event::Insets { bars, keyboard: a as f32 }
        }
        "preedit" => Event::Preedit(text),
        "commit" => Event::Commit(text),
        "delete" => Event::Delete { before: n(a), after: n(b) },
        "newline" => Event::Newline,
        "key" => Event::Key(text),
        "edit" => Event::Edit(text),
        "file" => Event::File(text.into()),
        "shared" => Event::Shared(text),
        "open" => Event::Open(text),
        "toast" => Event::Toast(text),
        "speech" => Event::Speech(match a {
            0 => Speech::Saying(text),
            1 => Speech::Said(text),
            2 => Speech::Level(b as f32 / 1000.0),
            3 => Speech::End(Ok(())),
            _ => Speech::End(Err(text)),
        }),
        "resume" => Event::Resume,
        "stop" => Event::Stop,
        _ => return,
    };
    match event {
        Event::Resume => AWAY.store(false, Ordering::Relaxed),
        Event::Stop => AWAY.store(true, Ordering::Relaxed),
        _ => {}
    }
    happened(event);
}

/// Queues `event` for the window's next frame, and asks for one.
fn happened(event: Event) {
    EVENTS.lock().unwrap().push(event);
    let wake = WAKE.lock().unwrap().clone();
    if let Some(wake) = wake {
        wake();
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_thooton_oak_OakActivity_closing<'l>(_: EnvUnowned<'l>, _: JClass<'l>) {
    let closing = CLOSING.lock().unwrap().clone();
    if let Some(closing) = closing {
        closing();
    }
    // The process ends with its window, as elsewhere: Android would keep it,
    // with Oak's statics, for the next one.
    std::process::exit(0);
}
