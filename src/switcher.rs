//! The hold-⌘ / tap-Tab state machine.
//!
//! ⌘Tab starts switching (⌘⇧Tab starts from the other end), further Tabs move
//! the selection, releasing ⌘ commits and Esc cancels. Swallowing the ⌘Tab
//! key-down is what keeps macOS's own switcher from appearing — we take over
//! ⌘Tab even with zero windows, showing an empty "No windows" panel.
//!
//! The panel only appears after [`SHOW_DELAY`]: a quick tap commits before
//! then, switching instantly with no UI flash.

use std::time::Duration;

use crate::native::{KeyEvent, KeyKind, flags};
use crate::windows::Window;

/// How long ⌘ must stay held before the picker appears.
pub const SHOW_DELAY: Duration = Duration::from_millis(200);

const KVK_TAB: u16 = 0x30;
const KVK_ESCAPE: u16 = 0x35;

/// The side effects the switcher needs; implemented over `native` in main.rs
/// and by a recorder in tests.
pub trait Platform {
    /// Switchable windows (current Space and display), front to back — z-order
    /// is a good most-recently-used proxy.
    fn windows(&mut self) -> Vec<Window>;
    /// Resolves window titles (slow-ish: AX calls into each app).
    fn fill_titles(&mut self, windows: &mut [Window]);
    fn show_panel(&mut self, windows: &[Window], selected: Option<usize>);
    fn select_panel(&mut self, selected: Option<usize>);
    fn hide_panel(&mut self);
    /// Focuses `window`. Must not block the event tap.
    fn raise(&mut self, window: &Window);
    /// Arranges for [`Switcher::show_timer_fired`] to be called with
    /// `generation` after `delay`.
    fn schedule_show(&mut self, delay: Duration, generation: u64);
}

#[derive(Debug, Default)]
pub struct Switcher {
    active: Option<Active>,
    /// Bumped per switch so a stale show timer from an earlier switch is ignored.
    generation: u64,
}

#[derive(Debug)]
struct Active {
    windows: Vec<Window>,
    /// `None` only when there are no windows.
    selected: Option<usize>,
    panel_visible: bool,
}

impl Switcher {
    /// Handles a key event from the tap. Returns true to swallow it.
    pub fn handle_key(&mut self, event: &KeyEvent, platform: &mut impl Platform) -> bool {
        let cmd = event.flags & flags::COMMAND != 0;
        let shift = event.flags & flags::SHIFT != 0;
        match event.kind {
            KeyKind::Down if event.keycode == KVK_TAB && cmd => {
                if self.active.is_some() {
                    self.advance(shift, platform);
                } else {
                    self.begin(shift, platform);
                }
                true
            }
            KeyKind::Down if event.keycode == KVK_ESCAPE && self.active.is_some() => {
                self.end(platform);
                true
            }
            // Swallow the key-ups whose key-downs we consumed, so they don't
            // leak to the frontmost app.
            KeyKind::Up => self.active.is_some() && (event.keycode == KVK_TAB || event.keycode == KVK_ESCAPE),
            KeyKind::FlagsChanged if self.active.is_some() && !cmd => {
                if let Some(chosen) = self.end(platform) {
                    platform.raise(&chosen);
                }
                false
            }
            _ => false,
        }
    }

    /// The show timer for switch `generation` fired: show the picker if that
    /// switch is still in progress.
    pub fn show_timer_fired(&mut self, generation: u64, platform: &mut impl Platform) {
        if generation != self.generation {
            return;
        }
        let Some(active) = self.active.as_mut().filter(|a| !a.panel_visible) else {
            return;
        };
        // Titles only now: a quick tap commits before this and never pays for
        // the AX round-trips.
        platform.fill_titles(&mut active.windows);
        platform.show_panel(&active.windows, active.selected);
        active.panel_visible = true;
    }

    fn begin(&mut self, backward: bool, platform: &mut impl Platform) {
        let windows = platform.windows();
        // Start on the previous window, so a single tap switches back.
        let selected = match windows.len() {
            0 => None,
            n if backward => Some(n - 1),
            n => Some(1.min(n - 1)),
        };
        self.active = Some(Active {
            windows,
            selected,
            panel_visible: false,
        });
        self.generation += 1;
        platform.schedule_show(SHOW_DELAY, self.generation);
    }

    fn advance(&mut self, backward: bool, platform: &mut impl Platform) {
        let Some(active) = self.active.as_mut() else { return };
        let (n, Some(i)) = (active.windows.len(), active.selected) else {
            return;
        };
        let next = if backward { (i + n - 1) % n } else { (i + 1) % n };
        active.selected = Some(next);
        // Before the panel is up, it will show the current selection anyway.
        if active.panel_visible {
            platform.select_panel(active.selected);
        }
    }

    /// Stops switching, returning the selected window.
    fn end(&mut self, platform: &mut impl Platform) -> Option<Window> {
        let mut active = self.active.take()?;
        if active.panel_visible {
            platform.hide_panel();
        }
        let i = active.selected?;
        Some(active.windows.swap_remove(i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Recorder {
        windows: Vec<Window>,
        log: Vec<String>,
    }

    impl Platform for Recorder {
        fn windows(&mut self) -> Vec<Window> {
            self.windows.clone()
        }
        fn fill_titles(&mut self, windows: &mut [Window]) {
            for w in windows {
                w.title = format!("title {}", w.id);
            }
        }
        fn show_panel(&mut self, windows: &[Window], selected: Option<usize>) {
            let titles: Vec<_> = windows.iter().map(|w| w.title.as_str()).collect();
            self.log.push(format!("show {titles:?} {selected:?}"));
        }
        fn select_panel(&mut self, selected: Option<usize>) {
            self.log.push(format!("select {selected:?}"));
        }
        fn hide_panel(&mut self) {
            self.log.push("hide".into());
        }
        fn raise(&mut self, window: &Window) {
            self.log.push(format!("raise {}", window.id));
        }
        fn schedule_show(&mut self, _delay: Duration, generation: u64) {
            self.log.push(format!("schedule {generation}"));
        }
    }

    fn recorder(n: u32) -> Recorder {
        let windows = (1..=n)
            .map(|id| Window {
                id,
                pid: 1,
                app_name: "App".into(),
                title: String::new(),
            })
            .collect();
        Recorder {
            windows,
            log: Vec::new(),
        }
    }

    fn key(kind: KeyKind, keycode: u16, flags: u64) -> KeyEvent {
        KeyEvent {
            kind,
            keycode,
            flags,
            autorepeat: false,
        }
    }

    const CMD: u64 = flags::COMMAND;
    const CMD_SHIFT: u64 = flags::COMMAND | flags::SHIFT;

    fn tab(s: &mut Switcher, p: &mut Recorder, flags: u64) -> bool {
        s.handle_key(&key(KeyKind::Down, KVK_TAB, flags), p)
    }

    fn release_cmd(s: &mut Switcher, p: &mut Recorder) -> bool {
        s.handle_key(&key(KeyKind::FlagsChanged, 0, 0), p)
    }

    #[test]
    fn quick_tap_switches_to_previous_window_without_panel() {
        let (mut s, mut p) = (Switcher::default(), recorder(3));
        assert!(tab(&mut s, &mut p, CMD));
        assert!(!release_cmd(&mut s, &mut p));
        // The show timer firing late must do nothing.
        s.show_timer_fired(1, &mut p);
        assert_eq!(p.log, ["schedule 1", "raise 2"]);
    }

    #[test]
    fn hold_shows_panel_then_cycles_and_commits() {
        let (mut s, mut p) = (Switcher::default(), recorder(3));
        tab(&mut s, &mut p, CMD);
        s.show_timer_fired(1, &mut p);
        tab(&mut s, &mut p, CMD); // 1 → 2
        tab(&mut s, &mut p, CMD); // wraps → 0
        tab(&mut s, &mut p, CMD_SHIFT); // back → 2
        release_cmd(&mut s, &mut p);
        assert_eq!(
            p.log,
            [
                "schedule 1",
                r#"show ["title 1", "title 2", "title 3"] Some(1)"#,
                "select Some(2)",
                "select Some(0)",
                "select Some(2)",
                "hide",
                "raise 3",
            ]
        );
    }

    #[test]
    fn shift_starts_from_last_window() {
        let (mut s, mut p) = (Switcher::default(), recorder(4));
        tab(&mut s, &mut p, CMD_SHIFT);
        release_cmd(&mut s, &mut p);
        assert_eq!(p.log.last().unwrap(), "raise 4");
    }

    #[test]
    fn escape_cancels() {
        let (mut s, mut p) = (Switcher::default(), recorder(3));
        tab(&mut s, &mut p, CMD);
        s.show_timer_fired(1, &mut p);
        assert!(s.handle_key(&key(KeyKind::Down, KVK_ESCAPE, CMD), &mut p));
        release_cmd(&mut s, &mut p);
        assert_eq!(
            p.log,
            [
                "schedule 1",
                r#"show ["title 1", "title 2", "title 3"] Some(1)"#,
                "hide"
            ]
        );
    }

    #[test]
    fn zero_and_one_windows() {
        let (mut s, mut p) = (Switcher::default(), recorder(0));
        assert!(tab(&mut s, &mut p, CMD), "⌘Tab is taken over even with no windows");
        s.show_timer_fired(1, &mut p);
        tab(&mut s, &mut p, CMD);
        release_cmd(&mut s, &mut p);
        assert_eq!(p.log, ["schedule 1", "show [] None", "hide"]);

        let (mut s, mut p) = (Switcher::default(), recorder(1));
        tab(&mut s, &mut p, CMD);
        release_cmd(&mut s, &mut p);
        assert_eq!(p.log, ["schedule 1", "raise 1"]);
    }

    #[test]
    fn stale_show_timer_is_ignored() {
        let (mut s, mut p) = (Switcher::default(), recorder(2));
        tab(&mut s, &mut p, CMD);
        release_cmd(&mut s, &mut p);
        tab(&mut s, &mut p, CMD);
        s.show_timer_fired(1, &mut p); // from the first switch
        assert!(!p.log.iter().any(|l| l.starts_with("show")));
        s.show_timer_fired(2, &mut p);
        assert!(p.log.last().unwrap().starts_with("show"));
    }

    #[test]
    fn passes_unrelated_keys_and_swallows_matching_key_ups() {
        let (mut s, mut p) = (Switcher::default(), recorder(2));
        assert!(!tab(&mut s, &mut p, 0), "Tab without ⌘ passes through");
        assert!(!s.handle_key(&key(KeyKind::Down, KVK_ESCAPE, 0), &mut p));
        assert!(!s.handle_key(&key(KeyKind::Up, KVK_TAB, CMD), &mut p));
        tab(&mut s, &mut p, CMD);
        assert!(s.handle_key(&key(KeyKind::Up, KVK_TAB, CMD), &mut p));
        assert!(!s.handle_key(&key(KeyKind::Up, 0x00, CMD), &mut p));
        assert!(
            !s.handle_key(&key(KeyKind::FlagsChanged, 0, CMD_SHIFT), &mut p),
            "still holding ⌘"
        );
        assert!(p.log.iter().all(|l| !l.starts_with("raise")));
    }
}
