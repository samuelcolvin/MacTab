//! Bindings to the Objective-C in `src/native/` (declared in
//! `src/native/native.h` — keep the two in sync), plus safe wrappers.
//!
//! The ObjC side does OS interaction only and passes plain data across; every
//! decision is made in Rust.

use std::ffi::{CStr, CString, c_char, c_int, c_long, c_void};
use std::time::Duration;

use crate::windows::RawWindow;

/// `CGEventFlags` modifier masks.
pub mod flags {
    pub const SHIFT: u64 = 0x2_0000;
    pub const CONTROL: u64 = 0x4_0000;
    pub const ALTERNATE: u64 = 0x8_0000;
    pub const COMMAND: u64 = 0x10_0000;
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(test), expect(dead_code, reason = "constructed by the ObjC side"))]
/// A left-button event.
pub enum MouseKind {
    Down = 0,
    Dragged = 1,
    Up = 2,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Pass = 0,
    /// Rewrite as the equivalent middle-button event.
    ToMiddle = 1,
}

#[repr(C)]
pub struct Callbacks {
    pub did_finish_launching: extern "C" fn(),
    pub hotkey: extern "C" fn(id: u32, pressed: bool),
    pub app_activated: extern "C" fn(bundle_id: *const c_char, name: *const c_char),
    pub mouse_event: extern "C" fn(kind: MouseKind) -> MouseAction,
    pub touch_frame: extern "C" fn(fingers: c_int, cx: f32, cy: f32, timestamp: f64),
    pub touch_reset: extern "C" fn(),
    pub reload_config: extern "C" fn(),
    pub open_config: extern "C" fn(),
}

#[repr(C)]
struct NativeWindow {
    window_id: u32,
    pid: libc_pid,
    layer: c_int,
    alpha: f64,
    width: f64,
    height: f64,
    display: u32,
    app_name: *const c_char,
    title: *const c_char,
}

#[repr(C)]
struct PanelRow {
    pid: libc_pid,
    title: *const c_char,
}

#[expect(non_camel_case_types, reason = "mirrors the C typedef")]
type libc_pid = i32;

unsafe extern "C" {
    fn mactab_run(callbacks: *const Callbacks) -> !;
    fn mactab_log(message: *const c_char);
    fn mactab_ax_trusted(prompt: bool) -> bool;
    fn mactab_after(seconds: f64, f: extern "C" fn(*mut c_void), ctx: *mut c_void);
    fn mactab_frontmost_app(sink: extern "C" fn(*mut c_void, *const c_char, *const c_char), ctx: *mut c_void);
    fn mactab_tray_set_keymap_status(title: *const c_char, tooltip: *const c_char);
    fn mactab_hotkey_register(id: u32, keycode: u16, flags: u64) -> bool;
    fn mactab_hotkey_unregister(id: u32);
    fn mactab_command_down() -> bool;
    fn mactab_key_repeat(delay: *mut f64, interval: *mut f64);
    fn mactab_native_switcher_disable();
    fn mactab_mouse_tap_start() -> bool;
    fn mactab_mouse_tap_stop();
    fn mactab_post_middle_click();
    fn mactab_multitouch_start() -> c_int;
    fn mactab_list_windows(sink: extern "C" fn(*mut c_void, *const NativeWindow), ctx: *mut c_void);
    fn mactab_cursor_display() -> u32;
    fn mactab_window_titles(
        pid: libc_pid,
        ids: *const u32,
        count: usize,
        sink: extern "C" fn(*mut c_void, u32, *const c_char),
        ctx: *mut c_void,
    );
    fn mactab_raise_window(pid: libc_pid, window_id: u32);
    fn mactab_panel_show(rows: *const PanelRow, count: usize, selected: c_long);
    fn mactab_panel_select(selected: c_long);
    fn mactab_panel_hide();
}

/// Lossy copy of a borrowed C string (null → empty).
///
/// # Safety
/// `ptr` must be null or a valid NUL-terminated string for the call.
pub unsafe fn string_from(ptr: *const c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        // SAFETY: non-null and valid per this function's contract.
        unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
    }
}

/// A C string for passing to ObjC; interior NULs are dropped rather than failing.
fn c_string(s: &str) -> CString {
    CString::new(s.replace('\0', "")).expect("NULs removed")
}

/// Runs the AppKit app. Never returns. Must be called once, on the main thread.
pub fn run(callbacks: &'static Callbacks) -> ! {
    // SAFETY: `callbacks` lives forever; ObjC copies it before returning control.
    unsafe { mactab_run(callbacks) }
}

/// Logs via `NSLog`, so messages reach both the terminal and the unified log.
pub fn log(message: &str) {
    let message = c_string(message);
    // SAFETY: valid C string for the duration of the call.
    unsafe { mactab_log(message.as_ptr()) }
}

/// Whether we're Accessibility-trusted; `prompt` shows the system dialog.
pub fn ax_trusted(prompt: bool) -> bool {
    // SAFETY: no pointers involved.
    unsafe { mactab_ax_trusted(prompt) }
}

/// Runs `f` on the main thread after `delay`. Callable from any thread.
pub fn after(delay: Duration, f: impl FnOnce() + Send + 'static) {
    extern "C" fn trampoline(ctx: *mut c_void) {
        // SAFETY: `ctx` is the box leaked below, and the main queue calls this
        // exactly once.
        let f = unsafe { Box::from_raw(ctx.cast::<Box<dyn FnOnce() + Send>>()) };
        f();
    }
    let boxed: Box<Box<dyn FnOnce() + Send>> = Box::new(Box::new(f));
    // SAFETY: the trampoline takes ownership of the leaked box.
    unsafe { mactab_after(delay.as_secs_f64(), trampoline, Box::into_raw(boxed).cast()) }
}

/// The frontmost app as (bundle id, localized name), if any.
pub fn frontmost_app() -> Option<(String, String)> {
    extern "C" fn sink(ctx: *mut c_void, bundle_id: *const c_char, name: *const c_char) {
        // SAFETY: `ctx` is the `&mut Option` below; strings are valid for the call.
        unsafe { *ctx.cast::<Option<(String, String)>>() = Some((string_from(bundle_id), string_from(name))) }
    }
    let mut out: Option<(String, String)> = None;
    // SAFETY: `sink` only runs synchronously, while `out` is alive.
    unsafe { mactab_frontmost_app(sink, (&raw mut out).cast()) }
    out
}

pub fn tray_set_keymap_status(title: &str, tooltip: &str) {
    let (title, tooltip) = (c_string(title), c_string(tooltip));
    // SAFETY: valid C strings for the duration of the call.
    unsafe { mactab_tray_set_keymap_status(title.as_ptr(), tooltip.as_ptr()) }
}

/// Registers a global hotkey; presses arrive at `Callbacks::hotkey` with `id`.
pub fn hotkey_register(id: u32, keycode: u16, flags: u64) -> bool {
    // SAFETY: no pointers involved.
    unsafe { mactab_hotkey_register(id, keycode, flags) }
}

pub fn hotkey_unregister(id: u32) {
    // SAFETY: no pointers involved.
    unsafe { mactab_hotkey_unregister(id) }
}

/// Whether ⌘ is held right now.
pub fn command_down() -> bool {
    // SAFETY: no pointers involved.
    unsafe { mactab_command_down() }
}

/// The user's key-repeat (delay, interval), or `None` when repeat is off
/// (macOS then reports an enormous delay).
pub fn key_repeat() -> Option<(Duration, Duration)> {
    const MAX_SECS: f64 = 10.0;
    let (mut delay, mut interval) = (0.0, 0.0);
    // SAFETY: both pointers are valid for the call.
    unsafe { mactab_key_repeat(&raw mut delay, &raw mut interval) }
    let duration = |secs: f64| {
        (secs > 0.0 && secs < MAX_SECS)
            .then(|| Duration::try_from_secs_f64(secs).ok())
            .flatten()
    };
    Some((duration(delay)?, duration(interval)?))
}

/// Turns off macOS's own ⌘Tab until MacTab exits.
pub fn native_switcher_disable() {
    // SAFETY: no pointers involved.
    unsafe { mactab_native_switcher_disable() }
}

/// Creates the mouse tap. Only call once Accessibility-trusted.
pub fn mouse_tap_start() -> bool {
    // SAFETY: no pointers involved.
    unsafe { mactab_mouse_tap_start() }
}

pub fn mouse_tap_stop() {
    // SAFETY: no pointers involved.
    unsafe { mactab_mouse_tap_stop() }
}

pub fn post_middle_click() {
    // SAFETY: no pointers involved.
    unsafe { mactab_post_middle_click() }
}

/// Starts multitouch delivery. Number of devices, or `None` if the private
/// framework couldn't be loaded.
pub fn multitouch_start() -> Option<u32> {
    // SAFETY: no pointers involved.
    let n = unsafe { mactab_multitouch_start() };
    u32::try_from(n).ok()
}

/// All on-screen windows (the current Space), front to back, unfiltered.
pub fn list_windows() -> Vec<RawWindow> {
    extern "C" fn sink(ctx: *mut c_void, w: *const NativeWindow) {
        // SAFETY: `ctx` is the Vec below; `w` and its strings are valid for the call.
        unsafe {
            let w = &*w;
            (*ctx.cast::<Vec<RawWindow>>()).push(RawWindow {
                id: w.window_id,
                pid: w.pid,
                layer: w.layer,
                alpha: w.alpha,
                width: w.width,
                height: w.height,
                display: w.display,
                app_name: string_from(w.app_name),
                title: string_from(w.title),
            });
        }
    }
    let mut out: Vec<RawWindow> = Vec::new();
    // SAFETY: `sink` only runs synchronously, while `out` is alive.
    unsafe { mactab_list_windows(sink, (&raw mut out).cast()) }
    out
}

/// The display under the mouse cursor, if it can be determined.
pub fn cursor_display() -> Option<u32> {
    // SAFETY: no pointers involved.
    let d = unsafe { mactab_cursor_display() };
    (d != 0).then_some(d)
}

/// AX titles of `pid`'s windows among `ids`, as (window id, title).
pub fn window_titles(pid: i32, ids: &[u32]) -> Vec<(u32, String)> {
    extern "C" fn sink(ctx: *mut c_void, id: u32, title: *const c_char) {
        // SAFETY: `ctx` is the Vec below; `title` is valid for the call.
        unsafe { (*ctx.cast::<Vec<(u32, String)>>()).push((id, string_from(title))) }
    }
    let mut out: Vec<(u32, String)> = Vec::new();
    // SAFETY: `ids` is valid for `ids.len()`; `sink` only runs synchronously.
    unsafe { mactab_window_titles(pid, ids.as_ptr(), ids.len(), sink, (&raw mut out).cast()) }
    out
}

pub fn raise_window(pid: i32, window_id: u32) {
    // SAFETY: no pointers involved.
    unsafe { mactab_raise_window(pid, window_id) }
}

/// Shows the switcher panel with `(pid, title)` rows; `selected: None`
/// highlights nothing, and no rows shows "No windows".
pub fn panel_show(rows: &[(i32, &str)], selected: Option<usize>) {
    let titles: Vec<CString> = rows.iter().map(|(_, t)| c_string(t)).collect();
    let native: Vec<PanelRow> = rows
        .iter()
        .zip(&titles)
        .map(|((pid, _), title)| PanelRow {
            pid: *pid,
            title: title.as_ptr(),
        })
        .collect();
    // SAFETY: `native` and the strings it points to outlive the call.
    unsafe { mactab_panel_show(native.as_ptr(), native.len(), panel_index(selected)) }
}

pub fn panel_select(selected: Option<usize>) {
    // SAFETY: no pointers involved.
    unsafe { mactab_panel_select(panel_index(selected)) }
}

pub fn panel_hide() {
    // SAFETY: no pointers involved.
    unsafe { mactab_panel_hide() }
}

fn panel_index(selected: Option<usize>) -> c_long {
    selected.and_then(|i| c_long::try_from(i).ok()).unwrap_or(-1)
}
