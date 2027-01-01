// `oak --window ...`: run a GUI app on a hidden desktop and drive it from
// the command line, so an agent can launch, click, type into and screenshot
// a window without touching the user's screen, mouse, keyboard or focus.
//
// The app is started on a separate Win32 desktop ("oak-apps" by default) in
// the user's window station. Nothing on it is ever shown; its windows still
// paint (GPU apps included), and PrintWindow copies them out. Input is posted
// straight to the window as mouse and keyboard messages, so the real cursor
// and the foreground window never change. CREATE_NO_WINDOW suppresses
// consoles: Windows Terminal can otherwise open those on the real desktop.
//
// `launch` keeps running while the app does (start it with TASK_NEW): the
// app's output comes through it, and stopping it stops the app. Ordinary
// args use C-runtime quoting; cmd.exe /c and /k get their command text
// verbatim, enclosed once with /s so cmd strips only that outer pair.
//
// Inside Oak the same is done in-process (`on_desktop`): the WINDOW tool
// (`window_tool.rs`) and the live view's input (`window_view.rs`) run their
// steps on one thread attached to the hidden desktop.

use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Threading::{
    AttachThreadInput, CREATE_NO_WINDOW, CreateProcessW, GetCurrentThreadId, GetExitCodeProcess, INFINITE, PROCESS_INFORMATION, STARTF_USESTDHANDLES,
    STARTUPINFOW, WaitForSingleObject,
};

type Hwnd = *mut c_void;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct RectI {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_ppm: i32,
    y_ppm: i32,
    clr_used: u32,
    clr_important: u32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateDesktopW(name: *const u16, device: *const u16, devmode: *const c_void, flags: u32, access: u32, sa: *const c_void) -> *mut c_void;
    fn OpenDesktopW(name: *const u16, flags: u32, inherit: i32, access: u32) -> *mut c_void;
    fn CloseDesktop(desk: *mut c_void) -> i32;
    fn SetThreadDesktop(desk: *mut c_void) -> i32;
    fn EnumDesktopWindows(desk: *mut c_void, f: unsafe extern "system" fn(Hwnd, isize) -> i32, l: isize) -> i32;
    fn GetWindowThreadProcessId(h: Hwnd, pid: *mut u32) -> u32;
    fn IsWindowVisible(h: Hwnd) -> i32;
    fn IsWindow(h: Hwnd) -> i32;
    fn GetWindowTextW(h: Hwnd, buf: *mut u16, n: i32) -> i32;
    fn GetWindowTextLengthW(h: Hwnd) -> i32;
    fn GetClientRect(h: Hwnd, r: *mut RectI) -> i32;
    fn GetWindowRect(h: Hwnd, r: *mut RectI) -> i32;
    fn PostMessageW(h: Hwnd, msg: u32, w: usize, l: isize) -> i32;
    fn SetWindowPos(h: Hwnd, after: Hwnd, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn PrintWindow(h: Hwnd, dc: *mut c_void, flags: u32) -> i32;
    fn GetDC(h: Hwnd) -> *mut c_void;
    fn ReleaseDC(h: Hwnd, dc: *mut c_void) -> i32;
    fn VkKeyScanW(ch: u16) -> i16;
    fn MapVirtualKeyW(code: u32, map: u32) -> u32;
    fn GetKeyboardState(state: *mut u8) -> i32;
    fn SetKeyboardState(state: *const u8) -> i32;
    fn SetProcessDpiAwarenessContext(ctx: isize) -> i32;
    fn GetCursorPos(p: *mut [i32; 2]) -> i32;
    fn SetCursorPos(x: i32, y: i32) -> i32;
    fn ClientToScreen(h: Hwnd, p: *mut [i32; 2]) -> i32;
    fn ScreenToClient(h: Hwnd, p: *mut [i32; 2]) -> i32;
    fn WindowFromPoint(p: Pt) -> Hwnd;
    fn ChildWindowFromPointEx(h: Hwnd, p: Pt, flags: u32) -> Hwnd;
    fn MapWindowPoints(from: Hwnd, to: Hwnd, p: *mut [i32; 2], n: u32) -> i32;
    fn GetGUIThreadInfo(thread: u32, info: *mut GuiThreadInfo) -> i32;
    fn GetAncestor(h: Hwnd, flags: u32) -> Hwnd;
    fn EnumWindows(f: unsafe extern "system" fn(Hwnd, isize) -> i32, l: isize) -> i32;
    fn GetWindow(h: Hwnd, cmd: u32) -> Hwnd;
    fn GetWindowLongPtrW(h: Hwnd, index: i32) -> isize;
    fn GetClassNameW(h: Hwnd, buf: *mut u16, n: i32) -> i32;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmGetWindowAttribute(h: Hwnd, attr: u32, value: *mut c_void, size: u32) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteW(
        hwnd: Hwnd,
        operation: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show_cmd: i32,
    ) -> isize;
}

thread_local! {
    /// Input to a window of the user's own desktop: nothing may move it
    /// (see `under_cursor`).
    static GENTLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Pt {
    x: i32,
    y: i32,
}

#[repr(C)]
struct GuiThreadInfo {
    size: u32,
    flags: u32,
    active: Hwnd,
    focus: Hwnd,
    capture: Hwnd,
    menu_owner: Hwnd,
    move_size: Hwnd,
    caret: Hwnd,
    caret_rect: RectI,
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(dc: *mut c_void) -> *mut c_void;
    fn CreateCompatibleBitmap(dc: *mut c_void, w: i32, h: i32) -> *mut c_void;
    fn SelectObject(dc: *mut c_void, obj: *mut c_void) -> *mut c_void;
    fn DeleteObject(obj: *mut c_void) -> i32;
    fn DeleteDC(dc: *mut c_void) -> i32;
    fn GetDIBits(dc: *mut c_void, bmp: *mut c_void, start: u32, lines: u32, bits: *mut c_void, info: *mut BitmapInfoHeader, usage: u32) -> i32;
}

const GENERIC_ALL: u32 = 0x1000_0000;
/// SetWindowPos: no move, no z-order change, no activation.
const SWP_MOVE_ONLY: u32 = 0x0002 | 0x0004 | 0x0010;
/// SetWindowPos: no size, no z-order change, no activation.
const SWP_SIZE_ONLY: u32 = 0x0001 | 0x0004 | 0x0010;
const WM_CLOSE: u32 = 0x0010;
const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_CHAR: u32 = 0x0102;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSKEYUP: u32 = 0x0105;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_MOUSEWHEEL: u32 = 0x020A;
const MK_LBUTTON: usize = 1;
const MK_RBUTTON: usize = 2;
const VK_SHIFT: u8 = 0x10;
const VK_CONTROL: u8 = 0x11;
const VK_MENU: u8 = 0x12;

pub const HELP: &str = "\
oak --window: run a GUI app on a hidden desktop and drive it, without touching
the user's screen, mouse, keyboard or focus.

  launch [--desktop D] [--size WxH] -- PROGRAM [ARGS...]
      Starts PROGRAM on the hidden desktop and prints its window once it
      appears. Keeps running while the app does, passing on its output:
      start it with EXECUTE `background: true`; stopping that task closes
      the app.
      Arguments are literal, except cmd.exe /c or /k: pass the whole command
      as one argument, quoted for cmd (not C backslash-escaped quotes).
      Oak adds /s and an outer quote pair for cmd to strip.
  list                      Windows on the desktop: id, process, size, title.
  shot FILE.png             Screenshot of the window's client area.
  record DIR SECONDS [FPS]  Screenshots in a row (default 30 a second) into
                            DIR as 00000.bmp, 00001.bmp...: a video's frames
                            (ffmpeg -framerate FPS -i DIR/%05d.bmp out.mp4).
                            Stops early when DIR/stop exists.
  click X Y [--right] [--double]
  move X Y                  Move the pointer (hover).
  drag X1 Y1 X2 Y2 [--right] [--throw]
                            --throw: quick, let go while still moving.
  scroll X Y LINES          Wheel at X,Y; positive LINES scroll up.
  type TEXT                 Types the text.
  key KEY                   e.g. enter, tab, escape, backspace, delete, up,
                            down, left, right, home, end, pageup, pagedown,
                            f1-f12, space, a, 7, ctrl+a, shift+tab, alt+f4.
  resize W H                Sets the window's outer size.
  close                     Asks every window on the desktop to close.

Coordinates are pixels in the window's client area, the same as in the
screenshot. Commands act on the largest window on the desktop; pass
--window ID (from list) for another one, e.g. a dialog. Input commands
wait --wait MS (default 300) afterwards so the app can repaint before a shot.

A window on a hidden desktop is never under the real cursor, so Windows tells
the app the pointer left right after each move; an app that drops the
pointer then shows no hover and can lose a drag. Launched apps get
OAK_HIDDEN_DESKTOP set (to the desktop's name) and can ignore it: Oak does.
";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

struct Opts {
    desktop: String,
    window: Option<usize>,
    wait: u64,
    rest: Vec<String>,
    flags: Vec<String>,
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts { desktop: "oak-apps".into(), window: None, wait: 300, rest: vec![], flags: vec![] };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--" => {
                o.rest.push("--".into());
                o.rest.extend(it.by_ref().cloned());
            }
            "--desktop" => o.desktop = value("--desktop")?,
            "--window" => o.window = Some(parse_id(&value("--window")?)?),
            "--wait" => o.wait = value("--wait")?.parse().map_err(|_| "--wait takes milliseconds")?,
            "--size" => {
                o.flags.push("--size".into());
                o.flags.push(value("--size")?);
            }
            f if f.starts_with("--") => o.flags.push(f.to_string()),
            _ => o.rest.push(a.clone()),
        }
    }
    Ok(o)
}

fn parse_id(s: &str) -> Result<usize, String> {
    let s = s.trim();
    let r = match s.strip_prefix("0x") {
        Some(h) => usize::from_str_radix(h, 16),
        None => s.parse(),
    };
    r.map_err(|_| format!("Not a window id: {s}"))
}

/// Entry point for `oak --window ARGS`. Returns the exit code.
pub fn main(args: &[String]) -> i32 {
    unsafe { SetProcessDpiAwarenessContext(-4) }; // per-monitor v2: real pixels
    match run(args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("oak --window: {e}");
            1
        }
    }
}

fn run(args: &[String]) -> Result<i32, String> {
    let Some(cmd) = args.first() else {
        print!("{HELP}");
        return Ok(0);
    };
    let o = parse(&args[1..])?;
    let n = |i: usize| -> Result<i32, String> {
        o.rest.get(i).ok_or(format!("{cmd}: missing argument {}", i + 1))?.parse::<i32>().map_err(|_| format!("{cmd}: argument {} must be a number", i + 1))
    };
    let flag = |f: &str| o.flags.iter().any(|x| x == f);
    if cmd == "launch" {
        return launch(&o);
    }
    if matches!(cmd.as_str(), "help" | "--help" | "-h") {
        print!("{HELP}");
        return Ok(0);
    }
    // Read before switching desktops: the cursor can't be read from a
    // thread on a desktop that isn't the one receiving input.
    read_cursor();
    let desk = Desktop::open(&o.desktop)?;
    match cmd.as_str() {
        "list" => {
            let ws = desk.windows();
            if ws.is_empty() {
                println!("No windows on desktop {}.", o.desktop);
            }
            for w in ws {
                println!("{}", describe(w));
            }
            return Ok(0);
        }
        "close" => {
            let ws = desk.windows();
            for &w in &ws {
                unsafe { PostMessageW(w as Hwnd, WM_CLOSE, 0, 0) };
            }
            println!("Asked {} window(s) to close.", ws.len());
            return Ok(0);
        }
        _ => {}
    }
    let w = desk.target(o.window)? as Hwnd;
    match cmd.as_str() {
        "shot" => {
            let path = o.rest.first().ok_or("shot: give a file name, e.g. shot out.png")?;
            let (width, height) = shot(w, std::path::Path::new(path))?;
            println!("Saved {width}x{height} screenshot of {} to {path}", title(w));
            return Ok(0);
        }
        "record" => {
            let dir = std::path::Path::new(o.rest.first().ok_or("record: give a folder for the frames")?);
            let secs = n(1)?.max(1) as f64;
            let fps = o.rest.get(2).map_or(Ok(30), |_| n(2))?.clamp(1, 120) as f64;
            std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
            let (start, every) = (Instant::now(), Duration::from_secs_f64(1.0 / fps));
            let total = (secs * fps).round() as u32;
            // Files are written on another thread, so a slow disk doesn't
            // slow the captures.
            let (tx, rx) = std::sync::mpsc::channel::<(u32, std::sync::Arc<(u32, u32, Vec<u8>)>)>();
            let out = dir.to_path_buf();
            let writer = std::thread::spawn(move || -> Result<(), String> {
                for (i, f) in rx {
                    write_bmp(&out.join(format!("{i:05}.bmp")), f.0, f.1, &f.2)?;
                }
                Ok(())
            });
            let mut count = 0u32;
            while count < total && !dir.join("stop").exists() {
                if let Some(wait) = (start + every * count).checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
                // Each frame of the video is the first capture at or after
                // its time: one that came late fills the frames it missed.
                let slot = ((start.elapsed().as_secs_f64() * fps).round() as u32).min(total - 1);
                let frame = std::sync::Arc::new(capture(w)?);
                while count <= slot {
                    tx.send((count, frame.clone())).map_err(|_| "The writer stopped.")?;
                    count += 1;
                }
            }
            drop(tx);
            writer.join().map_err(|_| "The writer panicked.")??;
            println!("Recorded {count} frames ({fps} a second) of {} to {}", title(w), dir.display());
            return Ok(0);
        }
        "click" => {
            let (x, y) = (n(0)?, n(1)?);
            let (right, double) = (flag("--right"), flag("--double"));
            click(w, x, y, right, double);
        }
        "move" => {
            let (x, y) = (n(0)?, n(1)?);
            point_at(w, x, y, 0);
        }
        "drag" => drag(w, (n(0)?, n(1)?), (n(2)?, n(3)?), flag("--right"), flag("--throw")),
        "scroll" => scroll(w, n(0)?, n(1)?, n(2)? * 120),
        "type" => type_text(w, &o.rest.iter().map(|a| unmangle(a)).collect::<Vec<_>>().join(" ")),
        "key" => key(w, o.rest.first().ok_or("key: which key?")?)?,
        "resize" => resize(w, n(0)?, n(1)?),
        other => return Err(format!("Unknown command {other}. Run `oak --window help`.")),
    }
    std::thread::sleep(Duration::from_millis(o.wait));
    Ok(0)
}

/// The hidden desktop, attached to this thread so its windows can be
/// enumerated, captured and sent input.
pub struct Desktop(*mut c_void);

impl Desktop {
    fn open(name: &str) -> Result<Desktop, String> {
        let h = unsafe { OpenDesktopW(wide(name).as_ptr(), 0, 0, GENERIC_ALL) };
        if h.is_null() {
            return Err(format!("No desktop {name}: nothing has been launched on it (or it has all closed)."));
        }
        if unsafe { SetThreadDesktop(h) } == 0 {
            return Err(format!("Couldn't switch to desktop {name}: {}", std::io::Error::last_os_error()));
        }
        Ok(Desktop(h))
    }

    fn create(name: &str) -> Result<Desktop, String> {
        let w = wide(name);
        let h = unsafe { CreateDesktopW(w.as_ptr(), std::ptr::null(), std::ptr::null(), 0, GENERIC_ALL, std::ptr::null()) };
        if h.is_null() {
            return Err(format!("Couldn't create desktop {name}: {}", std::io::Error::last_os_error()));
        }
        Ok(Desktop(h))
    }

    /// Visible, titled top-level windows, largest first.
    fn windows(&self) -> Vec<usize> {
        unsafe extern "system" fn each(h: Hwnd, l: isize) -> i32 {
            let out = unsafe { &mut *(l as *mut Vec<usize>) };
            if unsafe { IsWindowVisible(h) != 0 && GetWindowTextLengthW(h) > 0 } {
                out.push(h as usize);
            }
            1
        }
        let mut out: Vec<usize> = vec![];
        unsafe { EnumDesktopWindows(self.0, each, &mut out as *mut _ as isize) };
        out.sort_by_key(|&w| std::cmp::Reverse(area(w as Hwnd)));
        out
    }

    fn target(&self, id: Option<usize>) -> Result<usize, String> {
        match id {
            Some(w) if unsafe { IsWindow(w as Hwnd) } != 0 => Ok(w),
            Some(w) => Err(format!("No window {w:#x}.")),
            None => self.windows().first().copied().ok_or("No windows on the desktop. Launch an app first.".into()),
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe { CloseDesktop(self.0) };
    }
}

fn area(w: Hwnd) -> i64 {
    let mut r = RectI::default();
    unsafe { GetWindowRect(w, &mut r) };
    (r.right - r.left) as i64 * (r.bottom - r.top) as i64
}

fn title(w: Hwnd) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(w, buf.as_mut_ptr(), 512) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn client_size(w: Hwnd) -> (i32, i32) {
    let mut r = RectI::default();
    unsafe { GetClientRect(w, &mut r) };
    (r.right, r.bottom)
}

fn pid_of(w: usize) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(w as Hwnd, &mut pid) };
    pid
}

/// Process `root` and every process it started, and they started, now.
fn descendants(root: u32) -> Vec<u32> {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    let mut pairs = vec![];
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap as isize == -1 {
            return vec![root];
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut e) != 0 {
            loop {
                pairs.push((e.th32ProcessID, e.th32ParentProcessID));
                if Process32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        let p = out[i];
        out.extend(pairs.iter().filter(|(c, parent)| *parent == p && *c != p && !out.contains(c)).map(|(c, _)| *c).collect::<Vec<_>>());
        i += 1;
    }
    out
}

fn describe(w: usize) -> String {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(w as Hwnd, &mut pid) };
    let (cw, ch) = client_size(w as Hwnd);
    format!("window {w:#x}  pid {pid}  {cw}x{ch}  \"{}\"", title(w as Hwnd))
}

fn xy(x: i32, y: i32) -> isize {
    ((y as u16 as u32) << 16 | x as u16 as u32) as isize
}

fn post(w: Hwnd, msg: u32, wp: usize, lp: isize) {
    unsafe { PostMessageW(w, msg, wp, lp) };
}

/// The window a press went to while its button is held: the moves and the
/// release go to it, as with real input (the capture).
static PRESSED: std::sync::Mutex<Option<usize>> = std::sync::Mutex::new(None);

/// The window that gets the mouse at client point x,y of top-level `w`:
/// its deepest visible, enabled child there (classic apps are made of
/// child controls, and posted input isn't routed to them as real input
/// is), or the one pressed while a button is held; and the point in that
/// window's client coordinates.
fn mouse_target(w: Hwnd, x: i32, y: i32) -> (Hwnd, i32, i32) {
    let mut pt = [x, y];
    if let Some(p) = *PRESSED.lock().unwrap()
        && unsafe { IsWindow(p as Hwnd) } != 0
    {
        unsafe { MapWindowPoints(w, p as Hwnd, &mut pt, 1) };
        return (p as Hwnd, pt[0], pt[1]);
    }
    let mut cur = w;
    for _ in 0..32 {
        // CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT
        let child = unsafe { ChildWindowFromPointEx(cur, Pt { x: pt[0], y: pt[1] }, 1 | 2 | 4) };
        if child.is_null() || child == cur {
            break;
        }
        unsafe { MapWindowPoints(cur, child, &mut pt, 1) };
        cur = child;
    }
    (cur, pt[0], pt[1])
}

/// A mouse message at client point x,y of `w`, to the window there.
fn mouse(w: Hwnd, msg: u32, wp: usize, x: i32, y: i32) {
    let (t, cx, cy) = mouse_target(w, x, y);
    let down = matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | 0x0207 | WM_LBUTTONDBLCLK);
    let up = matches!(msg, WM_LBUTTONUP | WM_RBUTTONUP | 0x0208);
    post(t, msg, wp, xy(cx, cy));
    if down {
        *PRESSED.lock().unwrap() = Some(t as usize);
    } else if up && wp & (MK_LBUTTON | MK_RBUTTON | 0x10) == 0 {
        *PRESSED.lock().unwrap() = None;
    }
}

/// The window keys go to in top-level `w`: its thread's focused one when
/// that is within `w`, else `w`.
fn key_target(w: Hwnd) -> Hwnd {
    let thread = unsafe { GetWindowThreadProcessId(w, std::ptr::null_mut()) };
    let mut g: GuiThreadInfo = unsafe { std::mem::zeroed() };
    g.size = std::mem::size_of::<GuiThreadInfo>() as u32;
    if unsafe { GetGUIThreadInfo(thread, &mut g) } != 0 && !g.focus.is_null() && unsafe { GetAncestor(g.focus, 2) } == w {
        return g.focus; // GA_ROOT
    }
    w
}

/// Where the real mouse cursor was when the command (or `on_desktop` job)
/// started.
static CURSOR: std::sync::Mutex<Option<[i32; 2]>> = std::sync::Mutex::new(None);

/// Reads the real cursor; only from a thread on the desktop receiving input.
fn read_cursor() {
    let mut cursor = [0i32; 2];
    if unsafe { GetCursorPos(&mut cursor) } != 0 {
        *CURSOR.lock().unwrap() = Some(cursor);
    }
}

/// Moves the hidden window (never the cursor) so that its client point
/// x,y lies under the real mouse cursor. Windows decides whether the
/// pointer has left a window by where the real cursor is; if it isn't over
/// the window, the app is told at once that the pointer left, and a click
/// or hover posted to it can be dropped.
fn under_cursor(w: Hwnd, x: i32, y: i32) {
    if GENTLE.with(|g| g.get()) {
        return; // the user's window stays where they put it
    }
    let Some(cursor) = *CURSOR.lock().unwrap() else { return };
    let mut origin = [0i32; 2];
    let mut r = RectI::default();
    unsafe {
        ClientToScreen(w, &mut origin);
        GetWindowRect(w, &mut r);
    }
    let (dx, dy) = (cursor[0] - (origin[0] + x), cursor[1] - (origin[1] + y));
    if (dx, dy) != (0, 0) {
        unsafe { SetWindowPos(w, std::ptr::null_mut(), r.left + dx, r.top + dy, 0, 0, SWP_SIZE_ONLY) };
    }
}

/// Brings the pointer to client point x,y: the window under the real
/// cursor, then a move there, from a pixel off. After the hidden desktop's
/// "pointer left" the app knows no position, and a move to where it was
/// before is dropped as no move (winit), so a press or release would come
/// with no position and be ignored; every button or wheel message follows
/// this.
fn point_at(w: Hwnd, x: i32, y: i32, buttons: usize) {
    under_cursor(w, x, y);
    mouse(w, WM_MOUSEMOVE, buttons, x + 1, y);
    mouse(w, WM_MOUSEMOVE, buttons, x, y);
}

fn drag(w: Hwnd, (x1, y1): (i32, i32), (x2, y2): (i32, i32), right: bool, throw: bool) {
    let (down, up, held) = if right { (WM_RBUTTONDOWN, WM_RBUTTONUP, MK_RBUTTON) } else { (WM_LBUTTONDOWN, WM_LBUTTONUP, MK_LBUTTON) };
    point_at(w, x1, y1, 0);
    mouse(w, down, held, x1, y1);
    // Fast enough to feel responsive while still giving apps several frames
    // so a drag doesn't read as a click.
    let (steps, ms) = if throw { (6, 8) } else { (10, 12) };
    for i in 1..=steps {
        let (x, y) = (x1 + (x2 - x1) * i / steps, y1 + (y2 - y1) * i / steps);
        std::thread::sleep(Duration::from_millis(ms));
        under_cursor(w, x, y);
        mouse(w, WM_MOUSEMOVE, held, x, y);
    }
    if !throw {
        std::thread::sleep(Duration::from_millis(12));
        point_at(w, x2, y2, held);
    }
    mouse(w, up, 0, x2, y2);
}

/// The wheel at client point x,y: `delta` in wheel units (120 a line,
/// positive up).
fn scroll(w: Hwnd, x: i32, y: i32, delta: i32) {
    point_at(w, x, y, 0);
    // The wheel message carries screen coordinates.
    let mut at = [x, y];
    unsafe { ClientToScreen(w, &mut at) };
    let (t, _, _) = mouse_target(w, x, y);
    post(t, WM_MOUSEWHEEL, (delta as i16 as u16 as usize) << 16, xy(at[0], at[1]));
}

fn type_text(w: Hwnd, text: &str) {
    if is_winit(key_target(w)) {
        for c in text.chars() {
            if c < ' ' {
                type_unit(w, c as u16); // (Enter and Tab are keys.)
            } else {
                type_winit(key_target(w), c);
            }
        }
        return;
    }
    for unit in text.encode_utf16() {
        type_unit(w, unit);
    }
}

/// Sets the window's outer size.
fn resize(w: Hwnd, width: i32, height: i32) {
    unsafe { SetWindowPos(w, std::ptr::null_mut(), 0, 0, width, height, SWP_MOVE_ONLY) };
}

fn click(w: Hwnd, x: i32, y: i32, right: bool, double: bool) {
    let (down, up, mk, dbl) =
        if right { (WM_RBUTTONDOWN, WM_RBUTTONUP, MK_RBUTTON, WM_RBUTTONDOWN) } else { (WM_LBUTTONDOWN, WM_LBUTTONUP, MK_LBUTTON, WM_LBUTTONDBLCLK) };
    point_at(w, x, y, 0);
    mouse(w, down, mk, x, y);
    mouse(w, up, 0, x, y);
    if double {
        mouse(w, WM_MOUSEMOVE, 0, x, y);
        mouse(w, dbl, mk, x, y);
        mouse(w, up, 0, x, y);
    }
}

/// The lParam of a key message for virtual key `vk`.
fn key_lparam(vk: u8, up: bool) -> isize {
    let scan = unsafe { MapVirtualKeyW(vk as u32, 0) }; // MAPVK_VK_TO_VSC
    let extended = matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C) as u32; // page/end/home/arrows/ins/del/win
    let mut l = 1 | (scan & 0xFF) << 16 | extended << 24;
    if up {
        l |= 0xC000_0000;
    }
    l as isize
}

/// The virtual key of the left-hand copy of modifier `m`.
fn side_key(m: u8) -> u8 {
    match m {
        VK_SHIFT => 0xA0,
        VK_CONTROL => 0xA2,
        _ => 0xA4,
    }
}

/// Holds modifier keys down in the app's keyboard state for one key press.
/// Posted messages don't change it, and apps ask GetKeyState whether Ctrl
/// is down, so share the app thread's input state and set it there.
struct Held {
    thread: u32,
    before: [u8; 256],
}

impl Held {
    fn press(w: Hwnd, mods: &[u8]) -> Option<Held> {
        if mods.is_empty() {
            return None;
        }
        let thread = unsafe { GetWindowThreadProcessId(w, std::ptr::null_mut()) };
        unsafe { AttachThreadInput(GetCurrentThreadId(), thread, 1) };
        let mut before = [0u8; 256];
        unsafe { GetKeyboardState(before.as_mut_ptr()) };
        let mut state = before;
        for &m in mods {
            state[m as usize] |= 0x80;
            // (The left key too: apps ask the side-specific one.)
            state[side_key(m) as usize] |= 0x80;
            post(w, if m == VK_MENU { WM_SYSKEYDOWN } else { WM_KEYDOWN }, m as usize, key_lparam(m, false));
        }
        unsafe { SetKeyboardState(state.as_ptr()) };
        Some(Held { thread, before })
    }

    fn release(self, w: Hwnd, mods: &[u8]) {
        // Brief yield so the app reads the modifier state before restoring it.
        std::thread::sleep(Duration::from_millis(15));
        for &m in mods.iter().rev() {
            post(w, if m == VK_MENU { WM_SYSKEYUP } else { WM_KEYUP }, m as usize, key_lparam(m, true));
        }
        unsafe {
            SetKeyboardState(self.before.as_ptr());
            AttachThreadInput(GetCurrentThreadId(), self.thread, 0);
        }
    }
}

/// Whether `w` is a child control (a classic app's: its message loop
/// translates key-downs into characters itself, so a character posted too
/// would come twice).
fn is_child(w: Hwnd) -> bool {
    unsafe { GetAncestor(w, 2) != w } // GA_ROOT
}

/// Whether `w` is a winit window (Oak itself, and most Rust GUIs), by
/// winit's default class.
fn is_winit(w: Hwnd) -> bool {
    let mut buf = [0u16; 32];
    let n = unsafe { GetClassNameW(w, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize]) == "Window Class"
}

/// Types `c` in a winit window. winit takes a character only from right
/// behind its key-down, but the one Windows makes of a posted key-down comes
/// after everything posted by then (the key-up, the next keys), so most
/// were lost. So the character is posted here, behind a key that Windows
/// makes none of (an unassigned one) with the real key's scan code,
/// which is what winit tells the key by.
fn type_winit(w: Hwnd, c: char) {
    const NO_KEY: usize = 0xE8;
    let mut units = [0u16; 2];
    let units = c.encode_utf16(&mut units);
    let vk = unsafe { VkKeyScanW(units[0]) };
    let scan = if vk == -1 { 1 } else { key_lparam((vk & 0xFF) as u8, false) };
    // An idle app wakes at the first message: not at the key-down, whose
    // character it would look for before it is there.
    post(w, 0, 0, 0); // WM_NULL
    post(w, WM_KEYDOWN, NO_KEY, scan);
    for unit in units {
        post(w, WM_CHAR, *unit as usize, scan);
    }
    post(w, WM_KEYUP, NO_KEY, scan | 0xC000_0000u32 as isize);
}

/// A key's down and up. No character with them: the app's message loop
/// translates the key-down into it (TranslateMessage, top-level windows
/// like a browser's included), so a character posted too would come twice.
fn press(w: Hwnd, vk: u8, alt: bool) {
    let (down, up) = if alt { (WM_SYSKEYDOWN, WM_SYSKEYUP) } else { (WM_KEYDOWN, WM_KEYUP) };
    post(w, down, vk as usize, key_lparam(vk, false));
    post(w, up, vk as usize, key_lparam(vk, true));
}

/// Types one UTF-16 unit: as its key when the keyboard layout has one,
/// else as a bare character.
fn type_unit(w: Hwnd, unit: u16) {
    let w = key_target(w);
    let scan = if unit == '\n' as u16 { 0x0D } else { unsafe { VkKeyScanW(unit) } };
    let unit = if unit == '\n' as u16 { '\r' as u16 } else { unit };
    // A control gets the character alone: a key-down would be translated
    // into it again (and with the keyboard state of the app's thread).
    if scan == -1 || is_child(w) {
        post(w, WM_CHAR, unit as usize, 1);
    } else {
        let vk = (scan & 0xFF) as u8;
        let shift = scan & 0x100 != 0;
        let held = Held::press(w, if shift { &[VK_SHIFT] } else { &[] });
        press(w, vk, false);
        if let Some(h) = held {
            h.release(w, &[VK_SHIFT]);
        }
    }
}

fn key(w: Hwnd, spec: &str) -> Result<(), String> {
    let w = key_target(w);
    let lower = spec.to_lowercase();
    let mut parts: Vec<&str> = lower.split('+').collect();
    let name = parts.pop().unwrap_or("");
    let mut mods = vec![];
    for m in parts {
        mods.push(match m {
            "ctrl" | "control" => VK_CONTROL,
            "shift" => VK_SHIFT,
            "alt" => VK_MENU,
            _ => return Err(format!("Unknown modifier {m}")),
        });
    }
    let (vk, _) = named_key(name)?;
    let held = Held::press(w, &mods);
    press(w, vk, mods.contains(&VK_MENU));
    if let Some(h) = held {
        h.release(w, &mods);
    }
    Ok(())
}

/// A key's virtual key and the character it types (None when it types
/// none), from its name: one of the named keys, or a single character.
fn named_key(name: &str) -> Result<(u8, Option<u16>), String> {
    let named = match name {
        "enter" | "return" => Some((0x0D, Some(13))),
        "tab" => Some((0x09, Some(9))),
        "escape" | "esc" => Some((0x1B, Some(27))),
        "backspace" => Some((0x08, Some(8))),
        "space" => Some((0x20, Some(32))),
        "delete" | "del" => Some((0x2E, None)),
        "insert" => Some((0x2D, None)),
        "home" => Some((0x24, None)),
        "end" => Some((0x23, None)),
        "pageup" => Some((0x21, None)),
        "pagedown" => Some((0x22, None)),
        "left" => Some((0x25, None)),
        "up" => Some((0x26, None)),
        "right" => Some((0x27, None)),
        "down" => Some((0x28, None)),
        "win" | "lwin" | "super" | "meta" | "cmd" | "command" => Some((0x5B, None)),
        _ => None,
    };
    if let Some(k) = named {
        return Ok(k);
    }
    if let Some(n @ 1..=12) = name.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
        return Ok((0x6F + n, None));
    }
    let mut chars = name.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return Err(format!("Unknown key {name}")) };
    let scan = unsafe { VkKeyScanW(c as u16) };
    if scan == -1 {
        return Err(format!("No key for {c} on this keyboard layout; use `type`."));
    }
    Ok((scan as u8, Some(c as u16)))
}

/// Captures the window's client area (as composed, so GPU-drawn content is
/// included) to a PNG. Returns its size.
fn shot(w: Hwnd, path: &std::path::Path) -> Result<(u32, u32), String> {
    let (cw, ch, mut px) = capture(w)?;
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2); // BGRA -> RGBA
        p[3] = 255;
    }
    let img = image::RgbaImage::from_raw(cw, ch, px).ok_or("bad image size")?;
    img.save_with_format(path, image::ImageFormat::Png).map_err(|e| format!("Couldn't save {}: {e}", path.display()))?;
    Ok((cw, ch))
}

/// A 32-bit top-down BMP of `px` (BGRA rows): quick to write, for `record`.
fn write_bmp(path: &std::path::Path, w: u32, h: u32, px: &[u8]) -> Result<(), String> {
    let mut out = Vec::with_capacity(54 + px.len());
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(54 + px.len() as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(-(h as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    out.extend_from_slice(px);
    std::fs::write(path, out).map_err(|e| format!("Couldn't save {}: {e}", path.display()))
}

/// The window's client area: its size and its pixels (BGRA rows, top down).
fn capture(w: Hwnd) -> Result<(u32, u32, Vec<u8>), String> {
    let (cw, ch) = client_size(w);
    if cw <= 0 || ch <= 0 {
        return Err("The window has no client area (minimized?).".into());
    }
    let mut px = vec![0u8; cw as usize * ch as usize * 4];
    unsafe {
        let dc = GetDC(w);
        let mem = CreateCompatibleDC(dc);
        let bmp = CreateCompatibleBitmap(dc, cw, ch);
        let old = SelectObject(mem, bmp);
        let ok = PrintWindow(w, mem, 1 | 2); // PW_CLIENTONLY | PW_RENDERFULLCONTENT
        let info = BitmapInfoHeader {
            size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            width: cw,
            height: -ch, // top-down
            planes: 1,
            bit_count: 32,
            compression: 0,
            size_image: 0,
            x_ppm: 0,
            y_ppm: 0,
            clr_used: 0,
            clr_important: 0,
        };
        // BITMAPINFO is the header followed by an (unused) color table.
        let mut buf = [0u8; 64];
        std::ptr::copy_nonoverlapping(&info as *const _ as *const u8, buf.as_mut_ptr(), std::mem::size_of::<BitmapInfoHeader>());
        let lines = GetDIBits(mem, bmp, 0, ch as u32, px.as_mut_ptr() as *mut c_void, buf.as_mut_ptr() as *mut BitmapInfoHeader, 0);
        SelectObject(mem, old);
        DeleteObject(bmp);
        DeleteDC(mem);
        ReleaseDC(w, dc);
        if ok == 0 || lines == 0 {
            return Err(format!("Couldn't capture the window: {}", std::io::Error::last_os_error()));
        }
    }
    Ok((cw as u32, ch as u32, px))
}

/// Git Bash turns arguments that look like Unix paths into Windows ones
/// ("/goal x" arrives as "C:/Program Files/Git/goal x"). Text to type is
/// meant literally, so undo that.
fn unmangle(arg: &str) -> String {
    static ROOT: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let looks_converted = arg.len() > 3 && arg.as_bytes()[1] == b':' && arg.as_bytes()[2] == b'/';
    if !looks_converted || std::env::var_os("MSYSTEM").is_none() {
        return arg.to_string();
    }
    let root = ROOT.get_or_init(|| {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("cygpath").args(["-m", "/"]).creation_flags(0x0800_0000).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().trim_end_matches('/').to_string()).filter(|r| !r.is_empty())
    });
    match root.as_deref().and_then(|r| arg.strip_prefix(r)) {
        Some(rest) if rest.starts_with('/') => rest.to_string(),
        _ => arg.to_string(),
    }
}

/// Quotes one argument for a Windows command line.
fn quote(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
                continue;
            }
            _ => {}
        }
        if c != '\\' {
            out.push_str(&"\\".repeat(slashes));
            slashes = 0;
            out.push(c);
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

/// Encodes ordinary executables with C-runtime argument quoting. cmd.exe
/// instead parses everything after /c or /k as shell syntax: preserve that
/// text verbatim, with /s and one outer quote pair that cmd strips. In the
/// tool's args array, pass the whole shell command as one string.
fn command_line(program: &[&String]) -> String {
    let cmd = program.first().is_some_and(|p| {
        p.rsplit(['/', '\\']).next().is_some_and(|n| n.eq_ignore_ascii_case("cmd.exe") || n.eq_ignore_ascii_case("cmd"))
    });
    if cmd
        && let Some(i) = program.iter().skip(1).position(|a| a.eq_ignore_ascii_case("/c") || a.eq_ignore_ascii_case("/k")).map(|i| i + 1)
    {
        let mut parts: Vec<String> = program[..i].iter().map(|a| quote(a)).collect();
        if !program[1..i].iter().any(|a| a.eq_ignore_ascii_case("/s")) {
            parts.push("/s".into());
        }
        parts.push(program[i].to_string());
        let command = program[i + 1..].iter().map(|a| a.as_str()).collect::<Vec<_>>().join(" ");
        parts.push(format!("\"{command}\""));
        return parts.join(" ");
    }
    program.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
}

/// `--size`'s "WxH", as a window's outer size.
fn size_of(s: &str) -> (i32, i32) {
    let (w, h) = s.split_once(['x', 'X']).unwrap_or((s, s));
    (w.parse().unwrap_or(1200), h.parse().unwrap_or(800))
}

fn launch(o: &Opts) -> Result<i32, String> {
    // Wait for job assignment before creating any descendant processes.
    if o.flags.iter().any(|f| f == "--job-wait") {
        std::io::Read::read_exact(&mut std::io::stdin(), &mut [0u8; 1]).map_err(|e| format!("App launcher lost its owning Oak: {e}"))?;
    }
    let program: Vec<&String> = match o.rest.iter().position(|a| a == "--") {
        Some(i) => o.rest[i + 1..].iter().collect(),
        None => o.rest.iter().collect(),
    };
    let Some(&exe) = program.first() else { return Err("launch: which program? e.g. launch -- target/debug/app.exe".into()) };
    let size = o.flags.iter().position(|f| f == "--size").and_then(|i| o.flags.get(i + 1)).map(|s| size_of(s));
    let desk = Desktop::create(&o.desktop)?;
    let before = desk.windows();
    let line = command_line(&program);
    let mut cmdline = wide(&line);
    let desk_name = wide(&o.desktop);
    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    si.lpDesktop = desk_name.as_ptr() as *mut u16;
    // The app writes to our output, which is the task's.
    use std::os::windows::io::AsRawHandle;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = std::ptr::null_mut();
    si.hStdOutput = std::io::stdout().as_raw_handle() as HANDLE;
    si.hStdError = std::io::stderr().as_raw_handle() as HANDLE;
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // The app inherits our environment: this tells it where it runs (see
    // HELP). SAFETY: no other thread of ours reads the environment.
    unsafe { std::env::set_var("OAK_HIDDEN_DESKTOP", &o.desktop) };
    let ok = unsafe {
        CreateProcessW(
            std::ptr::null(),
            cmdline.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            // A console program (cmd, Python) otherwise allocates a new
            // console. Windows Terminal can host that on the user's real
            // desktop, ignoring lpDesktop. GUI windows still use lpDesktop;
            // stdout/stderr remain the inherited log pipes.
            CREATE_NO_WINDOW,
            std::ptr::null(),
            std::ptr::null(),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(format!("Couldn't start {exe}: {}", std::io::Error::last_os_error()));
    }
    println!("Started {exe} (pid {}) on hidden desktop {}.", pi.dwProcessId, o.desktop);
    // Wait for its first window.
    let t = Instant::now();
    let mut shown = false;
    while t.elapsed() < Duration::from_secs(60) {
        if unsafe { WaitForSingleObject(pi.hProcess, 0) } == 0 {
            break;
        }
        // Only a window of the app or of a program it started: an app that
        // hands off to one already running (Windows 11's Notepad) would
        // otherwise pass off that program's window, the user's, as its own.
        let family = descendants(pi.dwProcessId);
        if let Some(&w) = desk.windows().iter().find(|w| !before.contains(w) && family.contains(&pid_of(**w))) {
            // Let it settle at its first size before resizing or reporting.
            std::thread::sleep(Duration::from_millis(300));
            if let Some((width, height)) = size {
                unsafe { SetWindowPos(w as Hwnd, std::ptr::null_mut(), 0, 0, width, height, SWP_MOVE_ONLY) };
                std::thread::sleep(Duration::from_millis(200));
            }
            println!("{}", describe(w));
            println!("Drive it with `oak --window shot|click|type|key|...` (see `oak --window help`).");
            shown = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if !shown && desk.windows().iter().any(|w| !before.contains(w)) {
        println!("A window of another program appeared instead (the app handed off to a program already running?); it isn't the app's, so it is left alone.");
    }
    if !shown && unsafe { WaitForSingleObject(pi.hProcess, 0) } != 0 {
        println!("No window after 60s; still waiting for the app to exit.");
    }
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let mut code = 0u32;
    unsafe {
        WaitForSingleObject(pi.hProcess, INFINITE);
        GetExitCodeProcess(pi.hProcess, &mut code);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
    println!("The app exited with code {}.", code as i32);
    drop(desk);
    Ok(code as i32)
}

// ------------------------------------------------------------ in Oak

/// The hidden desktop Oak's apps run on.
pub const DESKTOP: &str = "oak-apps";

type Job = Box<dyn FnOnce(Option<&Desktop>) + Send>;

/// Hands `job` to Oak's thread attached to the hidden desktop (made once),
/// to run after the jobs before it. The real cursor is read first, on the
/// calling thread (see `under_cursor`).
fn submit(job: Job) -> Result<(), String> {
    use std::sync::mpsc::{Sender, channel};
    static JOBS: std::sync::Mutex<Option<Sender<Job>>> = std::sync::Mutex::new(None);
    read_cursor();
    let mut jobs = JOBS.lock().unwrap();
    let sender = jobs.get_or_insert_with(|| {
        unsafe { SetProcessDpiAwarenessContext(-4) };
        let (tx, rx) = channel::<Job>();
        let _ = std::thread::Builder::new().name("hidden-desktop".into()).spawn(move || {
            let mut desk: Option<Desktop> = None;
            for job in rx {
                if desk.is_none() {
                    desk = Desktop::open(DESKTOP).ok();
                    ATTACHED.store(desk.is_some(), std::sync::atomic::Ordering::SeqCst);
                }
                job(desk.as_ref());
            }
        });
        tx
    });
    sender.send(job).map_err(|_| "The hidden desktop's thread stopped.".to_string())
}

/// Runs `f` on the hidden desktop's thread and returns what it returns.
/// `f` gets the desktop, None while it doesn't exist (nothing launched
/// yet).
pub fn on_desktop<R: Send + 'static>(f: impl FnOnce(Option<&Desktop>) -> R + Send + 'static) -> Result<R, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    submit(Box::new(move |d| {
        let _ = tx.send(f(d));
    }))?;
    rx.recv().map_err(|_| "The hidden desktop's thread stopped.".to_string())
}

/// Runs `f` on the hidden desktop's thread, without waiting for it (the
/// live view's input, from the UI thread).
pub fn post_to_desktop(f: impl FnOnce(Option<&Desktop>) + Send + 'static) {
    let _ = submit(Box::new(f));
}

impl Desktop {
    /// Its windows, largest first.
    pub fn list(&self) -> Vec<usize> {
        self.windows()
    }
}

/// Whether `w` is still a window.
pub fn alive(w: usize) -> bool {
    if unsafe { IsWindow(w as Hwnd) } != 0 {
        return true;
    }
    // A window another process (the `--window launch` launcher) made on the
    // hidden desktop reads as gone here until a thread of Oak's is attached
    // to that desktop (an open handle isn't enough): attach the hidden
    // desktop's thread once, then look again. Without this a private
    // Blender seemed dead on every call unless WINDOW had been used.
    if !ATTACHED.load(std::sync::atomic::Ordering::SeqCst) && on_desktop(|d| d.is_some()).unwrap_or(false) {
        return unsafe { IsWindow(w as Hwnd) } != 0;
    }
    false
}

/// Whether the hidden desktop's thread is attached to it (see `alive`).
static ATTACHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A window's line as `list` prints it: id, process, size, title.
pub fn line(w: usize) -> String {
    describe(w)
}

pub fn window_title(w: usize) -> String {
    title(w as Hwnd)
}

pub fn process_of(w: usize) -> u32 {
    pid_of(w)
}

/// The window's client area, as a picture.
pub fn picture(w: usize) -> Result<image::RgbaImage, String> {
    let (cw, ch, mut px) = capture(w as Hwnd)?;
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2); // BGRA -> RGBA
        p[3] = 255;
    }
    image::RgbaImage::from_raw(cw, ch, px).ok_or("bad image size".into())
}

/// The window's client size.
pub fn size(w: usize) -> (i32, i32) {
    client_size(w as Hwnd)
}

/// The user's own windows that could be offered to the model: visible,
/// titled, unowned, not tool windows or cloaked ones (suspended apps),
/// not Oak's; on the calling thread's desktop, front first.
pub fn user_windows() -> Vec<usize> {
    unsafe extern "system" fn each(h: Hwnd, l: isize) -> i32 {
        let out = unsafe { &mut *(l as *mut Vec<usize>) };
        const GW_OWNER: u32 = 4;
        const GWL_EXSTYLE: i32 = -20;
        const WS_EX_TOOLWINDOW: isize = 0x80;
        const DWMWA_CLOAKED: u32 = 14;
        let ok = unsafe { IsWindowVisible(h) != 0 && GetWindowTextLengthW(h) > 0 && GetWindow(h, GW_OWNER).is_null() && GetWindowLongPtrW(h, GWL_EXSTYLE) & WS_EX_TOOLWINDOW == 0 };
        let mut cloaked = 0u32;
        let cloaked = unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4) } == 0 && cloaked != 0;
        if ok && !cloaked && pid_of(h as usize) != std::process::id() {
            out.push(h as usize);
        }
        1
    }
    let mut out: Vec<usize> = vec![];
    unsafe { EnumWindows(each, &mut out as *mut _ as isize) };
    out.retain(|&w| title(w as Hwnd) != "Program Manager");
    out
}

/// The name of window `w`'s program (its file name, as `notepad.exe`).
pub fn program_of(w: usize) -> String {
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    let pid = pid_of(w);
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) != 0;
        CloseHandle(h);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        path.rsplit(['\\', '/']).next().unwrap_or("").to_string()
    }
}

/// `input` to a window of the user's own desktop, on the calling thread:
/// posted as to a hidden one, but the window is never moved.
pub fn input_gently(w: usize, i: Input) -> Result<(), String> {
    GENTLE.with(|g| g.set(true));
    let r = input(w, i);
    GENTLE.with(|g| g.set(false));
    r
}

/// `live` to a window of the user's own desktop (see `input_gently`).
pub fn live_gently(w: usize, l: Live) {
    GENTLE.with(|g| g.set(true));
    live(w, l);
    GENTLE.with(|g| g.set(false));
}

/// Input as the WINDOW tool gives it (on the desktop's thread).
pub enum Input {
    Click { x: i32, y: i32, right: bool, double: bool },
    Move { x: i32, y: i32 },
    Drag { from: (i32, i32), to: (i32, i32), right: bool, throw: bool },
    Scroll { x: i32, y: i32, lines: i32 },
    Type(String),
    Key(String),
    Resize { width: i32, height: i32 },
    Close,
}

pub fn input(w: usize, i: Input) -> Result<(), String> {
    let w = w as Hwnd;
    match i {
        Input::Click { x, y, right, double } => click(w, x, y, right, double),
        Input::Move { x, y } => point_at(w, x, y, 0),
        Input::Drag { from, to, right, throw } => drag(w, from, to, right, throw),
        Input::Scroll { x, y, lines } => scroll(w, x, y, lines * 120),
        Input::Type(text) => type_text(w, &text),
        Input::Key(spec) => key(w, &spec)?,
        Input::Resize { width, height } => resize(w, width, height),
        Input::Close => post(w, WM_CLOSE, 0, 0),
    }
    Ok(())
}

/// The user's pointer and keys, passed on from the live view as they come
/// (on the desktop's thread): no pauses, buttons held across moves.
pub enum Live {
    Move { x: i32, y: i32, buttons: usize },
    Button { x: i32, y: i32, button: u8, down: bool, buttons: usize },
    Wheel { x: i32, y: i32, delta: i32 },
    Char(u16),
    Key(String),
}

/// `buttons` in `Live`: which are held (MK_ flags).
pub const HELD_LEFT: usize = MK_LBUTTON;
pub const HELD_RIGHT: usize = MK_RBUTTON;
pub const HELD_MIDDLE: usize = 0x10;

pub fn live(w: usize, l: Live) {
    let w = w as Hwnd;
    match l {
        Live::Move { x, y, buttons } => {
            under_cursor(w, x, y);
            mouse(w, WM_MOUSEMOVE, buttons, x, y);
        }
        Live::Button { x, y, button, down, buttons } => {
            const WM_MBUTTONDOWN: u32 = 0x0207;
            let msg = match button {
                1 => WM_RBUTTONDOWN,
                2 => WM_MBUTTONDOWN,
                _ => WM_LBUTTONDOWN,
            } + if down { 0 } else { 1 };
            if down {
                point_at(w, x, y, buttons);
            } else {
                under_cursor(w, x, y);
            }
            mouse(w, msg, buttons, x, y);
        }
        Live::Wheel { x, y, delta } => scroll(w, x, y, delta),
        Live::Char(unit) => match char::from_u32(unit as u32).filter(|c| *c >= ' ' && is_winit(key_target(w))) {
            Some(c) => type_winit(key_target(w), c),
            None => type_unit(w, unit),
        },
        Live::Key(spec) => {
            let _ = key(w, &spec);
        }
    }
}

// ------------------------------------------------ desktop monitors & SendInput

/// One physical display monitor (0 is always the primary monitor).
#[derive(Clone, Debug)]
pub struct MonitorInfo {
    pub index: usize,
    pub name: String,
    pub primary: bool,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Enumerates attached monitors, primary first (index 0), then left-to-right.
pub fn monitors() -> Vec<MonitorInfo> {
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};
    use windows_sys::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

    unsafe extern "system" fn cb(hm: HMONITOR, _dc: HDC, _r: *mut RECT, data: LPARAM) -> i32 {
        let out = unsafe { &mut *(data as *mut Vec<MonitorInfo>) };
        let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hm, &mut info.monitorInfo as *mut _) } != 0 {
            let rc = info.monitorInfo.rcMonitor;
            let primary = info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0;
            let end = info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len());
            let name = String::from_utf16_lossy(&info.szDevice[..end]);
            out.push(MonitorInfo {
                index: 0,
                name,
                primary,
                x: rc.left,
                y: rc.top,
                width: rc.right - rc.left,
                height: rc.bottom - rc.top,
            });
        }
        1
    }

    let mut out: Vec<MonitorInfo> = Vec::new();
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(cb), &mut out as *mut _ as LPARAM) };
    out.sort_by_key(|m| (!m.primary, m.x, m.y));
    for (i, m) in out.iter_mut().enumerate() {
        m.index = i;
    }
    out
}

pub fn monitor(index: usize) -> Option<MonitorInfo> {
    monitors().into_iter().nth(index)
}

/// Captures monitor `index` (full screen, including layered/overlay windows)
/// via BitBlt from the screen DC.
pub fn desktop_picture(index: usize) -> Result<image::RgbaImage, String> {
    use windows_sys::Win32::Graphics::Gdi::{BitBlt, CAPTUREBLT, SRCCOPY};
    let m = monitor(index).ok_or_else(|| format!("No monitor desktop:{index} found."))?;
    if m.width <= 0 || m.height <= 0 {
        return Err(format!("Monitor desktop:{index} has empty dimensions."));
    }
    let (w, h) = (m.width, m.height);
    let mut px = vec![0u8; w as usize * h as usize * 4];
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        if screen.is_null() {
            return Err("Couldn't get screen DC.".into());
        }
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp);
        let ok = BitBlt(mem, 0, 0, w, h, screen, m.x, m.y, SRCCOPY | CAPTUREBLT);
        let info = BitmapInfoHeader {
            size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            width: w,
            height: -h,
            planes: 1,
            bit_count: 32,
            compression: 0,
            size_image: 0,
            x_ppm: 0,
            y_ppm: 0,
            clr_used: 0,
            clr_important: 0,
        };
        if ok != 0 {
            GetDIBits(mem, bmp, 0, h as u32, px.as_mut_ptr() as *mut c_void, &info as *const _ as *mut _, 0);
        }
        SelectObject(mem, old);
        DeleteObject(bmp);
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
        if ok == 0 {
            return Err(format!("Screen capture of desktop:{index} failed."));
        }
    }
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2); // BGRA -> RGBA
        p[3] = 255;
    }
    image::RgbaImage::from_raw(w as u32, h as u32, px).ok_or_else(|| "bad monitor image size".into())
}

/// Converts absolute virtual-desktop screen coordinates `(sx, sy)` into
/// SendInput's `0..=65535` `MOUSEEVENTF_VIRTUALDESK` range.
fn virtual_mouse_pos(sx: i32, sy: i32) -> (i32, i32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN};
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        let nx = (((sx - vx) as i64 * 65535 + (vw as i64 / 2)) / (vw - 1).max(1) as i64).clamp(0, 65535) as i32;
        let ny = (((sy - vy) as i64 * 65535 + (vh as i64 / 2)) / (vh - 1).max(1) as i64).clamp(0, 65535) as i32;
        (nx, ny)
    }
}

fn send_inputs(inputs: &[windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT]) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{INPUT, SendInput};
    if inputs.is_empty() {
        return Ok(());
    }
    let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    if sent == 0 {
        return Err(format!("SendInput failed: {}", std::io::Error::last_os_error()));
    }
    Ok(())
}

fn mouse_input(dx: i32, dy: i32, data: u32, flags: u32) -> windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT};
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx, dy, mouseData: data, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

fn key_input(vk: u16, scan: u16, flags: u32) -> windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT};
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

fn vk_input(vk: u8, up: bool) -> windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP};
    let scan = unsafe { MapVirtualKeyW(vk as u32, 0) } as u16;
    let ext = if matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C) { KEYEVENTF_EXTENDEDKEY } else { 0 };
    key_input(vk as u16, scan, ext | if up { KEYEVENTF_KEYUP } else { 0 })
}

/// Real OS input via `SendInput` in monitor `monitor_index`'s pixel coordinates.
pub fn desktop_input(monitor_index: usize, i: Input) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
        MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    };
    let m = monitor(monitor_index).ok_or_else(|| format!("No monitor desktop:{monitor_index} found."))?;
    let abs = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    match i {
        Input::Click { x, y, right, double } => {
            let (nx, ny) = virtual_mouse_pos(m.x + x, m.y + y);
            let (dn, up) = if right { (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP) } else { (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) };
            let mut batch = vec![mouse_input(nx, ny, 0, abs), mouse_input(nx, ny, 0, abs | dn), mouse_input(nx, ny, 0, abs | up)];
            if double {
                batch.push(mouse_input(nx, ny, 0, abs | dn));
                batch.push(mouse_input(nx, ny, 0, abs | up));
            }
            send_inputs(&batch)
        }
        Input::Move { x, y } => {
            let (nx, ny) = virtual_mouse_pos(m.x + x, m.y + y);
            send_inputs(&[mouse_input(nx, ny, 0, abs)])
        }
        Input::Drag { from: (x1, y1), to: (x2, y2), right, throw } => {
            let (dn, up) = if right { (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP) } else { (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) };
            let (nx1, ny1) = virtual_mouse_pos(m.x + x1, m.y + y1);
            send_inputs(&[mouse_input(nx1, ny1, 0, abs), mouse_input(nx1, ny1, 0, abs | dn)])?;
            let (steps, ms) = if throw { (6, 6) } else { (10, 10) };
            for step in 1..=steps {
                std::thread::sleep(Duration::from_millis(ms));
                let cx = x1 + (x2 - x1) * step / steps;
                let cy = y1 + (y2 - y1) * step / steps;
                let (nx, ny) = virtual_mouse_pos(m.x + cx, m.y + cy);
                send_inputs(&[mouse_input(nx, ny, 0, abs)])?;
            }
            let (nx2, ny2) = virtual_mouse_pos(m.x + x2, m.y + y2);
            send_inputs(&[mouse_input(nx2, ny2, 0, abs | up)])
        }
        Input::Scroll { x, y, lines } => {
            let (nx, ny) = virtual_mouse_pos(m.x + x, m.y + y);
            let delta = (lines * 120) as u32;
            send_inputs(&[mouse_input(nx, ny, 0, abs), mouse_input(nx, ny, delta, MOUSEEVENTF_WHEEL)])
        }
        Input::Type(text) => {
            let mut batch = Vec::with_capacity(text.len() * 4);
            for unit in text.encode_utf16() {
                match unit {
                    0x000A => {
                        batch.push(vk_input(0x0D, false));
                        batch.push(vk_input(0x0D, true));
                    }
                    0x0009 => {
                        batch.push(vk_input(0x09, false));
                        batch.push(vk_input(0x09, true));
                    }
                    u => {
                        // Prefer real virtual-key + hardware scan-code events for characters
                        // on the active keyboard layout (apps like Blender/SDL/GLFW ignore
                        // KEYEVENTF_UNICODE / VK_PACKET), falling back to KEYEVENTF_UNICODE
                        // only for symbols/non-ASCII not directly typable.
                        let scan = unsafe { VkKeyScanW(u) };
                        if scan != -1 && ((scan >> 8) & !1) == 0 {
                            let vk = (scan & 0xFF) as u8;
                            let shift = (scan & 0x100) != 0;
                            if shift {
                                batch.push(vk_input(0xA0, false)); // VK_LSHIFT
                            }
                            batch.push(vk_input(vk, false));
                            batch.push(vk_input(vk, true));
                            if shift {
                                batch.push(vk_input(0xA0, true));
                            }
                        } else {
                            batch.push(key_input(0, u, KEYEVENTF_UNICODE));
                            batch.push(key_input(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                        }
                    }
                }
            }
            send_inputs(&batch)
        }
        Input::Key(spec) => {
            let lower = spec.to_lowercase();
            let mut parts: Vec<&str> = lower.split('+').collect();
            let name = parts.pop().unwrap_or("");
            let mut mods: Vec<u8> = Vec::new();
            for part in parts {
                mods.push(match part {
                    "ctrl" | "control" => 0xA2, // VK_LCONTROL
                    "shift" => 0xA0,            // VK_LSHIFT
                    "alt" => 0xA4,              // VK_LMENU
                    "win" | "lwin" | "super" | "meta" | "cmd" | "command" => 0x5B,
                    _ => return Err(format!("Unknown modifier {part}")),
                });
            }
            let (vk, _) = named_key(name)?;
            if mods.is_empty() {
                return send_inputs(&[vk_input(vk, false), vk_input(vk, true)]);
            }
            // Send modifiers down, settle briefly so apps like Blender/DirectX
            // observe the modifier state before the key arrives, press key,
            // then release modifiers.
            let downs: Vec<_> = mods.iter().map(|&m| vk_input(m, false)).collect();
            send_inputs(&downs)?;
            std::thread::sleep(Duration::from_millis(12));
            send_inputs(&[vk_input(vk, false), vk_input(vk, true)])?;
            std::thread::sleep(Duration::from_millis(8));
            let ups: Vec<_> = mods.iter().rev().map(|&m| vk_input(m, true)).collect();
            send_inputs(&ups)
        }
        Input::Resize { .. } => Err("resize applies to a window, not a desktop monitor.".into()),
        Input::Close => Err("close applies to a window, not a desktop monitor (use key alt+f4 to close the foreground app, or action=detach to let go).".into()),
    }
}

/// The current foreground window on the user's desktop, if any.
pub fn foreground_window() -> Option<usize> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let h = unsafe { GetForegroundWindow() };
    (!h.is_null()).then_some(h as usize)
}

/// Checks whether the current foreground window's title or program name
/// contains `query` (case-insensitive). Returns a description on match or an
/// error naming what actually has focus.
pub fn foreground_matches(query: &str) -> Result<(usize, String), String> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Err("expect needs a window title or program name (e.g. expect \"Blender\")".into());
    }
    let Some(fg) = foreground_window() else {
        return Err(format!("Focus check failed: expected {query:?}, but no window is in the foreground."));
    };
    let t = window_title(fg);
    let p = program_of(fg);
    if t.to_ascii_lowercase().contains(&q) || p.to_ascii_lowercase().contains(&q) {
        Ok((fg, format!("{t:?} ({p})")))
    } else {
        Err(format!("Focus check failed: expected {query:?}, but foreground is {t:?} ({p}). Use `focus {query:?}` first."))
    }
}

/// Brings the first open user window matching `query` (by title or executable
/// name) to the foreground without moving the mouse cursor.
pub fn focus_window_matching(query: &str) -> Result<(usize, String), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow};
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Err("focus needs a window title or program name (e.g. focus \"Blender\")".into());
    }
    if let Ok(hit) = foreground_matches(query) {
        return Ok(hit);
    }
    let candidates = user_windows();
    let Some(w) = candidates.into_iter().find(|&w| {
        window_title(w).to_ascii_lowercase().contains(&q) || program_of(w).to_ascii_lowercase().contains(&q)
    }) else {
        return Err(format!("No open window matching {query:?}."));
    };
    unsafe {
        if IsIconic(w as _) != 0 {
            ShowWindow(w as _, SW_RESTORE);
        }
        let fg = foreground_window();
        let fg_tid = fg.map_or(0, |f| GetWindowThreadProcessId(f as Hwnd, std::ptr::null_mut()));
        let cur_tid = GetCurrentThreadId();
        let attached = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
        SetForegroundWindow(w as _);
        if attached {
            AttachThreadInput(cur_tid, fg_tid, 0);
        }
    }
    let t = window_title(w);
    let p = program_of(w);
    Ok((w, format!("{t:?} ({p})")))
}

/// Top-left corner of window `w`'s client area in screen coordinates.
pub fn client_origin(w: usize) -> (i32, i32) {
    let mut pt = [0i32; 2];
    unsafe { ClientToScreen(w as Hwnd, &mut pt) };
    (pt[0], pt[1])
}

/// Finds the top-level window at screen point `(sx, sy)` and returns
/// `(root_hwnd, client_x, client_y)`. Click-through layered overlays (such as
/// Skydive's own overlay) are automatically skipped by `WindowFromPoint`.
pub fn window_at(sx: i32, sy: i32) -> Option<(usize, i32, i32)> {
    let h = unsafe { WindowFromPoint(Pt { x: sx, y: sy }) };
    if h.is_null() {
        return None;
    }
    let root = unsafe {
        let r = GetAncestor(h, 2); // GA_ROOT
        if r.is_null() { h } else { r }
    };
    let mut pt = [sx, sy];
    unsafe { ScreenToClient(root, &mut pt) };
    Some((root as usize, pt[0], pt[1]))
}

fn is_global_key(spec: &str) -> bool {
    let lower = spec.trim().to_ascii_lowercase();
    lower.split('+').any(|p| matches!(p, "win" | "lwin" | "super" | "meta" | "cmd" | "command"))
        || matches!(lower.as_str(), "alt+tab" | "alt+shift+tab" | "alt+escape" | "alt+esc" | "ctrl+esc" | "ctrl+escape" | "alt+f4")
}

/// Cursor-free desktop input: interacts with monitor `monitor_index` without
/// moving the user's real mouse cursor.
///
/// - Left single-clicks try UI Automation (`Invoke` / `Toggle` / `Select`)
///   first, then fall back to focusing + posting gentle `WM_*` messages to the
///   window under `(sx, sy)`.
/// - Right/double clicks, moves, drags, and scrolls post gentle `WM_*`
///   messages directly to the window under `(sx, sy)`.
/// - Keyboard `Type` / `Key` never move the mouse: global shortcuts and input
///   for the active foreground window use keyboard-only `SendInput`; input for
///   a background window Skydive last clicked posts gently to `last_hwnd`.
///
/// Returns the target root HWND touched (so consecutive commands know where to
/// route background keyboard input).
pub fn desktop_input_gentle(monitor_index: usize, i: Input, last_hwnd: Option<usize>) -> Result<Option<usize>, String> {
    let m = monitor(monitor_index).ok_or_else(|| format!("No monitor desktop:{monitor_index} found."))?;
    match i {
        Input::Click { x, y, right, double } => {
            let (sx, sy) = (m.x + x, m.y + y);
            let win = window_at(sx, sy);
            if !right && !double && crate::uia::invoke_at(sx, sy).unwrap_or(false) {
                return Ok(win.map(|(w, _, _)| w).or(last_hwnd));
            }
            let _ = crate::uia::focus_at(sx, sy);
            let Some((root, cx, cy)) = win else {
                return Err("No window found at that screen position (use `realclick X,Y` if needed).".into());
            };
            input_gently(root, Input::Click { x: cx, y: cy, right, double })?;
            Ok(Some(root))
        }
        Input::Move { x, y } => {
            let (sx, sy) = (m.x + x, m.y + y);
            if let Some((root, cx, cy)) = window_at(sx, sy) {
                input_gently(root, Input::Move { x: cx, y: cy })?;
                return Ok(Some(root));
            }
            Ok(last_hwnd)
        }
        Input::Scroll { x, y, lines } => {
            let (sx, sy) = (m.x + x, m.y + y);
            if let Some((root, cx, cy)) = window_at(sx, sy) {
                input_gently(root, Input::Scroll { x: cx, y: cy, lines })?;
                return Ok(Some(root));
            }
            Ok(last_hwnd)
        }
        Input::Drag { from: (x1, y1), to: (x2, y2), right, throw } => {
            let (sx1, sy1) = (m.x + x1, m.y + y1);
            let (sx2, sy2) = (m.x + x2, m.y + y2);
            let Some((root, cx1, cy1)) = window_at(sx1, sy1) else {
                return Err("No window found at drag start position (use `realdrag` if needed).".into());
            };
            let mut end = [sx2, sy2];
            unsafe { ScreenToClient(root as Hwnd, &mut end) };
            input_gently(root, Input::Drag { from: (cx1, cy1), to: (end[0], end[1]), right, throw })?;
            Ok(Some(root))
        }
        Input::Type(text) => {
            let target = last_hwnd.filter(|&w| alive(w));
            if target.is_none() || foreground_window() == target {
                desktop_input(monitor_index, Input::Type(text))?;
            } else if let Some(w) = target {
                input_gently(w, Input::Type(text))?;
            }
            Ok(target)
        }
        Input::Key(spec) => {
            let target = last_hwnd.filter(|&w| alive(w));
            if is_global_key(&spec) || target.is_none() || foreground_window() == target {
                desktop_input(monitor_index, Input::Key(spec))?;
            } else if let Some(w) = target {
                input_gently(w, Input::Key(spec))?;
            }
            Ok(target)
        }
        other => {
            desktop_input(monitor_index, other)?;
            Ok(last_hwnd)
        }
    }
}

/// Real hardware `SendInput` fallback (for `realclick` / `realdrag` on apps
/// that ignore both UIA and posted messages): saves the user's cursor position
/// before sending input and immediately restores it afterwards.
pub fn desktop_input_real(monitor_index: usize, i: Input) -> Result<(), String> {
    let mut saved = [0i32; 2];
    let has_saved = unsafe { GetCursorPos(&mut saved) != 0 };
    let res = desktop_input(monitor_index, i);
    if has_saved {
        unsafe { SetCursorPos(saved[0], saved[1]) };
    }
    res
}

// ------------------------------------------------ Start Menu apps & launcher

/// One discoverable Start Menu application (`.lnk` shortcut or UWP/Store AppID).
#[derive(Clone, Debug)]
pub struct StartApp {
    pub name: String,
    pub target: String,
    pub uwp: bool,
}

fn collect_shortcuts(dir: &std::path::Path, out: &mut Vec<StartApp>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_shortcuts(&path, out);
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if ext != "lnk" && ext != "appref-ms" {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()).map(str::trim) else { continue };
        if stem.is_empty() {
            continue;
        }
        out.push(StartApp {
            name: stem.to_string(),
            target: path.to_string_lossy().into_owned(),
            uwp: false,
        });
    }
}

/// Queries Windows `Get-StartApps` once (cached) to pick up UWP/Microsoft Store
/// and inbox Windows 11 apps (Settings, Calculator, Paint, Photos, Terminal, …).
fn cached_uwp_apps() -> &'static [StartApp] {
    static UWP: std::sync::LazyLock<Vec<StartApp>> = std::sync::LazyLock::new(|| {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; Get-StartApps | ConvertTo-Json -Compress",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let Ok(out) = out else { return vec![] };
        if !out.status.success() {
            return vec![];
        }
        let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null);
        let items: Vec<&serde_json::Value> = match &parsed {
            serde_json::Value::Array(a) => a.iter().collect(),
            serde_json::Value::Object(_) => vec![&parsed],
            _ => vec![],
        };
        let mut apps = Vec::new();
        for item in items {
            let name = item["Name"].as_str().unwrap_or("").trim();
            let app_id = item["AppID"].as_str().unwrap_or("").trim();
            if name.is_empty() || app_id.is_empty() {
                continue;
            }
            apps.push(StartApp {
                name: name.to_string(),
                target: app_id.to_string(),
                uwp: true,
            });
        }
        apps
    });
    &UWP
}

fn all_start_menu_apps() -> Vec<StartApp> {
    let mut raw = Vec::new();
    for env_key in ["ProgramData", "APPDATA"] {
        if let Some(base) = std::env::var_os(env_key) {
            let dir = std::path::PathBuf::from(base)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs");
            collect_shortcuts(&dir, &mut raw);
        }
    }
    raw.extend_from_slice(cached_uwp_apps());

    // Deduplicate case-insensitively by name, preferring .lnk shortcuts over UWP entries
    // when both share the exact display name.
    let mut by_name: std::collections::BTreeMap<String, StartApp> = std::collections::BTreeMap::new();
    for app in raw {
        let key = app.name.to_ascii_lowercase();
        by_name.entry(key).or_insert(app);
    }
    by_name.into_values().collect()
}

/// Lists Start Menu apps (shortcuts + UWP/Store apps), optionally filtered by
/// case-insensitive whitespace-separated terms.
pub fn start_menu_apps(filter: &str) -> Vec<StartApp> {
    let q = filter.trim().to_ascii_lowercase();
    let terms: Vec<&str> = q.split_whitespace().collect();
    let include_uninstall = terms.iter().any(|t| t.contains("uninst"));
    all_start_menu_apps()
        .into_iter()
        .filter(|app| {
            let lower = app.name.to_ascii_lowercase();
            if !include_uninstall && lower.starts_with("uninstall") {
                return false;
            }
            terms.iter().all(|t| lower.contains(t))
        })
        .collect()
}

fn pick_best_start_app<'a>(apps: &'a [StartApp], query: &str) -> Option<&'a StartApp> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return None;
    }
    // 1. Exact case-insensitive match.
    if let Some(a) = apps.iter().find(|a| a.name.to_ascii_lowercase() == q) {
        return Some(a);
    }
    // 2. Prefix match (shortest display name wins, e.g. "Paint" over "Paint 3D").
    let prefix = apps
        .iter()
        .filter(|a| a.name.to_ascii_lowercase().starts_with(&q))
        .min_by_key(|a| a.name.len());
    if prefix.is_some() {
        return prefix;
    }
    // 3. Substring / multi-word match (shortest display name wins).
    let terms: Vec<&str> = q.split_whitespace().collect();
    apps.iter()
        .filter(|a| {
            let lower = a.name.to_ascii_lowercase();
            !lower.starts_with("uninstall") && terms.iter().all(|t| lower.contains(t))
        })
        .min_by_key(|a| a.name.len())
}

fn shell_open(target: &str) -> Result<(), String> {
    let verb = wide("open");
    let file = wide(target);
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1, // SW_SHOWNORMAL
        )
    };
    // ShellExecuteW returns > 32 on success.
    if rc > 32 {
        Ok(())
    } else {
        Err(format!("Windows ShellExecute failed for {target:?} (code {rc})"))
    }
}

/// Launches a Start Menu app (by fuzzy name), URI (`ms-settings:…`, URL), or
/// direct executable/file path on the user's desktop without touching the mouse.
pub fn start_menu_launch(query: &str) -> Result<String, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err("Specify an app name to launch (or call `apps` to list Start Menu apps).".into());
    }
    // Direct URI scheme (ms-settings:, https:, calculator:, etc.) or existing file path.
    if trimmed.contains("://") || trimmed.starts_with("ms-settings:") || std::path::Path::new(trimmed).exists() {
        shell_open(trimmed)?;
        return Ok(format!("Launched {trimmed}"));
    }
    let apps = all_start_menu_apps();
    if let Some(app) = pick_best_start_app(&apps, trimmed) {
        if app.uwp {
            shell_open(&format!("shell:AppsFolder\\{}", app.target))?;
            return Ok(format!("Launched Start Menu app {:?} ({})", app.name, app.target));
        }
        shell_open(&app.target)?;
        return Ok(format!("Launched Start Menu app {:?} ({})", app.name, app.target));
    }
    // Fallback: try launching directly by executable/command name on PATH (e.g. notepad, calc, mspaint, wt).
    if !trimmed.contains(' ') && shell_open(trimmed).is_ok() {
        return Ok(format!("Launched {trimmed}"));
    }
    // Suggest close partial matches if any token matched.
    let first_tok = trimmed.split_whitespace().next().unwrap_or(trimmed).to_ascii_lowercase();
    let hints: Vec<String> = apps
        .iter()
        .filter(|a| a.name.to_ascii_lowercase().contains(&first_tok))
        .take(8)
        .map(|a| format!("{:?}", a.name))
        .collect();
    if hints.is_empty() {
        Err(format!("No Start Menu app matching {trimmed:?}. Run `apps` (or WINDOW action=start) to see installed apps."))
    } else {
        Err(format!("No Start Menu app matching {trimmed:?}. Did you mean: {}?", hints.join(", ")))
    }
}

/// Whether the Escape key is currently physically pressed (zero-overhead abort check for desktop SendInput).
pub fn escape_pressed() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    unsafe { GetAsyncKeyState(0x1B) < 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_menu_matching_prefers_exact_then_prefix_then_substring() {
        let apps = vec![
            StartApp { name: "Paint 3D".into(), target: "p3d".into(), uwp: true },
            StartApp { name: "Paint".into(), target: "paint".into(), uwp: true },
            StartApp { name: "Visual Studio Code".into(), target: "code.lnk".into(), uwp: false },
            StartApp { name: "Uninstall Notepad++".into(), target: "uninst.lnk".into(), uwp: false },
            StartApp { name: "Notepad++".into(), target: "npp.lnk".into(), uwp: false },
        ];
        assert_eq!(pick_best_start_app(&apps, "paint").unwrap().name, "Paint");
        assert_eq!(pick_best_start_app(&apps, "Paint 3D").unwrap().name, "Paint 3D");
        assert_eq!(pick_best_start_app(&apps, "visual studio").unwrap().name, "Visual Studio Code");
        assert_eq!(pick_best_start_app(&apps, "studio code").unwrap().name, "Visual Studio Code");
        assert_eq!(pick_best_start_app(&apps, "notepad").unwrap().name, "Notepad++");
        assert!(pick_best_start_app(&apps, "nonexistent-xyz").is_none());
    }

    #[test]
    fn live_start_menu_and_window_at_work() {
        let mons = monitors();
        assert!(!mons.is_empty());
        let m = &mons[0];
        // Querying center of primary monitor should not crash and typically finds a window.
        let _ = window_at(m.x + m.width / 2, m.y + m.height / 2);
        let apps = start_menu_apps("");
        assert!(!apps.is_empty(), "expected at least one Start Menu app on Windows");
    }

    #[test]
    fn quotes_like_the_c_runtime() {
        assert_eq!(quote("plain"), "plain");
        assert_eq!(quote("two words"), "\"two words\"");
        assert_eq!(quote(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote(r"C:\dir with space\"), r#""C:\dir with space\\""#);
        assert_eq!(quote(""), "\"\"");
    }

    #[test]
    fn cmd_commands_keep_their_shell_quotes() {
        let line = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            command_line(&args.iter().collect::<Vec<_>>())
        };
        assert_eq!(line(&["cmd.exe", "/d", "/c", r#"set "NAME=two words" && "C:\Program Files\App\app.exe" "an argument""#]),
            r#"cmd.exe /d /s /c "set "NAME=two words" && "C:\Program Files\App\app.exe" "an argument"""#);
        assert_eq!(line(&[r"C:\Windows\System32\CMD.EXE", "/S", "/K", r#""C:\App Folder\app.exe""#]),
            r#"C:\Windows\System32\CMD.EXE /S /K ""C:\App Folder\app.exe"""#);
        // Only cmd is special: an ordinary program's /c argument is literal.
        let args = ["python.exe", "/c", r#"say "hi""#, r"C:\dir with space\", ""];
        assert_eq!(line(&args), args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "));
        assert_eq!(line(&["not-cmd.exe", "/c", "two words"]), "not-cmd.exe /c \"two words\"");
    }

    #[test]
    fn cmd_executes_quoted_assignments_and_a_quoted_program() {
        use std::os::windows::process::CommandExt;
        let exe = std::env::var("COMSPEC").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into());
        let command = format!(r#"set "OAK_WINDOW_CMD_QUOTE_PROBE=two words & parentheses (kept)" && "{exe}" /d /c set OAK_WINDOW_CMD_QUOTE_PROBE && exit /b 0"#);
        for flags in [vec!["/c"], vec!["/d", "/s", "/C"], vec!["/d", "/k"]] {
            let args: Vec<String> = std::iter::once(exe.clone()).chain(flags.iter().map(|s| s.to_string())).chain(std::iter::once(command.clone())).collect();
            let line = command_line(&args.iter().collect::<Vec<_>>());
            let raw = line.strip_prefix(&format!("{} ", quote(&exe))).unwrap();
            let out = std::process::Command::new(&exe)
                .raw_arg(raw)
                .env_remove("OAK_WINDOW_CMD_QUOTE_PROBE")
                .creation_flags(0x0800_0000)
                .output()
                .unwrap();
            assert!(out.status.success(), "{line}: {}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "OAK_WINDOW_CMD_QUOTE_PROBE=two words & parentheses (kept)", "{line}");
        }
    }

    /// Launches OAK's own debug build on the hidden desktop, types into it
    /// and screenshots it, and checks the user's foreground window and mouse
    /// never moved. Needs `cargo build` first; run with
    /// `cargo test live_hidden_desktop -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_hidden_desktop() {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetForegroundWindow() -> Hwnd;
            fn GetCursorPos(p: *mut [i32; 2]) -> i32;
        }
        let here = || unsafe {
            let mut p = [0; 2];
            GetCursorPos(&mut p);
            (GetForegroundWindow() as usize, p)
        };
        let before = here();
        let dir = crate::temp_dir().join("oak-winctl-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("conversations")).unwrap();
        std::fs::write(dir.join("auth.json"), r#"{"type":"api_key","key":"not-a-real-key"}"#).unwrap();
        // The app and the driver are copies, so the build stays unlocked.
        let built = std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().join("oak.exe");
        let (app, cli) = (dir.join("app.exe"), dir.join("cli.exe"));
        std::fs::copy(&built, &app).unwrap();
        std::fs::copy(&built, &cli).unwrap();
        let run = |args: &[&str]| {
            let out = std::process::Command::new(&cli).arg("--window").args(args).args(["--desktop", "oak-test"]).output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
            println!("{args:?}: {}", text.trim());
            assert!(out.status.success(), "{args:?} failed: {text}");
            text
        };
        let mut launch = std::process::Command::new(&cli)
            .args(["--window", "launch", "--desktop", "oak-test", "--size", "1300x800", "--"])
            .arg(&app)
            .env("OAK_DIR", &dir)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let t = Instant::now();
        while !run(&["list"]).contains("\"Oak\"") {
            assert!(t.elapsed() < Duration::from_secs(30), "no window");
            std::thread::sleep(Duration::from_millis(500));
        }
        std::thread::sleep(Duration::from_secs(2));
        let blank = dir.join("blank.png");
        run(&["shot", blank.to_str().unwrap()]);
        run(&["click", "700", "740"]);
        run(&["type", "Typed on a desktop nobody can see"]);
        let typed = dir.join("typed.png");
        run(&["shot", typed.to_str().unwrap()]);
        let (a, b) = (image::open(&blank).unwrap().to_rgb8(), image::open(&typed).unwrap().to_rgb8());
        assert_eq!(a.dimensions(), b.dimensions());
        // It painted (mostly the page color, not black) and the typing changed it.
        let page = a.pixels().filter(|p| p.0 == [0x14, 0x14, 0x13] || p.0 == [0, 0, 0]).count();
        assert!(page > a.pixels().len() / 2, "the window didn't paint");
        assert!(a.pixels().any(|p| p.0 != [0, 0, 0]), "the capture is black");
        let changed = a.pixels().zip(b.pixels()).filter(|(x, y)| x != y).count();
        assert!(changed > 200, "typing changed only {changed} pixels");
        run(&["close"]);
        let status = launch.wait().unwrap();
        assert!(status.success());
        let mut log = String::new();
        std::io::Read::read_to_string(launch.stdout.as_mut().unwrap(), &mut log).unwrap();
        assert!(log.contains("The app exited with code 0"), "{log}");
        assert_eq!(here(), before, "the user's foreground window or mouse moved");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
