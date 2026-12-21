//! Lightweight Windows UI Automation (UIA) inspector: walks a window's control
//! tree via COM (`IUIAutomation` + `IUIAutomationCacheRequest`) with zero extra
//! crate dependencies, returning a compact `fast.js`-style listing of controls
//! (`[1] button "Save" (520,410)`) and visible text so WINDOW `act` can target
//! controls semantically (`click "Save"`, `click 1`, `type "Search" "hi"`) or
//! fall back to coordinates (`click 520,410`).

use std::ffi::c_void;
use std::time::{Duration, Instant};

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

const CLSID_CUI_AUTOMATION: Guid = Guid {
    data1: 0xff48_dba4,
    data2: 0x60ef,
    data3: 0x4201,
    data4: [0xaa, 0x87, 0x54, 0x10, 0x3e, 0xef, 0x59, 0x4e],
};

const IID_IUI_AUTOMATION: Guid = Guid {
    data1: 0x30cb_e57d,
    data2: 0xd9d0,
    data3: 0x452a,
    data4: [0xab, 0x13, 0x7a, 0xc5, 0xac, 0x48, 0x25, 0xee],
};

const IID_IUI_AUTOMATION_VALUE_PATTERN: Guid = Guid {
    data1: 0xa94c_d8b1,
    data2: 0x0844,
    data3: 0x4cd6,
    data4: [0x9d, 0x2d, 0x64, 0x05, 0x37, 0xab, 0x39, 0xe9],
};

const IID_IUI_AUTOMATION_INVOKE_PATTERN: Guid = Guid {
    data1: 0xfb37_7fbe,
    data2: 0x8ea6,
    data3: 0x46d5,
    data4: [0x9c, 0x73, 0x64, 0x99, 0x64, 0x2d, 0x30, 0x59],
};

const IID_IUI_AUTOMATION_SELECTION_ITEM_PATTERN: Guid = Guid {
    data1: 0xa8ef_a66a,
    data2: 0x0fda,
    data3: 0x421a,
    data4: [0x91, 0x94, 0x38, 0x02, 0x1f, 0x35, 0x78, 0xea],
};

const IID_IUI_AUTOMATION_TOGGLE_PATTERN: Guid = Guid {
    data1: 0x94cf_8058,
    data2: 0x9b8d,
    data3: 0x4ab9,
    data4: [0x8b, 0xfd, 0x4c, 0xd0, 0xa3, 0x3c, 0x8c, 0x70],
};

const CLSCTX_INPROC_SERVER: u32 = 0x1;
const COINIT_MULTITHREADED: u32 = 0x0;
const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;

const UIA_INVOKE_PATTERN_ID: i32 = 10000;
const UIA_VALUE_PATTERN_ID: i32 = 10002;
const UIA_SELECTION_ITEM_PATTERN_ID: i32 = 10010;
const UIA_TOGGLE_PATTERN_ID: i32 = 10015;
const UIA_BOUNDING_RECTANGLE_PROP: i32 = 30001;
const UIA_CONTROL_TYPE_PROP: i32 = 30003;
const UIA_NAME_PROP: i32 = 30005;
const UIA_HAS_KEYBOARD_FOCUS_PROP: i32 = 30008;
const UIA_IS_ENABLED_PROP: i32 = 30010;
const UIA_IS_OFFSCREEN_PROP: i32 = 30022;
const UIA_VALUE_VALUE_PROP: i32 = 30045;

/// Bounds so giant Electron/browser UIA trees stay snappy (< ~250ms).
const MAX_VISITED: usize = 450;
const MAX_CONTROLS: usize = 160;
const MAX_TEXTS: usize = 80;
const MAX_DEPTH: usize = 14;
const BUDGET: Duration = Duration::from_millis(250);

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        rclsid: *const Guid,
        outer: *mut c_void,
        clsctx: u32,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> i32;
}

#[link(name = "oleaut32")]
unsafe extern "system" {
    fn SysStringLen(bstr: *mut u16) -> u32;
    fn SysFreeString(bstr: *mut u16);
}

/// RAII guard for a COM interface pointer (calls `IUnknown::Release` at slot 2).
struct ComPtr(*mut *const *const c_void);

impl ComPtr {
    unsafe fn vtbl(&self, index: usize) -> *const c_void {
        unsafe { *(*self.0).add(index) }
    }

    fn raw(&self) -> *mut c_void {
        self.0 as *mut c_void
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                    std::mem::transmute(self.vtbl(2));
                release(self.raw());
            }
        }
    }
}

struct ComGuard(bool);

impl ComGuard {
    fn enter() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED) };
        if hr >= 0 {
            Ok(Self(true))
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self(false))
        } else {
            Err(format!("CoInitializeEx failed (0x{:08x})", hr as u32))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn take_bstr(bstr: *mut u16) -> String {
    if bstr.is_null() {
        return String::new();
    }
    let s = unsafe {
        let len = SysStringLen(bstr) as usize;
        let slice = std::slice::from_raw_parts(bstr, len);
        let out = String::from_utf16_lossy(slice);
        SysFreeString(bstr);
        out
    };
    s
}

// ------------------------------------------------ raw vtable call wrappers

unsafe fn uia_create() -> Result<ComPtr, String> {
    let mut ptr: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        CoCreateInstance(
            &CLSID_CUI_AUTOMATION,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IUI_AUTOMATION,
            &mut ptr,
        )
    };
    if hr < 0 || ptr.is_null() {
        return Err(format!("UI Automation unavailable (0x{:08x})", hr as u32));
    }
    Ok(ComPtr(ptr as _))
}

unsafe fn uia_control_view_walker(uia: &ComPtr) -> Result<ComPtr, String> {
    let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(uia.vtbl(14)) };
    let mut out: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { f(uia.raw(), &mut out) };
    if hr < 0 || out.is_null() {
        return Err(format!("get_ControlViewWalker failed (0x{:08x})", hr as u32));
    }
    Ok(ComPtr(out as _))
}

unsafe fn uia_create_cache_request(uia: &ComPtr) -> Result<ComPtr, String> {
    let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(uia.vtbl(20)) };
    let mut out: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { f(uia.raw(), &mut out) };
    if hr < 0 || out.is_null() {
        return Err(format!("CreateCacheRequest failed (0x{:08x})", hr as u32));
    }
    let req = ComPtr(out as _);
    let add_prop: unsafe extern "system" fn(*mut c_void, i32) -> i32 =
        unsafe { std::mem::transmute(req.vtbl(3)) };
    let add_pat: unsafe extern "system" fn(*mut c_void, i32) -> i32 =
        unsafe { std::mem::transmute(req.vtbl(4)) };
    for prop in [
        UIA_CONTROL_TYPE_PROP,
        UIA_NAME_PROP,
        UIA_BOUNDING_RECTANGLE_PROP,
        UIA_IS_ENABLED_PROP,
        UIA_IS_OFFSCREEN_PROP,
        UIA_HAS_KEYBOARD_FOCUS_PROP,
        UIA_VALUE_VALUE_PROP,
    ] {
        let _ = unsafe { add_prop(req.raw(), prop) };
    }
    let _ = unsafe { add_pat(req.raw(), UIA_VALUE_PATTERN_ID) };
    Ok(req)
}

unsafe fn uia_element_from_handle(
    uia: &ComPtr,
    hwnd: usize,
    cache: &ComPtr,
) -> Result<ComPtr, String> {
    // IUIAutomation::ElementFromHandleBuildCache is vtable slot 10.
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(uia.vtbl(10)) };
    let mut out: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { f(uia.raw(), hwnd as *mut c_void, cache.raw(), &mut out) };
    if hr < 0 || out.is_null() {
        return Err(format!("ElementFromHandleBuildCache failed (0x{:08x})", hr as u32));
    }
    Ok(ComPtr(out as _))
}

unsafe fn uia_element_from_point(uia: &ComPtr, sx: i32, sy: i32) -> Option<ComPtr> {
    use windows_sys::Win32::Foundation::POINT;
    // IUIAutomation::ElementFromPoint is vtable slot 7.
    let f: unsafe extern "system" fn(*mut c_void, POINT, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(uia.vtbl(7)) };
    let mut out: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { f(uia.raw(), POINT { x: sx, y: sy }, &mut out) };
    (hr >= 0 && !out.is_null()).then(|| ComPtr(out as _))
}

unsafe fn walker_parent(walker: &ComPtr, el: &ComPtr) -> Option<ComPtr> {
    // IUIAutomationTreeWalker::GetParentElement is slot 3.
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(walker.vtbl(3)) };
    let mut out: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { f(walker.raw(), el.raw(), &mut out) };
    (hr >= 0 && !out.is_null()).then(|| ComPtr(out as _))
}

unsafe fn el_set_focus(el: &ComPtr) -> bool {
    // IUIAutomationElement::SetFocus is slot 3.
    let f: unsafe extern "system" fn(*mut c_void) -> i32 =
        unsafe { std::mem::transmute(el.vtbl(3)) };
    unsafe { f(el.raw()) >= 0 }
}

unsafe fn el_current_control_type(el: &ComPtr) -> i32 {
    // IUIAutomationElement::get_CurrentControlType is slot 21.
    let f: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
        unsafe { std::mem::transmute(el.vtbl(21)) };
    let mut v = 0i32;
    let _ = unsafe { f(el.raw(), &mut v) };
    v
}

unsafe fn el_current_pattern(el: &ComPtr, pattern_id: i32, iid: &Guid) -> Option<ComPtr> {
    // IUIAutomationElement::GetCurrentPatternAs is slot 14.
    let f: unsafe extern "system" fn(*mut c_void, i32, *const Guid, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(el.vtbl(14)) };
    let mut pat: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { f(el.raw(), pattern_id, iid, &mut pat) };
    (hr >= 0 && !pat.is_null()).then(|| ComPtr(pat as _))
}

unsafe fn pattern_call_slot3(pat: &ComPtr) -> bool {
    // Invoke() / Toggle() / Select() are all at vtable slot 3.
    let f: unsafe extern "system" fn(*mut c_void) -> i32 =
        unsafe { std::mem::transmute(pat.vtbl(3)) };
    unsafe { f(pat.raw()) >= 0 }
}

unsafe fn walker_first_child(walker: &ComPtr, el: &ComPtr, cache: &ComPtr) -> Option<ComPtr> {
    // IUIAutomationTreeWalker::GetFirstChildElementBuildCache is slot 10.
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(walker.vtbl(10)) };
    let mut out: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { f(walker.raw(), el.raw(), cache.raw(), &mut out) };
    (hr >= 0 && !out.is_null()).then(|| ComPtr(out as _))
}

unsafe fn walker_next_sibling(walker: &ComPtr, el: &ComPtr, cache: &ComPtr) -> Option<ComPtr> {
    // IUIAutomationTreeWalker::GetNextSiblingElementBuildCache is slot 12.
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(walker.vtbl(12)) };
    let mut out: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { f(walker.raw(), el.raw(), cache.raw(), &mut out) };
    (hr >= 0 && !out.is_null()).then(|| ComPtr(out as _))
}

unsafe fn el_cached_control_type(el: &ComPtr) -> i32 {
    // get_CachedControlType = slot 53
    let f: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
        unsafe { std::mem::transmute(el.vtbl(53)) };
    let mut v = 0i32;
    let _ = unsafe { f(el.raw(), &mut v) };
    v
}

unsafe fn el_cached_name(el: &ComPtr) -> String {
    // get_CachedName = slot 55
    let f: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
        unsafe { std::mem::transmute(el.vtbl(55)) };
    let mut bstr: *mut u16 = std::ptr::null_mut();
    let hr = unsafe { f(el.raw(), &mut bstr) };
    if hr < 0 {
        return String::new();
    }
    take_bstr(bstr)
}

unsafe fn el_cached_bool(el: &ComPtr, slot: usize) -> bool {
    let f: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
        unsafe { std::mem::transmute(el.vtbl(slot)) };
    let mut v = 0i32;
    let hr = unsafe { f(el.raw(), &mut v) };
    hr >= 0 && v != 0
}

unsafe fn el_cached_rect(el: &ComPtr) -> Rect {
    // get_CachedBoundingRectangle = slot 75
    let f: unsafe extern "system" fn(*mut c_void, *mut Rect) -> i32 =
        unsafe { std::mem::transmute(el.vtbl(75)) };
    let mut r = Rect::default();
    let _ = unsafe { f(el.raw(), &mut r) };
    r
}

unsafe fn el_cached_value(el: &ComPtr) -> String {
    // GetCachedPatternAs = slot 15
    let f: unsafe extern "system" fn(*mut c_void, i32, *const Guid, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(el.vtbl(15)) };
    let mut pat_ptr: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { f(el.raw(), UIA_VALUE_PATTERN_ID, &IID_IUI_AUTOMATION_VALUE_PATTERN, &mut pat_ptr) };
    if hr < 0 || pat_ptr.is_null() {
        return String::new();
    }
    let pat = ComPtr(pat_ptr as _);
    // IUIAutomationValuePattern::get_CachedValue = slot 6
    let gv: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
        unsafe { std::mem::transmute(pat.vtbl(6)) };
    let mut bstr: *mut u16 = std::ptr::null_mut();
    if unsafe { gv(pat.raw(), &mut bstr) } < 0 {
        return String::new();
    }
    take_bstr(bstr)
}

// ------------------------------------------------ public snapshot & search

/// One interactive (or labeled) UI control returned by UIA.
#[derive(Clone, Debug)]
pub(crate) struct Control {
    pub(crate) id: u32,
    pub(crate) kind: &'static str,
    pub(crate) name: String,
    pub(crate) value: String,
    /// Center coordinate in target-local pixels (window client or monitor).
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) enabled: bool,
    pub(crate) focused: bool,
    pub(crate) offscreen: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TextItem {
    pub(crate) text: String,
    pub(crate) x: i32,
    pub(crate) y: i32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Snapshot {
    pub(crate) controls: Vec<Control>,
    pub(crate) texts: Vec<TextItem>,
    pub(crate) truncated: bool,
}

fn control_kind(ct: i32) -> Option<(&'static str, bool, bool)> {
    // (label, interactive, editable)
    match ct {
        50000 => Some(("button", true, false)),
        50002 => Some(("checkbox", true, false)),
        50003 => Some(("combobox", true, true)),
        50004 => Some(("edit", true, true)),
        50005 => Some(("link", true, false)),
        50007 => Some(("listitem", true, false)),
        50011 => Some(("menuitem", true, false)),
        50013 => Some(("radio", true, false)),
        50015 => Some(("slider", true, false)),
        50019 => Some(("tab", true, false)),
        50020 => Some(("text", false, false)),
        50024 => Some(("treeitem", true, false)),
        50029 => Some(("dataitem", true, false)),
        50030 => Some(("document", true, true)),
        50031 => Some(("splitbutton", true, false)),
        _ => None,
    }
}

fn clean_label(s: &str, max: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        let mut t: String = flat.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

impl Snapshot {
    /// Formats the UIA listing in a compact `fast.js`-like text view.
    pub(crate) fn format(&self) -> String {
        if self.controls.is_empty() && self.texts.is_empty() {
            return "(no UIA controls exposed; use shot + coordinates)".into();
        }
        let mut lines = Vec::with_capacity(self.controls.len() + self.texts.len() + 2);
        for c in &self.controls {
            let mut line = format!("[{}] {} {:?}", c.id, c.kind, c.name);
            if !c.value.is_empty() && c.value != c.name {
                line += &format!(" value={:?}", c.value);
            }
            if c.focused {
                line += " focused";
            }
            if !c.enabled {
                line += " disabled";
            }
            if c.offscreen {
                line += " offscreen";
            }
            line += &format!(" ({},{})", c.x, c.y);
            lines.push(line);
        }
        if !self.texts.is_empty() {
            if !lines.is_empty() {
                lines.push(String::new());
            }
            for t in &self.texts {
                lines.push(format!("{:?}", t.text));
            }
        }
        if self.truncated {
            lines.push("(listing truncated; use shot + coordinates for the rest)".into());
        }
        lines.join("\n")
    }

    /// Finds a control by numeric id (`12`, `#12`, `[12]`) or quoted visible
    /// label, optionally preferring the match closest to `near`.
    pub(crate) fn find(&self, target: &str, near: Option<&str>) -> Result<&Control, String> {
        let trimmed = target.trim().trim_start_matches('#').trim_matches(['[', ']']);
        if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
            let id: u32 = trimmed.parse().map_err(|_| format!("invalid control id {target:?}"))?;
            return self
                .controls
                .iter()
                .find(|c| c.id == id)
                .ok_or_else(|| format!("control [{id}] is not in the current UIA tree (run look or shot)"));
        }
        let q = target.trim().to_lowercase();
        if q.is_empty() {
            return Err("empty target".into());
        }
        let anchor = near.and_then(|n| self.anchor_point(n));
        if near.is_some() && anchor.is_none() {
            return Err(format!("no text {:?} found to look near", near.unwrap_or("")));
        }

        // Exact matches first, then prefix/substring matches.
        let exact: Vec<&Control> = self
            .controls
            .iter()
            .filter(|c| c.name.to_lowercase() == q || (!c.value.is_empty() && c.value.to_lowercase() == q))
            .collect();
        let candidates: Vec<&Control> = if !exact.is_empty() {
            exact
        } else {
            self.controls
                .iter()
                .filter(|c| c.name.to_lowercase().contains(&q) || c.value.to_lowercase().contains(&q))
                .collect()
        };
        if candidates.is_empty() {
            return Err(match near {
                Some(n) => format!("no control matching {target:?} near {n:?} (use look or coordinates)"),
                None => format!("no control matching {target:?} (use look or coordinates)"),
            });
        }
        if candidates.len() == 1 {
            return Ok(candidates[0]);
        }
        if let Some((ax, ay)) = anchor {
            let best = candidates
                .into_iter()
                .min_by_key(|c| {
                    let dx = (c.x - ax) as i64;
                    let dy = (c.y - ay) as i64;
                    // Prefer same row (small dy) first, then overall distance.
                    (dy.abs() > 40, dx * dx + dy * dy)
                })
                .unwrap();
            return Ok(best);
        }
        // Prefer an enabled, onscreen match if unique.
        let visible: Vec<&Control> = candidates.iter().copied().filter(|c| c.enabled && !c.offscreen).collect();
        if visible.len() == 1 {
            return Ok(visible[0]);
        }
        let shown: Vec<String> = candidates
            .iter()
            .take(5)
            .map(|c| format!("[{}] {} {:?} ({},{})", c.id, c.kind, c.name, c.x, c.y))
            .collect();
        Err(format!(
            "{} controls match {target:?} ({}); use its [id], near \"<text>\", or X,Y",
            candidates.len(),
            shown.join(", ")
        ))
    }

    fn anchor_point(&self, near: &str) -> Option<(i32, i32)> {
        let q = near.trim().to_lowercase();
        if q.is_empty() {
            return None;
        }
        if let Some(t) = self.texts.iter().find(|t| t.text.to_lowercase().contains(&q)) {
            return Some((t.x, t.y));
        }
        self.controls
            .iter()
            .find(|c| c.name.to_lowercase().contains(&q) || c.value.to_lowercase().contains(&q))
            .map(|c| (c.x, c.y))
    }
}

/// Inspects window `hwnd`'s UIA control tree, translating screen coordinates
/// relative to `origin` (`(client_left, client_top)` or `(monitor_x, monitor_y)`)
/// and clipping to `bounds` (`(width, height)`).
pub(crate) fn inspect_window(hwnd: usize, origin: (i32, i32), bounds: (i32, i32)) -> Result<Snapshot, String> {
    let _com = ComGuard::enter()?;
    let uia = unsafe { uia_create()? };
    let walker = unsafe { uia_control_view_walker(&uia)? };
    let cache = unsafe { uia_create_cache_request(&uia)? };
    let root = unsafe { uia_element_from_handle(&uia, hwnd, &cache)? };
    let mut snap = Snapshot::default();
    let deadline = Instant::now() + BUDGET;
    let mut visited = 0usize;
    let mut seen_texts = std::collections::HashSet::<String>::new();

    // Iterative DFS stack: (element, depth).
    let mut stack: Vec<(ComPtr, usize)> = vec![(root, 0)];
    while let Some((el, depth)) = stack.pop() {
        if visited >= MAX_VISITED || snap.controls.len() >= MAX_CONTROLS || Instant::now() >= deadline {
            snap.truncated = true;
            break;
        }
        visited += 1;

        let ct = unsafe { el_cached_control_type(&el) };
        let rect = unsafe { el_cached_rect(&el) };
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        let cx = (rect.left + rect.right) / 2 - origin.0;
        let cy = (rect.top + rect.bottom) / 2 - origin.1;
        let in_bounds = w > 0 && h > 0 && cx >= 0 && cy >= 0 && cx < bounds.0 && cy < bounds.1;

        if in_bounds && let Some((kind, interactive, editable)) = control_kind(ct) {
            let name = clean_label(&unsafe { el_cached_name(&el) }, 80);
            let value = if editable || kind == "slider" {
                clean_label(&unsafe { el_cached_value(&el) }, 80)
            } else {
                String::new()
            };
            let focused = unsafe { el_cached_bool(&el, 58) };
            let enabled = unsafe { el_cached_bool(&el, 60) };
            let offscreen = unsafe { el_cached_bool(&el, 70) };
            if interactive {
                if !name.is_empty() || !value.is_empty() || editable {
                    let id = (snap.controls.len() + 1) as u32;
                    snap.controls.push(Control {
                        id,
                        kind,
                        name,
                        value,
                        x: cx,
                        y: cy,
                        enabled,
                        focused,
                        offscreen,
                    });
                }
            } else if !name.is_empty()
                && !offscreen
                && snap.texts.len() < MAX_TEXTS
                && seen_texts.insert(name.clone())
            {
                snap.texts.push(TextItem { text: name, x: cx, y: cy });
            }
        }

        if depth < MAX_DEPTH {
            // Collect children then push in reverse so DFS visits them in natural order.
            let mut children = Vec::new();
            let mut child = unsafe { walker_first_child(&walker, &el, &cache) };
            while let Some(c) = child {
                let next = unsafe { walker_next_sibling(&walker, &c, &cache) };
                children.push(c);
                if children.len() >= 120 {
                    snap.truncated = true;
                    break;
                }
                child = next;
            }
            for c in children.into_iter().rev() {
                stack.push((c, depth + 1));
            }
        }
    }

    Ok(snap)
}

/// Inspects the foreground window on monitor `(mx, my, mw, mh)`.
pub(crate) fn inspect_desktop(mx: i32, my: i32, mw: i32, mh: i32) -> Result<Snapshot, String> {
    let Some(fg) = crate::winctl::foreground_window() else {
        return Ok(Snapshot::default());
    };
    inspect_window(fg, (mx, my), (mw, mh))
}

/// Attempts to invoke/toggle/select the UIA element at screen coordinates
/// `(sx, sy)` without moving the user's real mouse cursor. Returns `Ok(true)`
/// when a UIA pattern handled the click, or `Ok(false)` when the caller should
/// fall back to posted window messages (e.g. text inputs, canvases, custom controls).
pub(crate) fn invoke_at(sx: i32, sy: i32) -> Result<bool, String> {
    let _com = ComGuard::enter()?;
    let uia = unsafe { uia_create()? };
    let Some(mut el) = (unsafe { uia_element_from_point(&uia, sx, sy) }) else {
        return Ok(false);
    };
    let walker = unsafe { uia_control_view_walker(&uia).ok() };

    for depth in 0..4 {
        let ct = unsafe { el_current_control_type(&el) };
        // Never invoke an edit/document/combobox — those want focus + gentle click.
        if matches!(ct, 50004 | 50030 | 50003) {
            return Ok(false);
        }
        if let Some(pat) = unsafe { el_current_pattern(&el, UIA_INVOKE_PATTERN_ID, &IID_IUI_AUTOMATION_INVOKE_PATTERN) }
            && unsafe { pattern_call_slot3(&pat) }
        {
            return Ok(true);
        }
        if matches!(ct, 50000 | 50002)
            && let Some(pat) = unsafe { el_current_pattern(&el, UIA_TOGGLE_PATTERN_ID, &IID_IUI_AUTOMATION_TOGGLE_PATTERN) }
            && unsafe { pattern_call_slot3(&pat) }
        {
            return Ok(true);
        }
        if matches!(ct, 50019 | 50013)
            && let Some(pat) = unsafe { el_current_pattern(&el, UIA_SELECTION_ITEM_PATTERN_ID, &IID_IUI_AUTOMATION_SELECTION_ITEM_PATTERN) }
            && unsafe { pattern_call_slot3(&pat) }
        {
            return Ok(true);
        }
        // Only walk up from non-interactive child labels/icons inside buttons/links/tabs.
        if depth < 3
            && matches!(ct, 50020 | 50006 | 50026 | 50033)
            && let Some(ref w) = walker
            && let Some(parent) = unsafe { walker_parent(w, &el) }
        {
            el = parent;
        } else {
            break;
        }
    }
    Ok(false)
}

/// Focuses the UIA element at screen coordinates `(sx, sy)` without moving the
/// real mouse cursor. Returns whether `SetFocus` succeeded.
pub(crate) fn focus_at(sx: i32, sy: i32) -> bool {
    let Ok(_com) = ComGuard::enter() else { return false };
    let Ok(uia) = (unsafe { uia_create() }) else { return false };
    let Some(el) = (unsafe { uia_element_from_point(&uia, sx, sy) }) else { return false };
    unsafe { el_set_focus(&el) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_controls_by_id_label_and_near() {
        let snap = Snapshot {
            controls: vec![
                Control { id: 1, kind: "button", name: "Edit".into(), value: String::new(), x: 200, y: 100, enabled: true, focused: false, offscreen: false },
                Control { id: 2, kind: "button", name: "Edit".into(), value: String::new(), x: 200, y: 200, enabled: true, focused: false, offscreen: false },
                Control { id: 3, kind: "edit", name: "Search".into(), value: "oak".into(), x: 100, y: 40, enabled: true, focused: true, offscreen: false },
            ],
            texts: vec![
                TextItem { text: "Ana Lee".into(), x: 60, y: 100 },
                TextItem { text: "Theo Patel".into(), x: 60, y: 200 },
            ],
            truncated: false,
        };
        assert_eq!(snap.find("3", None).unwrap().name, "Search");
        assert_eq!(snap.find("[1]", None).unwrap().y, 100);
        assert_eq!(snap.find("Search", None).unwrap().id, 3);
        assert!(snap.find("Edit", None).is_err());
        assert_eq!(snap.find("Edit", Some("Theo Patel")).unwrap().id, 2);
        assert_eq!(snap.find("Edit", Some("Ana")).unwrap().id, 1);
        let fmt = snap.format();
        assert!(fmt.contains("[3] edit \"Search\" value=\"oak\" focused (100,40)"), "{fmt}");
    }

    #[test]
    fn live_monitors_and_uia_inspect_do_not_crash() {
        let mons = crate::winctl::monitors();
        assert!(!mons.is_empty(), "expected at least one display monitor");
        let m = &mons[0];
        assert!(m.width > 0 && m.height > 0);
        let snap = inspect_desktop(m.x, m.y, m.width, m.height).expect("UIA inspect_desktop failed");
        let _ = snap.format();
    }

    #[test]
    fn live_element_from_point_does_not_crash() {
        let _com = ComGuard::enter().expect("COM init");
        let uia = unsafe { uia_create().expect("uia_create") };
        // Querying the center of the primary monitor should return an element (or None) cleanly.
        let mons = crate::winctl::monitors();
        let m = &mons[0];
        let el = unsafe { uia_element_from_point(&uia, m.x + m.width / 2, m.y + m.height / 2) };
        if let Some(el) = el {
            let ct = unsafe { el_current_control_type(&el) };
            assert!(ct >= 0);
        }
    }
}
