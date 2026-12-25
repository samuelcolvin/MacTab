//! The hold-⌘ / tap-Tab state machine.
//!
//! ⌘Tab starts switching (⌘⇧Tab starts from the other end), further Tabs move
//! the selection, releasing ⌘ commits and Esc cancels. We take over ⌘Tab even
//! with zero windows, showing an empty "No windows" panel. Which keys trigger
//! this is decided in `hotkeys.rs`.
//!
//! The panel only appears after [`SHOW_DELAY`]: a quick tap commits before
//! then, switching instantly with no UI flash.

use std::time::Duration;

use crate::windows::Window;

/// How long ⌘ must stay held before the picker appears.
pub const SHOW_DELAY: Duration = Duration::from_millis(200);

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
    /// Focuses `window`. Must not block the main thread, which services input.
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
    /// ⌘Tab (`backward` for ⌘⇧Tab): starts switching, or moves the selection.
    pub fn tab(&mut self, backward: bool, platform: &mut impl Platform) {
        if self.active.is_some() {
            self.advance(backward, platform);
        } else {
            self.begin(backward, platform);
        }
    }

    /// Esc: stops switching without changing window.
    pub fn cancel(&mut self, platform: &mut impl Platform) {
        self.end(platform);
    }

    /// ⌘ was released: switches to the selected window.
    pub fn commit(&mut self, platform: &mut impl Platform) {
        if let Some(chosen) = self.end(platform) {
            platform.raise(&chosen);
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.is_some()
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

    #[test]
    fn quick_tap_switches_to_previous_window_without_panel() {
        let (mut s, mut p) = (Switcher::default(), recorder(3));
        s.tab(false, &mut p);
        s.commit(&mut p);
        // The show timer firing late must do nothing.
        s.show_timer_fired(1, &mut p);
        assert_eq!(p.log, ["schedule 1", "raise 2"]);
    }

    #[test]
    fn hold_shows_panel_then_cycles_and_commits() {
        let (mut s, mut p) = (Switcher::default(), recorder(3));
        s.tab(false, &mut p);
        s.show_timer_fired(1, &mut p);
        s.tab(false, &mut p); // 1 → 2
        s.tab(false, &mut p); // wraps → 0
        s.tab(true, &mut p); // back → 2
        s.commit(&mut p);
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
        s.tab(true, &mut p);
        s.commit(&mut p);
        assert_eq!(p.log.last().unwrap(), "raise 4");
    }

    #[test]
    fn escape_cancels() {
        let (mut s, mut p) = (Switcher::default(), recorder(3));
        s.tab(false, &mut p);
        s.show_timer_fired(1, &mut p);
        s.cancel(&mut p);
        s.commit(&mut p);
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
        s.tab(false, &mut p);
        s.show_timer_fired(1, &mut p);
        s.tab(false, &mut p);
        s.commit(&mut p);
        assert_eq!(p.log, ["schedule 1", "show [] None", "hide"]);

        let (mut s, mut p) = (Switcher::default(), recorder(1));
        s.tab(false, &mut p);
        s.commit(&mut p);
        assert_eq!(p.log, ["schedule 1", "raise 1"]);
    }

    #[test]
    fn stale_show_timer_is_ignored() {
        let (mut s, mut p) = (Switcher::default(), recorder(2));
        s.tab(false, &mut p);
        s.commit(&mut p);
        s.tab(false, &mut p);
        s.show_timer_fired(1, &mut p); // from the first switch
        assert!(!p.log.iter().any(|l| l.starts_with("show")));
        s.show_timer_fired(2, &mut p);
        assert!(p.log.last().unwrap().starts_with("show"));
    }

    #[test]
    fn commit_and_cancel_do_nothing_when_idle() {
        let (mut s, mut p) = (Switcher::default(), recorder(2));
        s.commit(&mut p);
        s.cancel(&mut p);
        assert!(!s.is_active());
        assert_eq!(p.log, Vec::<String>::new());
    }
}
