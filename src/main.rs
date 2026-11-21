//! MacTab: a minimal ⌘Tab window switcher for the current Space, plus a
//! config-driven keymap and three-finger middle click in Chrome.
//!
//! All decisions live in Rust; the Objective-C in `src/native/` only talks to
//! the OS (see `native.rs`). Every callback except `touch_frame` runs on the
//! main thread, where the app state lives in a thread-local.

mod config;
mod keymap;
mod middle_click;
mod native;
mod switcher;
mod windows;

use std::cell::RefCell;
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::Ordering;
use std::time::Duration;

use keymap::{Binding, KeyOutcome, Keymap};
use middle_click::{MouseRemap, SHARED};
use native::{KeyEvent, MouseAction, MouseKind};
use switcher::{Platform, Switcher};
use windows::Window;

macro_rules! log {
    ($($arg:tt)*) => { native::log(&format!($($arg)*)) };
}

/// How often to re-check Accessibility trust until it's granted.
const TRUST_POLL: Duration = Duration::from_secs(1);

#[derive(Default)]
struct App {
    switcher: Switcher,
    keymap: Keymap,
    mouse: MouseRemap,
    prompted_for_trust: bool,
    started: bool,
}

thread_local! {
    static APP: RefCell<App> = RefCell::default();
}

/// Runs `f` with the app state. Callbacks never re-enter (the ObjC calls made
/// while it's borrowed don't call back synchronously), but if one ever did,
/// we'd rather skip it than panic inside an event tap.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|app| {
        if let Ok(mut app) = app.try_borrow_mut() {
            Some(f(&mut app))
        } else {
            log!("[MacTab] re-entrant callback skipped");
            None
        }
    })
}

fn debug() -> bool {
    static DEBUG: OnceLock<bool> = OnceLock::new();
    *DEBUG.get_or_init(|| std::env::var_os("MACTAB_DEBUG").is_some())
}

// ---- startup ------------------------------------------------------------------

extern "C" fn did_finish_launching() {
    reload_config();
    start_when_trusted();
}

/// Creates the event taps only once the process is already Accessibility-
/// trusted. An *active* tap made by a trusted process is authorized by
/// Accessibility alone, so macOS does NOT also prompt for Input Monitoring —
/// creating taps any earlier brings back that second permission dialog.
fn start_when_trusted() {
    with_app(|app| {
        if app.started {
            return;
        }
        if native::ax_trusted(false) {
            app.started = true;
            start_taps();
            return;
        }
        // Show the one Accessibility prompt (once), then poll until granted.
        // The app lives in the menu bar meanwhile; no relaunch is needed.
        if !app.prompted_for_trust {
            app.prompted_for_trust = true;
            native::ax_trusted(true);
        }
        native::after(TRUST_POLL, start_when_trusted);
    });
}

fn start_taps() {
    if native::key_tap_start() {
        log!("[Switcher] Event tap installed. Hold ⌘ and tap Tab.");
    } else {
        log!("[Switcher] Failed to create keyboard event tap — is Accessibility permission granted?");
    }
    match native::multitouch_start() {
        Some(n) => log!("[MiddleClick] Listening on {n} multitouch device(s)"),
        None => log!("[MiddleClick] Couldn't load MultitouchSupport.framework"),
    }
    if native::mouse_tap_start() {
        log!("[MiddleClick] Mouse event tap installed. Three-finger click/tap in Chrome = middle click.");
    } else {
        log!("[MiddleClick] Failed to create mouse event tap");
    }
}

// ---- config ---------------------------------------------------------------------

extern "C" fn reload_config_cb() {
    reload_config();
}

fn reload_config() {
    let path = config::path();
    let (bindings, error) = match config::load(&path) {
        Ok(None) => {
            log!("[Keymap] No config at {} — no key bindings.", path.display());
            (Some(Vec::new()), None)
        }
        Ok(Some(config)) => {
            let mut problems = Vec::new();
            let mut bindings = Vec::new();
            for (i, entry) in config.keymap.iter().enumerate() {
                match Binding::from_entry(entry) {
                    Ok(b) => bindings.push(b),
                    Err(e) => problems.push(format!("keymap #{}: {e}", i + 1)),
                }
            }
            (Some(bindings), (!problems.is_empty()).then(|| problems.join("; ")))
        }
        // Keep the previous bindings so a typo mid-edit doesn't drop them all.
        Err(e) => (None, Some(format!("{e} (keeping previous bindings)"))),
    };

    with_app(|app| {
        if let Some(bindings) = bindings {
            for b in &bindings {
                let mut except: Vec<_> = b.exclude_apps.iter().map(String::as_str).collect();
                except.sort_unstable();
                let except = if except.is_empty() {
                    String::new()
                } else {
                    format!(" (except in {})", except.join(", "))
                };
                log!("[Keymap] {} → {}{except}", b.spec, b.command);
            }
            log!("[Keymap] Loaded {} binding(s) from {}", bindings.len(), path.display());
            app.keymap.set_bindings(bindings);
        }
        if let Some(e) = &error {
            log!("[Keymap] {}: {e}", path.display());
        }
        let title = match &error {
            Some(e) => format!("Config error: {e}"),
            None => format!("Key bindings: {}", app.keymap.len()),
        };
        native::tray_set_keymap_status(&title, &path.to_string_lossy());
    });
}

extern "C" fn open_config() {
    let path = config::path();
    if let Err(e) = config::create_example_if_missing(&path) {
        log!("[Keymap] Couldn't write example config to {}: {e}", path.display());
    }
    // -t: open in the default text editor rather than whatever claims .toml.
    if let Err(e) = Command::new("/usr/bin/open")
        .arg("-t")
        .arg(&path)
        .spawn()
        .and_then(|mut c| c.wait())
    {
        log!("[Keymap] Couldn't open {}: {e}", path.display());
    }
}

// ---- keyboard -------------------------------------------------------------------

extern "C" fn key_event(event: *const KeyEvent) -> bool {
    // SAFETY: the ObjC tap passes a valid event for the duration of the call.
    let event = unsafe { &*event };
    with_app(|app| {
        // The keymap goes first, so a binding wins over ⌘Tab handling.
        match app.keymap.handle_key(event, native::frontmost_app) {
            KeyOutcome::Run(binding) => {
                keymap::run(binding, native::log);
                return true;
            }
            KeyOutcome::Swallow => return true,
            KeyOutcome::Pass => {}
        }
        app.switcher.handle_key(event, &mut NativePlatform)
    })
    .unwrap_or(false)
}

/// The switcher's side effects, over the ObjC layer.
struct NativePlatform;

impl Platform for NativePlatform {
    fn windows(&mut self) -> Vec<Window> {
        let self_pid = i32::try_from(std::process::id()).unwrap_or(-1);
        windows::switchable(native::list_windows(), self_pid, native::cursor_display())
    }

    fn fill_titles(&mut self, windows: &mut [Window]) {
        for (pid, ids) in windows::titles_needed(windows) {
            let titles = native::window_titles(pid, &ids);
            windows::apply_titles(windows, &titles);
        }
    }

    fn show_panel(&mut self, windows: &[Window], selected: Option<usize>) {
        let titles: Vec<String> = windows.iter().map(Window::display_title).collect();
        let rows: Vec<(i32, &str)> = windows.iter().zip(&titles).map(|(w, t)| (w.pid, t.as_str())).collect();
        native::panel_show(&rows, selected);
    }

    fn select_panel(&mut self, selected: Option<usize>) {
        native::panel_select(selected);
    }

    fn hide_panel(&mut self) {
        native::panel_hide();
    }

    fn raise(&mut self, window: &Window) {
        // Raising makes synchronous AX calls into the target app. Defer it off
        // the event-tap callback: a beachballed target must not stall keyboard
        // input in every app until the system disables the tap.
        let (pid, id) = (window.pid, window.id);
        native::after(Duration::ZERO, move || native::raise_window(pid, id));
    }

    fn schedule_show(&mut self, delay: Duration, generation: u64) {
        native::after(delay, move || {
            with_app(|app| app.switcher.show_timer_fired(generation, &mut NativePlatform));
        });
    }
}

// ---- mouse / multitouch ---------------------------------------------------------

fn target_app_frontmost() -> bool {
    native::frontmost_app().is_some_and(|(bundle_id, _)| middle_click::is_target_app(&bundle_id))
}

extern "C" fn mouse_event(kind: MouseKind) -> MouseAction {
    let fingers = SHARED.fingers_down.load(Ordering::SeqCst);
    let action = with_app(|app| app.mouse.handle(kind, fingers, target_app_frontmost)).unwrap_or(MouseAction::Pass);
    if debug() && kind == MouseKind::Down {
        log!("[MiddleClick] left down, fingers={fingers} -> {action:?}");
    }
    action
}

/// Background thread (MultitouchSupport's).
extern "C" fn touch_frame(fingers: i32, cx: f32, cy: f32, timestamp: f64) {
    let prev = SHARED.fingers_down.swap(fingers, Ordering::SeqCst);
    if prev != fingers && debug() {
        log!("[MiddleClick] fingers {prev} -> {fingers}");
    }
    let outcome = SHARED
        .gesture
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .frame(fingers, cx, cy, timestamp);
    if outcome.started {
        SHARED.clicked.store(false, Ordering::SeqCst);
    }
    let Some(ended) = outcome.ended else { return };
    if debug() && ended.peak == 3 {
        log!(
            "[MiddleClick] 3-finger touch ended: {:.0}ms moved={} -> tap={}",
            ended.secs * 1000.0,
            ended.moved,
            ended.is_tap
        );
    }
    if ended.is_tap {
        // Give the mouse tap a moment to see any real click from the same
        // touch, then decide on the main thread.
        native::after(middle_click::TAP_CLICK_GRACE, || {
            if SHARED.clicked.load(Ordering::SeqCst) || !target_app_frontmost() {
                return;
            }
            if debug() {
                log!("[MiddleClick] posting middle click for tap");
            }
            native::post_middle_click();
        });
    }
}

extern "C" fn touch_reset() {
    SHARED.fingers_down.store(0, Ordering::SeqCst);
    SHARED
        .gesture
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .reset();
}

static CALLBACKS: native::Callbacks = native::Callbacks {
    did_finish_launching,
    key_event,
    mouse_event,
    touch_frame,
    touch_reset,
    reload_config: reload_config_cb,
    open_config,
};

fn main() {
    native::run(&CALLBACKS);
}
