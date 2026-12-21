//! Native Windows per-pixel alpha transparent overlay for Skydive mode.
//!
//! Uses a Win32 layered popup window (`WS_EX_LAYERED | WS_EX_TRANSPARENT |
//! WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`) updated via
//! `UpdateLayeredWindow` with premultiplied BGRA pixels. Because DWM composites
//! `AC_SRC_ALPHA` natively, empty pixels are 100% invisible (never blacking out
//! the screen like an opaque wgpu swapchain), clicks pass straight through, and
//! focus is never stolen.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use std::ffi::c_void;
use std::sync::{LazyLock, Mutex, OnceLock};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OverlayReply {
    pub(crate) text: String,
    pub(crate) enter: f32,
    pub(crate) alpha: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OverlayCallout {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) text: String,
    pub(crate) alpha: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OverlayHighlight {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) note: String,
    pub(crate) alpha: f32,
    pub(crate) pulse: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OverlayRipple {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) frac: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct OverlayFrame {
    pub(crate) mx: i32,
    pub(crate) my: i32,
    pub(crate) mw: i32,
    pub(crate) mh: i32,
    pub(crate) scale: f32,
    pub(crate) accent: [u8; 3],
    pub(crate) reply: Option<OverlayReply>,
    pub(crate) callouts: Vec<OverlayCallout>,
    pub(crate) highlights: Vec<OverlayHighlight>,
    pub(crate) ripples: Vec<OverlayRipple>,
}

impl OverlayFrame {
    pub(crate) fn is_empty(&self) -> bool {
        self.reply.is_none() && self.callouts.is_empty() && self.highlights.is_empty() && self.ripples.is_empty()
    }
}

// ------------------------------------------------ Win32 FFI

type Hwnd = *mut c_void;
type Hdc = *mut c_void;
type Hbitmap = *mut c_void;
type Hinstance = *mut c_void;
type Hrgn = *mut c_void;

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Size {
    cx: i32,
    cy: i32,
}

#[repr(C)]
struct BlendFunction {
    blend_op: u8,
    blend_flags: u8,
    source_constant_alpha: u8,
    alpha_format: u8,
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

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: Hinstance,
    h_icon: *mut c_void,
    h_cursor: *mut c_void,
    hbr_background: *mut c_void,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: *mut c_void,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: Point,
}

const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const SW_HIDE: i32 = 0;
const SW_SHOWNOACTIVATE: i32 = 4;
const ULW_ALPHA: u32 = 0x0000_0002;
const AC_SRC_OVER: u8 = 0x00;
const AC_SRC_ALPHA: u8 = 0x01;
const PM_REMOVE: u32 = 0x0001;
const GWL_EXSTYLE: i32 = -20;
const WM_NCHITTEST: u32 = 0x0084;
const HTTRANSPARENT: isize = -1;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Hinstance;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(wc: *const WndClassExW) -> u16;
    fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, new_long: isize) -> isize;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Hwnd,
        menu: *mut c_void,
        instance: Hinstance,
        param: *mut c_void,
    ) -> Hwnd;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize;
    fn PeekMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    fn UpdateLayeredWindow(
        hwnd: Hwnd,
        hdc_dst: Hdc,
        ppt_dst: *const Point,
        psize: *const Size,
        hdc_src: Hdc,
        ppt_src: *const Point,
        cr_key: u32,
        pblend: *const BlendFunction,
        flags: u32,
    ) -> i32;
    fn GetDC(hwnd: Hwnd) -> Hdc;
    fn ReleaseDC(hwnd: Hwnd, hdc: Hdc) -> i32;
    fn FindWindowW(class_name: *const u16, window_name: *const u16) -> Hwnd;
    fn SetWindowRgn(hwnd: Hwnd, rgn: Hrgn, redraw: i32) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(hdc: Hdc) -> Hdc;
    fn DeleteDC(hdc: Hdc) -> i32;
    fn SelectObject(hdc: Hdc, obj: *mut c_void) -> *mut c_void;
    fn DeleteObject(obj: *mut c_void) -> i32;
    fn CreateDIBSection(
        hdc: Hdc,
        pbmi: *const BitmapInfoHeader,
        usage: u32,
        ppv_bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> Hbitmap;
    fn CreateRoundRectRgn(x1: i32, y1: i32, x2: i32, y2: i32, w: i32, h: i32) -> Hrgn;
}

unsafe extern "system" fn wnd_proc(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_NCHITTEST {
        return HTTRANSPARENT;
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

static LAST_PILL_CLIP: LazyLock<Mutex<(i32, i32)>> = LazyLock::new(|| Mutex::new((0, 0)));

/// Clips the small Skydive pill HWND to a clean rounded capsule so wgpu's
/// opaque outer corners are never visible, and marks it `WS_EX_NOACTIVATE` so
/// clicking buttons on the pill never steals keyboard focus from the user's app.
pub(crate) fn clip_pill_window(title: &str, w_px: i32, h_px: i32) {
    let wtitle = wide(title);
    let hwnd = unsafe { FindWindowW(std::ptr::null(), wtitle.as_ptr()) };
    if hwnd.is_null() {
        return;
    }
    // Always enforce WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW so interacting with
    // the pill (mic, hands-free, stop) never steals foreground focus.
    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let want = ex | (WS_EX_NOACTIVATE as isize) | (WS_EX_TOOLWINDOW as isize);
    if want != ex {
        unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want) };
    }
    let mut last = LAST_PILL_CLIP.lock().unwrap();
    if *last == (w_px, h_px) {
        return;
    }
    let rgn = unsafe { CreateRoundRectRgn(2, 2, (w_px - 1).max(4), (h_px - 1).max(4), h_px - 4, h_px - 4) };
    if !rgn.is_null() {
        unsafe {
            // SetWindowRgn takes ownership of `rgn` on success; bRedraw=0 avoids
            // synchronous WndProc re-entrancy inside eframe's frame callback.
            if SetWindowRgn(hwnd, rgn, 0) == 0 {
                DeleteObject(rgn);
            } else {
                *last = (w_px, h_px);
            }
        }
    }
}

/// Resets cached pill region size when Skydive closes so it re-clips on next open.
pub(crate) fn reset_pill_clip() {
    *LAST_PILL_CLIP.lock().unwrap() = (0, 0);
}

// ------------------------------------------------ Overlay worker thread

struct SharedOverlay {
    frame: Option<OverlayFrame>,
    version: u64,
}

static OVERLAY: LazyLock<Mutex<SharedOverlay>> = LazyLock::new(|| Mutex::new(SharedOverlay { frame: None, version: 0 }));
static STARTED: OnceLock<()> = OnceLock::new();

fn ensure_thread() {
    STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new().name("skydive-overlay".into()).spawn(overlay_thread);
    });
}

/// Submits a frame to the native layered overlay (or hides it if `frame` is None/empty).
pub(crate) fn submit(frame: Option<OverlayFrame>) {
    let frame = frame.filter(|f| !f.is_empty());
    if frame.is_some() {
        ensure_thread();
    } else if STARTED.get().is_none() {
        return;
    }
    let mut g = OVERLAY.lock().unwrap();
    g.frame = frame;
    g.version = g.version.wrapping_add(1);
}

fn overlay_thread() {
    let class_name = wide("OakSkydiveLayeredOverlay");
    let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WndClassExW {
        cb_size: std::mem::size_of::<WndClassExW>() as u32,
        style: 0,
        lpfn_wnd_proc: wnd_proc,
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: hinst,
        h_icon: std::ptr::null_mut(),
        h_cursor: std::ptr::null_mut(),
        hbr_background: std::ptr::null_mut(),
        lpsz_menu_name: std::ptr::null(),
        lpsz_class_name: class_name.as_ptr(),
        h_icon_sm: std::ptr::null_mut(),
    };
    unsafe { RegisterClassExW(&wc) };
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            wide("Oak Skydive Overlay").as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null_mut(),
        )
    };
    if hwnd.is_null() {
        return;
    }

    let mut last_ver = 0u64;
    let mut visible = false;
    let mut canvas = Canvas::new();

    loop {
        // Pump Win32 messages so the window stays responsive.
        unsafe {
            let mut msg: Msg = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        let next = {
            let g = OVERLAY.lock().unwrap();
            if g.version != last_ver {
                last_ver = g.version;
                Some(g.frame.clone())
            } else {
                None
            }
        };

        if let Some(frame_opt) = next {
            match frame_opt {
                None => {
                    if visible {
                        unsafe { ShowWindow(hwnd, SW_HIDE) };
                        visible = false;
                    }
                }
                Some(frame) => {
                    if let Some((wx, wy, w, h, buf)) = render_frame(&mut canvas, &frame) {
                        present(hwnd, wx, wy, w, h, buf);
                        if !visible {
                            unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                            visible = true;
                        }
                    } else if visible {
                        unsafe { ShowWindow(hwnd, SW_HIDE) };
                        visible = false;
                    }
                }
            }
        }

        std::thread::sleep(std::time::Duration::from_millis(if visible { 16 } else { 40 }));
    }
}

fn present(hwnd: Hwnd, wx: i32, wy: i32, w: i32, h: i32, premul_bgra: &[u8]) {
    if w <= 0 || h <= 0 || premul_bgra.len() < (w as usize * h as usize * 4) {
        return;
    }
    unsafe {
        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            return;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        let bmi = BitmapInfoHeader {
            size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            width: w,
            height: -h, // top-down
            planes: 1,
            bit_count: 32,
            compression: 0,
            size_image: 0,
            x_ppm: 0,
            y_ppm: 0,
            clr_used: 0,
            clr_important: 0,
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(mem_dc, &bmi, 0, &mut bits, std::ptr::null_mut(), 0);
        if !bmp.is_null() && !bits.is_null() {
            let old = SelectObject(mem_dc, bmp);
            std::ptr::copy_nonoverlapping(premul_bgra.as_ptr(), bits as *mut u8, w as usize * h as usize * 4);
            let dst = Point { x: wx, y: wy };
            let sz = Size { cx: w, cy: h };
            let src = Point { x: 0, y: 0 };
            let blend = BlendFunction {
                blend_op: AC_SRC_OVER,
                blend_flags: 0,
                source_constant_alpha: 255,
                alpha_format: AC_SRC_ALPHA,
            };
            UpdateLayeredWindow(hwnd, screen_dc, &dst, &sz, mem_dc, &src, 0, &blend, ULW_ALPHA);
            SelectObject(mem_dc, old);
            DeleteObject(bmp);
        }
        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
    }
}

// ------------------------------------------------ CPU 2D premultiplied BGRA renderer

fn load_font(slot: &'static OnceLock<Option<Vec<u8>>>, paths: &[&str]) -> Option<FontRef<'static>> {
    let data = slot.get_or_init(|| {
        for path in paths {
            if let Ok(b) = std::fs::read(path) {
                return Some(b);
            }
        }
        None
    });
    data.as_deref().and_then(|b| FontRef::try_from_slice(b).ok())
}

struct FontSet {
    regular: Option<FontRef<'static>>,
    bold: Option<FontRef<'static>>,
    italic: Option<FontRef<'static>>,
    mono: Option<FontRef<'static>>,
}

impl FontSet {
    fn load() -> Self {
        static REG: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static BOLD: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static ITAL: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static MONO: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        let regular = load_font(&REG, &[r"C:\Windows\Fonts\segoeui.ttf", r"C:\Windows\Fonts\arial.ttf"]);
        let bold = load_font(&BOLD, &[r"C:\Windows\Fonts\segoeuib.ttf", r"C:\Windows\Fonts\arialbd.ttf"]);
        let italic = load_font(&ITAL, &[r"C:\Windows\Fonts\segoeuii.ttf", r"C:\Windows\Fonts\ariali.ttf"]);
        let mono = load_font(&MONO, &[r"C:\Windows\Fonts\consola.ttf", r"C:\Windows\Fonts\CascadiaMono.ttf", r"C:\Windows\Fonts\lucon.ttf"]);
        Self { regular, bold, italic, mono }
    }

    fn pick(&self, style: SpanStyle) -> Option<&FontRef<'static>> {
        match style {
            SpanStyle::Normal => self.regular.as_ref(),
            SpanStyle::Bold | SpanStyle::Heading => self.bold.as_ref().or(self.regular.as_ref()),
            SpanStyle::Italic => self.italic.as_ref().or(self.regular.as_ref()),
            SpanStyle::Code => self.mono.as_ref().or(self.regular.as_ref()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpanStyle {
    Normal,
    Bold,
    Italic,
    Code,
    Heading,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StyledSpan {
    text: String,
    style: SpanStyle,
}

#[derive(Clone, Debug)]
struct RichLine {
    spans: Vec<StyledSpan>,
    indent: f32,
    px_size: f32,
    line_h: f32,
    code_block: bool,
    quote: bool,
    gap_before: f32,
}

struct Canvas {
    w: i32,
    h: i32,
    ox: i32,
    oy: i32,
    /// Premultiplied BGRA pixels.
    buf: Vec<u8>,
}

impl Canvas {
    fn new() -> Self {
        Self { w: 0, h: 0, ox: 0, oy: 0, buf: vec![] }
    }

    fn reset(&mut self, ox: i32, oy: i32, w: i32, h: i32) {
        self.ox = ox;
        self.oy = oy;
        self.w = w;
        self.h = h;
        let len = (w as usize) * (h as usize) * 4;
        self.buf.clear();
        self.buf.resize(len, 0);
    }

    #[inline]
    fn blend_px(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8, a: f32) {
        if a <= 0.002 {
            return;
        }
        let lx = x - self.ox;
        let ly = y - self.oy;
        if lx < 0 || ly < 0 || lx >= self.w || ly >= self.h {
            return;
        }
        let idx = ((ly as usize) * (self.w as usize) + (lx as usize)) * 4;
        let sa = a.clamp(0.0, 1.0);
        let inv = 1.0 - sa;
        let sr = r as f32 * sa;
        let sg = g as f32 * sa;
        let sb = b as f32 * sa;
        let db = self.buf[idx] as f32;
        let dg = self.buf[idx + 1] as f32;
        let dr = self.buf[idx + 2] as f32;
        let da = self.buf[idx + 3] as f32 / 255.0;
        self.buf[idx] = (sb + db * inv).min(255.0) as u8;
        self.buf[idx + 1] = (sg + dg * inv).min(255.0) as u8;
        self.buf[idx + 2] = (sr + dr * inv).min(255.0) as u8;
        self.buf[idx + 3] = ((sa + da * inv).min(1.0) * 255.0) as u8;
    }

    fn fill_rrect(&mut self, x0: f32, y0: f32, w: f32, h: f32, radius: f32, col: [u8; 3], alpha: f32) {
        if alpha <= 0.002 || w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = radius.min(w * 0.5).min(h * 0.5);
        let cx = x0 + w * 0.5;
        let cy = y0 + h * 0.5;
        let hx = w * 0.5 - r;
        let hy = h * 0.5 - r;
        let min_x = (x0.floor() as i32 - 1).max(self.ox);
        let max_x = ((x0 + w).ceil() as i32 + 1).min(self.ox + self.w - 1);
        let min_y = (y0.floor() as i32 - 1).max(self.oy);
        let max_y = ((y0 + h).ceil() as i32 + 1).min(self.oy + self.h - 1);
        for py in min_y..=max_y {
            let dy = ((py as f32 + 0.5) - cy).abs() - hy;
            for px in min_x..=max_x {
                let dx = ((px as f32 + 0.5) - cx).abs() - hx;
                let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(px, py, col[0], col[1], col[2], alpha * cov);
                }
            }
        }
    }

    fn stroke_rrect(&mut self, x0: f32, y0: f32, w: f32, h: f32, radius: f32, thickness: f32, col: [u8; 3], alpha: f32) {
        if alpha <= 0.002 || w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = radius.min(w * 0.5).min(h * 0.5);
        let cx = x0 + w * 0.5;
        let cy = y0 + h * 0.5;
        let hx = w * 0.5 - r;
        let hy = h * 0.5 - r;
        let half_t = thickness * 0.5;
        let pad = thickness.ceil() as i32 + 2;
        let min_x = (x0.floor() as i32 - pad).max(self.ox);
        let max_x = ((x0 + w).ceil() as i32 + pad).min(self.ox + self.w - 1);
        let min_y = (y0.floor() as i32 - pad).max(self.oy);
        let max_y = ((y0 + h).ceil() as i32 + pad).min(self.oy + self.h - 1);
        for py in min_y..=max_y {
            let dy = ((py as f32 + 0.5) - cy).abs() - hy;
            for px in min_x..=max_x {
                let dx = ((px as f32 + 0.5) - cx).abs() - hx;
                let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
                let ring = dist.abs() - half_t;
                let cov = (0.5 - ring).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(px, py, col[0], col[1], col[2], alpha * cov);
                }
            }
        }
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 3], alpha: f32) {
        if alpha <= 0.002 || r <= 0.0 {
            return;
        }
        let min_x = ((cx - r).floor() as i32 - 1).max(self.ox);
        let max_x = ((cx + r).ceil() as i32 + 1).min(self.ox + self.w - 1);
        let min_y = ((cy - r).floor() as i32 - 1).max(self.oy);
        let max_y = ((cy + r).ceil() as i32 + 1).min(self.oy + self.h - 1);
        for py in min_y..=max_y {
            for px in min_x..=max_x {
                let d = ((px as f32 + 0.5) - cx).hypot((py as f32 + 0.5) - cy) - r;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(px, py, col[0], col[1], col[2], alpha * cov);
                }
            }
        }
    }

    fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, thickness: f32, col: [u8; 3], alpha: f32) {
        if alpha <= 0.002 || r <= 0.0 {
            return;
        }
        let half_t = thickness * 0.5;
        let pad = thickness.ceil() as i32 + 2;
        let min_x = ((cx - r).floor() as i32 - pad).max(self.ox);
        let max_x = ((cx + r).ceil() as i32 + pad).min(self.ox + self.w - 1);
        let min_y = ((cy - r).floor() as i32 - pad).max(self.oy);
        let max_y = ((cy + r).ceil() as i32 + pad).min(self.oy + self.h - 1);
        for py in min_y..=max_y {
            for px in min_x..=max_x {
                let d = (((px as f32 + 0.5) - cx).hypot((py as f32 + 0.5) - cy) - r).abs() - half_t;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(px, py, col[0], col[1], col[2], alpha * cov);
                }
            }
        }
    }

    fn draw_glyph_run(&mut self, font: &FontRef<'_>, px_size: f32, x0: f32, baseline: f32, text: &str, col: [u8; 3], alpha: f32) -> f32 {
        let sf = font.as_scaled(PxScale::from(px_size));
        let mut pen_x = x0;
        let mut prev = None;
        for ch in text.chars() {
            let gid = sf.glyph_id(ch);
            if let Some(p) = prev {
                pen_x += sf.kern(p, gid);
            }
            let glyph = gid.with_scale_and_position(PxScale::from(px_size), ab_glyph::point(pen_x, baseline));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let b = outlined.px_bounds();
                outlined.draw(|gx, gy, cov| {
                    self.blend_px(b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32, col[0], col[1], col[2], cov * alpha);
                });
            }
            pen_x += sf.h_advance(gid);
            prev = Some(gid);
        }
        pen_x
    }

    fn draw_rich_lines(&mut self, fonts: &FontSet, x0: f32, y0: f32, content_w: f32, lines: &[RichLine], accent: [u8; 3], alpha: f32) {
        let mut cur_y = y0;
        for line in lines {
            cur_y += line.gap_before;
            if line.code_block {
                self.fill_rrect(x0 + line.indent - 6.0, cur_y - 2.0, (content_w - line.indent + 12.0).max(20.0), line.line_h, 5.0, [34, 38, 46], 0.85 * alpha);
            }
            if line.quote {
                self.fill_rrect(x0, cur_y + 2.0, 3.0, (line.line_h - 4.0).max(6.0), 1.5, accent, 0.75 * alpha);
            }
            let base_ascent = fonts
                .regular
                .as_ref()
                .map(|f| f.as_scaled(PxScale::from(line.px_size)).ascent())
                .unwrap_or(line.px_size * 0.8);
            let baseline = cur_y + base_ascent;
            let mut pen_x = x0 + line.indent;
            for span in &line.spans {
                let is_inline_code = span.style == SpanStyle::Code && !line.code_block;
                let span_px = if span.style == SpanStyle::Code { line.px_size * 0.88 } else { line.px_size };
                let col = match span.style {
                    SpanStyle::Bold | SpanStyle::Heading => [255, 255, 255],
                    SpanStyle::Italic => [232, 236, 242],
                    SpanStyle::Code => [216, 232, 255],
                    SpanStyle::Normal => [242, 244, 247],
                };
                let pad = if is_inline_code { 4.5 } else { 0.0 };
                let run_w = measure_span(fonts, span_px, span);
                if is_inline_code && !span.text.trim().is_empty() {
                    self.fill_rrect(pen_x, cur_y + 1.0, run_w + pad * 2.0, (line.line_h - 3.0).max(line.px_size), 5.0, [44, 50, 60], 0.92 * alpha);
                }
                pen_x += pad;
                if let Some(font) = fonts.pick(span.style) {
                    pen_x = self.draw_glyph_run(font, span_px, pen_x, baseline, &span.text, col, alpha);
                } else {
                    pen_x += run_w;
                }
                pen_x += pad;
            }
            cur_y += line.line_h;
        }
    }
}

fn measure_line(font: &FontRef<'_>, px_size: f32, text: &str) -> f32 {
    let sf = font.as_scaled(PxScale::from(px_size));
    let mut w = 0.0f32;
    let mut prev = None;
    for ch in text.chars() {
        let gid = sf.glyph_id(ch);
        if let Some(p) = prev {
            w += sf.kern(p, gid);
        }
        w += sf.h_advance(gid);
        prev = Some(gid);
    }
    w
}

fn measure_span(fonts: &FontSet, px_size: f32, span: &StyledSpan) -> f32 {
    let span_px = if span.style == SpanStyle::Code { px_size * 0.88 } else { px_size };
    match fonts.pick(span.style) {
        Some(f) => measure_line(f, span_px, &span.text),
        None => span.text.chars().count() as f32 * span_px * 0.55,
    }
}

/// Parses inline markdown (`**bold**`, `*italic*`, `` `code` ``, `[label](url)`)
/// into styled spans without leaving raw markdown punctuation behind.
fn parse_inline_md(input: &str, base_style: SpanStyle) -> Vec<StyledSpan> {
    let mut out: Vec<StyledSpan> = Vec::new();
    let push = |out: &mut Vec<StyledSpan>, style: SpanStyle, s: &str| {
        if s.is_empty() {
            return;
        }
        if let Some(last) = out.last_mut()
            && last.style == style
        {
            last.text.push_str(s);
        } else {
            out.push(StyledSpan { text: s.to_string(), style });
        }
    };
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut plain_start = 0usize;

    while i < len {
        // Inline `code`
        if bytes[i] == b'`'
            && let Some(end_rel) = input[i + 1..].find('`')
            && end_rel > 0
        {
            push(&mut out, base_style, &input[plain_start..i]);
            push(&mut out, SpanStyle::Code, &input[i + 1..i + 1 + end_rel]);
            i = i + 2 + end_rel;
            plain_start = i;
            continue;
        }
        // **bold** or __bold__
        if i + 1 < len && ((bytes[i] == b'*' && bytes[i + 1] == b'*') || (bytes[i] == b'_' && bytes[i + 1] == b'_')) {
            let delim = &input[i..i + 2];
            if let Some(end_rel) = input[i + 2..].find(delim)
                && end_rel > 0
            {
                push(&mut out, base_style, &input[plain_start..i]);
                push(&mut out, SpanStyle::Bold, &input[i + 2..i + 2 + end_rel]);
                i = i + 4 + end_rel;
                plain_start = i;
                continue;
            }
        }
        // *italic* (single star, not followed by space or star)
        if bytes[i] == b'*'
            && i + 1 < len
            && bytes[i + 1] != b' '
            && bytes[i + 1] != b'*'
            && let Some(end_rel) = input[i + 1..].find('*')
            && end_rel > 0
            && input.as_bytes()[i + end_rel] != b' '
        {
            push(&mut out, base_style, &input[plain_start..i]);
            push(&mut out, SpanStyle::Italic, &input[i + 1..i + 1 + end_rel]);
            i = i + 2 + end_rel;
            plain_start = i;
            continue;
        }
        // Markdown link [label](url) -> render label cleanly
        if bytes[i] == b'['
            && let Some(close_br) = input[i + 1..].find("](")
            && let Some(close_par) = input[i + 1 + close_br + 2..].find(')')
        {
            push(&mut out, base_style, &input[plain_start..i]);
            push(&mut out, SpanStyle::Bold, &input[i + 1..i + 1 + close_br]);
            i = i + 1 + close_br + 2 + close_par + 1;
            plain_start = i;
            continue;
        }
        // Advance one UTF-8 char
        let ch_len = input[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }
    push(&mut out, base_style, &input[plain_start..]);
    out
}

/// Breaks styled spans into word-wrapped lines that respect font metrics and
/// inline code pill padding.
fn wrap_rich_spans(
    fonts: &FontSet,
    spans: &[StyledSpan],
    px_size: f32,
    line_h: f32,
    max_w: f32,
    first_indent: f32,
    cont_indent: f32,
    quote: bool,
    gap_before: f32,
) -> Vec<RichLine> {
    // Tokenize into indivisible word/space chunks preserving style.
    let mut tokens: Vec<StyledSpan> = Vec::new();
    for sp in spans {
        if sp.style == SpanStyle::Code {
            tokens.push(sp.clone());
            continue;
        }
        let mut buf = String::new();
        let mut is_ws = None;
        for ch in sp.text.chars() {
            let w = ch.is_whitespace();
            if is_ws == Some(w) {
                buf.push(ch);
            } else {
                if !buf.is_empty() {
                    tokens.push(StyledSpan { text: std::mem::take(&mut buf), style: sp.style });
                }
                buf.push(ch);
                is_ws = Some(w);
            }
        }
        if !buf.is_empty() {
            tokens.push(StyledSpan { text: buf, style: sp.style });
        }
    }

    let mut out: Vec<RichLine> = Vec::new();
    let mut cur: Vec<StyledSpan> = Vec::new();
    let mut cur_w = 0.0f32;
    let mut is_first = true;

    let flush = |out: &mut Vec<RichLine>, cur: &mut Vec<StyledSpan>, is_first: &mut bool| {
        // Trim trailing whitespace on wrapped line.
        while let Some(last) = cur.last_mut() {
            if last.style != SpanStyle::Code && last.text.trim().is_empty() {
                cur.pop();
            } else {
                break;
            }
        }
        out.push(RichLine {
            spans: std::mem::take(cur),
            indent: if *is_first { first_indent } else { cont_indent },
            px_size,
            line_h,
            code_block: false,
            quote,
            gap_before: if *is_first { gap_before } else { 0.0 },
        });
        *is_first = false;
    };

    for tok in tokens {
        let is_space = tok.style != SpanStyle::Code && tok.text.trim().is_empty();
        if cur.is_empty() && is_space {
            continue;
        }
        let pad = if tok.style == SpanStyle::Code { 9.0 } else { 0.0 };
        let tw = measure_span(fonts, px_size, &tok) + pad;
        let indent = if is_first { first_indent } else { cont_indent };
        let avail = (max_w - indent).max(60.0);
        if !cur.is_empty() && !is_space && cur_w + tw > avail {
            flush(&mut out, &mut cur, &mut is_first);
            cur_w = 0.0;
        }
        if let Some(last) = cur.last_mut()
            && last.style == tok.style
            && tok.style != SpanStyle::Code
        {
            last.text.push_str(&tok.text);
        } else {
            cur.push(tok);
        }
        cur_w += tw;
    }
    if !cur.is_empty() || out.is_empty() {
        flush(&mut out, &mut cur, &mut is_first);
    }
    out
}

fn layout_markdown(fonts: &FontSet, px_size: f32, text: &str, max_w: f32) -> (Vec<RichLine>, f32, f32) {
    let base_line_h = match fonts.regular.as_ref() {
        Some(f) => (f.as_scaled(PxScale::from(px_size)).height() * 1.28).max(px_size * 1.28),
        None => px_size * 1.28,
    };
    let mut lines: Vec<RichLine> = Vec::new();
    let mut in_code_fence = false;
    let mut pending_gap = 0.0f32;

    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") {
            in_code_fence = !in_code_fence;
            pending_gap = (px_size * 0.35).max(pending_gap);
            continue;
        }
        if in_code_fence {
            let code_px = px_size * 0.88;
            let code_lh = base_line_h * 0.94;
            let gap = std::mem::take(&mut pending_gap);
            lines.push(RichLine {
                spans: vec![StyledSpan { text: raw.to_string(), style: SpanStyle::Code }],
                indent: 10.0,
                px_size: code_px,
                line_h: code_lh,
                code_block: true,
                quote: false,
                gap_before: gap,
            });
            continue;
        }
        if trimmed.is_empty() {
            if !lines.is_empty() {
                pending_gap = (px_size * 0.42).max(pending_gap);
            }
            continue;
        }
        let gap = std::mem::take(&mut pending_gap);

        // Headings: # / ## / ###
        if let Some(rest) = trimmed.strip_prefix("### ").or_else(|| trimmed.strip_prefix("## ")).or_else(|| trimmed.strip_prefix("# ")) {
            let h_px = px_size * 1.12;
            let h_lh = base_line_h * 1.15;
            let spans = parse_inline_md(rest.trim(), SpanStyle::Heading);
            let h_gap = if lines.is_empty() { 0.0 } else { gap.max(px_size * 0.35) };
            lines.extend(wrap_rich_spans(fonts, &spans, h_px, h_lh, max_w, 0.0, 0.0, false, h_gap));
            continue;
        }

        // Blockquotes: > ...
        if let Some(rest) = trimmed.strip_prefix("> ") {
            let spans = parse_inline_md(rest, SpanStyle::Italic);
            lines.extend(wrap_rich_spans(fonts, &spans, px_size, base_line_h, max_w, 12.0, 12.0, true, gap));
            continue;
        }

        // Unordered bullets: - / * / •
        if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")).or_else(|| trimmed.strip_prefix("• ")) {
            let mut spans = vec![StyledSpan { text: "• ".to_string(), style: SpanStyle::Bold }];
            spans.extend(parse_inline_md(rest, SpanStyle::Normal));
            lines.extend(wrap_rich_spans(fonts, &spans, px_size, base_line_h, max_w, 4.0, 18.0, false, gap));
            continue;
        }

        // Ordered list items: 1. / 2. ...
        if let Some(dot) = trimmed.find(". ")
            && dot > 0
            && dot <= 3
            && trimmed[..dot].chars().all(|c| c.is_ascii_digit())
        {
            let prefix = format!("{} ", &trimmed[..=dot]);
            let rest = &trimmed[dot + 2..];
            let mut spans = vec![StyledSpan { text: prefix, style: SpanStyle::Bold }];
            spans.extend(parse_inline_md(rest, SpanStyle::Normal));
            lines.extend(wrap_rich_spans(fonts, &spans, px_size, base_line_h, max_w, 2.0, 22.0, false, gap));
            continue;
        }

        let spans = parse_inline_md(trimmed, SpanStyle::Normal);
        lines.extend(wrap_rich_spans(fonts, &spans, px_size, base_line_h, max_w, 0.0, 0.0, false, gap));
    }

    if lines.is_empty() {
        lines.push(RichLine {
            spans: vec![],
            indent: 0.0,
            px_size,
            line_h: base_line_h,
            code_block: false,
            quote: false,
            gap_before: 0.0,
        });
    }

    let mut max_line_w = 0.0f32;
    let mut total_h = 0.0f32;
    for l in &lines {
        let mut lw = l.indent;
        for sp in &l.spans {
            let pad = if sp.style == SpanStyle::Code && !l.code_block { 9.0 } else { 0.0 };
            lw += measure_span(fonts, l.px_size, sp) + pad;
        }
        max_line_w = max_line_w.max(lw);
        total_h += l.gap_before + l.line_h;
    }
    (lines, max_line_w.min(max_w), total_h)
}

struct CardLayout {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    pad_x: f32,
    pad_y: f32,
    radius: f32,
    lines: Vec<RichLine>,
    alpha: f32,
    border_alpha: f32,
}

#[allow(clippy::too_many_arguments)]
fn layout_card(
    fonts: &FontSet,
    anchor_x: f32,
    anchor_y: f32,
    text: &str,
    max_w: f32,
    px_size: f32,
    pad_x: f32,
    pad_y: f32,
    radius: f32,
    mw: f32,
    mh: f32,
    above: bool,
    top_centered: bool,
    alpha: f32,
    border_alpha: f32,
) -> CardLayout {
    let usable_w = max_w.min((mw - pad_x * 2.0 - 32.0).max(200.0));
    let mut eff_px = px_size;
    let (mut lines, mut tw, mut th) = layout_markdown(fonts, eff_px, text, usable_w);
    // If a very long reply would exceed screen height, gently shrink font (never truncate text!).
    let max_h = (mh - 108.0).max(200.0);
    if th + pad_y * 2.0 > max_h && eff_px > 14.0 {
        let wider = (usable_w * 1.35).min((mw - pad_x * 2.0 - 32.0).max(usable_w));
        eff_px = (eff_px * 0.84).max(14.5);
        (lines, tw, th) = layout_markdown(fonts, eff_px, text, wider);
    }
    let w = (tw + pad_x * 2.0).ceil();
    let h = (th + pad_y * 2.0).ceil();
    let x = (anchor_x - w * 0.5).clamp(16.0, (mw - w - 16.0).max(16.0)).round();
    let y = if top_centered {
        anchor_y.round()
    } else if above {
        (anchor_y - h).clamp(72.0, (mh - h - 16.0).max(72.0)).round()
    } else {
        anchor_y.clamp(72.0, (mh - h - 16.0).max(72.0)).round()
    };
    CardLayout { x, y, w, h, pad_x, pad_y, radius, lines, alpha, border_alpha }
}

fn render_frame<'a>(canvas: &'a mut Canvas, f: &OverlayFrame) -> Option<(i32, i32, i32, i32, &'a [u8])> {
    let fonts = FontSet::load();
    let s = f.scale.max(1.0);
    let mw = f.mw as f32;
    let mh = f.mh as f32;

    // Pre-layout all cards so we can compute a tight bounding box around active items.
    let mut cards: Vec<CardLayout> = Vec::new();
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut expand = |x0: f32, y0: f32, x1: f32, y1: f32| {
        min_x = min_x.min(x0);
        min_y = min_y.min(y0);
        max_x = max_x.max(x1);
        max_y = max_y.max(y1);
    };

    for r in &f.ripples {
        let rad = (6.0 + 24.0 * r.frac) * s + 6.0;
        expand(r.x - rad, r.y - rad, r.x + rad, r.y + rad);
    }
    for h in &f.highlights {
        if h.alpha <= 0.01 {
            continue;
        }
        let x0 = h.x - h.w * 0.5;
        let y0 = h.y - h.h * 0.5;
        expand(x0 - 10.0 * s, y0 - 10.0 * s, x0 + h.w + 10.0 * s, y0 + h.h + 10.0 * s);
        if !h.note.is_empty() {
            let c = layout_card(&fonts, h.x, (y0 - 12.0 * s).max(72.0 * s), &h.note, 420.0 * s, 19.5 * s, 16.0 * s, 11.0 * s, 14.0 * s, mw, mh, true, false, h.alpha, 0.68);
            expand(c.x - 4.0, c.y - 4.0, c.x + c.w + 4.0, c.y + c.h + 8.0 * s);
            cards.push(c);
        }
    }
    for c_in in &f.callouts {
        if c_in.alpha <= 0.01 {
            continue;
        }
        expand(c_in.x - 14.0 * s, c_in.y - 14.0 * s, c_in.x + 14.0 * s, c_in.y + 14.0 * s);
        let above = c_in.y > 140.0 * s;
        let ay = if above { c_in.y - 16.0 * s } else { c_in.y + 16.0 * s };
        let c = layout_card(&fonts, c_in.x, ay, &c_in.text, 420.0 * s, 19.5 * s, 16.0 * s, 11.0 * s, 14.0 * s, mw, mh, above, false, c_in.alpha, 0.68);
        expand(c.x - 4.0, c.y - 4.0, c.x + c.w + 4.0, c.y + c.h + 8.0 * s);
        cards.push(c);
    }
    if let Some(rep) = &f.reply
        && rep.alpha > 0.01
    {
        let slide_y = (68.0 - (1.0 - rep.enter) * 10.0) * s;
        let c = layout_card(&fonts, mw * 0.5, slide_y, &rep.text, 700.0 * s, 21.5 * s, 22.0 * s, 14.0 * s, 16.0 * s, mw, mh, false, true, rep.alpha, 0.55);
        expand(c.x - 4.0, c.y - 4.0, c.x + c.w + 4.0, c.y + c.h + 8.0 * s);
        cards.push(c);
    }

    if !min_x.is_finite() || !min_y.is_finite() {
        return None;
    }
    let bx0 = (min_x.floor() as i32).clamp(0, f.mw.saturating_sub(1));
    let by0 = (min_y.floor() as i32).clamp(0, f.mh.saturating_sub(1));
    let bx1 = (max_x.ceil() as i32).clamp(bx0 + 1, f.mw);
    let by1 = (max_y.ceil() as i32).clamp(by0 + 1, f.mh);
    let bw = bx1 - bx0;
    let bh = by1 - by0;
    if bw <= 0 || bh <= 0 {
        return None;
    }

    canvas.reset(bx0, by0, bw, bh);

    // 1. Ripples.
    for r in &f.ripples {
        let u = 1.0 - r.frac.clamp(0.0, 1.0);
        let ease = 1.0 - u * u * u;
        let radius = (6.0 + 24.0 * ease) * s;
        let alpha = (1.0 - r.frac).clamp(0.0, 1.0);
        canvas.stroke_circle(r.x, r.y, radius, 2.0 * s, f.accent, alpha * 0.9);
        canvas.fill_circle(r.x, r.y, 4.0 * s * (1.0 - r.frac * 0.5), f.accent, alpha * 0.7);
    }

    // 2. Highlight boxes.
    for h in &f.highlights {
        if h.alpha <= 0.01 {
            continue;
        }
        let x0 = h.x - h.w * 0.5;
        let y0 = h.y - h.h * 0.5;
        canvas.fill_rrect(x0, y0, h.w, h.h, 10.0 * s, f.accent, h.alpha * 0.12);
        canvas.stroke_rrect(x0 - 2.0 * s, y0 - 2.0 * s, h.w + 4.0 * s, h.h + 4.0 * s, 12.0 * s, 4.0 * s, f.accent, h.alpha * 0.25 * h.pulse);
        canvas.stroke_rrect(x0, y0, h.w, h.h, 10.0 * s, 2.0 * s, f.accent, h.alpha * 0.92);
    }

    // 3. Callout anchor dots.
    for c in &f.callouts {
        if c.alpha <= 0.01 {
            continue;
        }
        canvas.fill_circle(c.x, c.y, 9.5 * s, f.accent, c.alpha * 0.28);
        canvas.fill_circle(c.x, c.y, 4.8 * s, f.accent, c.alpha);
        canvas.stroke_circle(c.x, c.y, 4.8 * s, 1.5 * s, [255, 255, 255], c.alpha * 0.9);
    }

    // 4. All bubble cards (shadow + body + accent border + rich markdown text).
    for c in &cards {
        canvas.fill_rrect(c.x, c.y + 4.0 * s, c.w, c.h, c.radius, [0, 0, 0], 0.36 * c.alpha);
        canvas.fill_rrect(c.x, c.y, c.w, c.h, c.radius, [20, 22, 25], 0.94 * c.alpha);
        canvas.stroke_rrect(c.x, c.y, c.w, c.h, c.radius, 1.2 * s, f.accent, c.border_alpha * c.alpha);
        canvas.draw_rich_lines(&fonts, c.x + c.pad_x, c.y + c.pad_y, (c.w - c.pad_x * 2.0).max(20.0), &c.lines, f.accent, c.alpha);
    }

    Some((f.mx + bx0, f.my + by0, bw, bh, &canvas.buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inline_markdown_cleanly() {
        let spans = parse_inline_md("Press **I** then `Shift+D` and *drag* [Docs](https://example.com).", SpanStyle::Normal);
        assert_eq!(
            spans,
            vec![
                StyledSpan { text: "Press ".into(), style: SpanStyle::Normal },
                StyledSpan { text: "I".into(), style: SpanStyle::Bold },
                StyledSpan { text: " then ".into(), style: SpanStyle::Normal },
                StyledSpan { text: "Shift+D".into(), style: SpanStyle::Code },
                StyledSpan { text: " and ".into(), style: SpanStyle::Normal },
                StyledSpan { text: "drag".into(), style: SpanStyle::Italic },
                StyledSpan { text: " ".into(), style: SpanStyle::Normal },
                StyledSpan { text: "Docs".into(), style: SpanStyle::Bold },
                StyledSpan { text: ".".into(), style: SpanStyle::Normal },
            ]
        );
    }

    #[test]
    fn lays_out_markdown_blocks_without_truncating() {
        let fonts = FontSet::load();
        let md = "### Summary\n\n- Press **I** to inset\n- Use `Shift+D` to duplicate\n\n1. First step\n2. Second step";
        let (lines, w, h) = layout_markdown(&fonts, 20.0, md, 600.0);
        let flat: String = lines.iter().flat_map(|l| l.spans.iter().map(|s| s.text.as_str())).collect();
        assert!(flat.contains("Summary"));
        assert!(flat.contains("• Press I to inset"));
        assert!(flat.contains("Shift+D"));
        assert!(flat.contains("2. Second step"));
        assert!(!flat.contains("**"));
        assert!(!flat.contains('`'));
        assert!(w > 0.0 && h > 0.0);
    }
}
