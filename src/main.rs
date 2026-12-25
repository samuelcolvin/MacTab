//! MacTab: a minimal ⌘Tab window switcher for the current Space, plus a
//! config-driven keymap and three-finger middle click in Chrome.
//!
//! All decisions live in Rust; the Objective-C in `src/native/` only talks to
//! the OS (see `native.rs`). Every callback except `touch_frame` runs on the
//! main thread, where the app state lives in a thread-local.

mod config;
mod hotkeys;
mod keymap;
mod middle_click;
mod native;
mod switcher;
mod windows;

use std::cell::RefCell;
use std::ffi::c_char;
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::Ordering;
use std::time::Duration;

use hotkeys::{Action, Registry};
use keymap::{Binding, Keymap};
use middle_click::{MouseRemap, SHARED};
use native::{MouseAction, MouseKind};
use switcher::{Platform, Switcher};
use windows::Window;

macro_rules! log {
    ($($arg:tt)*) => { native::log(&format!($($arg)*)) };
}

/// How often to re-check Accessibility trust until it's granted.
const TRUST_POLL: Duration = Duration::from_secs(1);

/// How often to check whether ⌘ was released. Hotkeys only report their own
/// key, so this runs while switching (and only then).
const COMMAND_POLL: Duration = Duration::from_millis(10);

#[derive(Default)]
struct App {
    switcher: Switcher,
    keymap: Keymap,
    mouse: MouseRemap,
    hotkeys: Registry,
    /// Frontmost app (bundle id, name).
    frontmost: Option<(String, String)>,
    mouse_tap: bool,
    /// Bumped on every Tab press and release, so a stale repeat timer is ignored.
    tab_press: u64,
    prompted_for_trust: bool,
    /// Accessibility was granted and we've taken over ⌘Tab.
    started: bool,
}

impl App {
    /// Registers the hotkeys that apply now. Call after anything that affects
    /// them changes: config, frontmost app, trust, or switching state.
    fn sync_hotkeys(&mut self) {
        let wanted = hotkeys::wanted(
            &self.keymap,
            self.frontmost.as_ref(),
            self.started,
            self.switcher.is_active(),
        );
        self.hotkeys.sync(
            wanted,
            |c| {
                if !native::hotkey_register(c.id(), c.keycode, c.modifiers) {
                    log!(
                        "[Hotkeys] Couldn't register keycode {} (modifiers {:#x})",
                        c.keycode,
                        c.modifiers
                    );
                }
            },
            |c| native::hotkey_unregister(c.id()),
        );
    }

    /// Holds the mouse tap only while a target app (Chrome) is frontmost.
    fn sync_mouse_tap(&mut self) {
        let wanted = self.started
            && self
                .frontmost
                .as_ref()
                .is_some_and(|(bundle_id, _)| middle_click::is_target_app(bundle_id));
        if wanted == self.mouse_tap {
            return;
        }
        if wanted {
            self.mouse_tap = native::mouse_tap_start();
            if !self.mouse_tap {
                log!("[MiddleClick] Failed to create mouse event tap");
            }
        } else {
            native::mouse_tap_stop();
            self.mouse_tap = false;
            // We won't see the mouse-up of a click still in progress.
            self.mouse = MouseRemap::default();
        }
        if debug() {
            log!("[MiddleClick] mouse tap active: {}", self.mouse_tap);
        }
    }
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
    with_app(|app| app.frontmost = native::frontmost_app());
    reload_config();
    start_when_trusted();
}

/// Takes over ⌘Tab, and allows the mouse tap, only once the process is
/// Accessibility-trusted. Raising windows needs that, so until then macOS's own
/// ⌘Tab stays. And an *active* tap made by a trusted process is authorized by
/// Accessibility alone, so macOS does NOT also prompt for Input Monitoring —
/// creating it any earlier brings back that second permission dialog.
fn start_when_trusted() {
    with_app(|app| {
        if app.started {
            return;
        }
        if native::ax_trusted(false) {
            app.started = true;
            start(app);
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

fn start(app: &mut App) {
    native::native_switcher_disable();
    app.sync_hotkeys();
    log!("[Switcher] Took over ⌘Tab. Hold ⌘ and tap Tab.");
    match native::multitouch_start() {
        Some(n) => log!("[MiddleClick] Listening on {n} multitouch device(s)"),
        None => log!("[MiddleClick] Couldn't load MultitouchSupport.framework"),
    }
    app.sync_mouse_tap();
}

extern "C" fn app_activated(bundle_id: *const c_char, name: *const c_char) {
    // SAFETY: ObjC passes strings valid for the duration of the call.
    let app_id = unsafe { (native::string_from(bundle_id), native::string_from(name)) };
    with_app(|app| {
        app.frontmost = Some(app_id);
        app.sync_hotkeys();
        app.sync_mouse_tap();
        if app.started {
            // Another MacTab quitting (e.g. a dev build) turns it back on.
            native::native_switcher_disable();
        }
    });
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
            app.sync_hotkeys();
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
    // Open with whatever app handles .toml; if nothing does, `open` fails and
    // we fall back to the default text editor (-t). Off the main thread, as
    // `open` waits on Launch Services.
    std::thread::spawn(move || {
        let open = |args: &[&std::ffi::OsStr]| Command::new("/usr/bin/open").args(args).status();
        let result = match open(&[path.as_os_str()]) {
            Ok(status) if status.success() => Ok(status),
            _ => open(&["-t".as_ref(), path.as_os_str()]),
        };
        match result {
            Ok(status) if status.success() => {}
            Ok(status) => log!("[Keymap] Couldn't open {}: open exited with {status}", path.display()),
            Err(e) => log!("[Keymap] Couldn't open {}: {e}", path.display()),
        }
    });
}

// ---- keyboard -------------------------------------------------------------------

extern "C" fn hotkey(id: u32, pressed: bool) {
    with_app(|app| match app.hotkeys.action(id) {
        Some(Action::Run(index)) if pressed => {
            if let Some(binding) = app.keymap.get(index) {
                keymap::run(binding, native::log);
            }
        }
        Some(Action::Switch { backward }) => {
            app.tab_press += 1;
            if !pressed {
                return;
            }
            let starting = !app.switcher.is_active();
            app.switcher.tab(backward, &mut NativePlatform);
            if starting {
                app.sync_hotkeys(); // adds Esc
                native::after(Duration::ZERO, poll_command);
            }
            // Hotkeys don't auto-repeat, so holding Tab is up to us.
            if let Some((delay, interval)) = native::key_repeat() {
                let press = app.tab_press;
                native::after(delay, move || repeat_tab(press, backward, interval));
            }
        }
        Some(Action::Cancel) if pressed => {
            app.switcher.cancel(&mut NativePlatform);
            app.sync_hotkeys();
        }
        _ => {}
    });
}

/// Commits the switch once ⌘ is up; reschedules itself until switching ends.
fn poll_command() {
    with_app(|app| {
        if !app.switcher.is_active() {
            return;
        }
        if native::command_down() {
            native::after(COMMAND_POLL, poll_command);
        } else {
            app.switcher.commit(&mut NativePlatform);
            app.sync_hotkeys();
        }
    });
}

/// Moves the selection again while Tab press number `press` is still held.
fn repeat_tab(press: u64, backward: bool, interval: Duration) {
    with_app(|app| {
        if app.tab_press == press && app.switcher.is_active() {
            app.switcher.tab(backward, &mut NativePlatform);
            native::after(interval, move || repeat_tab(press, backward, interval));
        }
    });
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
        // Raising makes synchronous AX calls into the target app. Defer it so
        // the hotkey and panel are dealt with first, and because activating an
        // app can call back into us while the app state is borrowed.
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
    hotkey,
    app_activated,
    mouse_event,
    touch_frame,
    touch_reset,
    reload_config: reload_config_cb,
    open_config,
};

fn main() {
    native::run(&CALLBACKS);
}
