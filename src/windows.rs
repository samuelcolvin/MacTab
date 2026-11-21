//! Which windows the switcher offers, and how they're labelled.
//!
//! `native::list_windows` returns every on-screen window (on-screen == the
//! current Space, via public API only); this module keeps the real app windows
//! on the current display — the display under the mouse cursor.

use std::collections::BTreeMap;

/// Windows narrower or shorter than this are status-item popovers, 1px helpers, etc.
const MIN_SIZE: f64 = 60.0;
/// Windows at or below this alpha are invisible helper/overlay surfaces.
const MIN_ALPHA: f64 = 0.01;

/// One entry from `CGWindowListCopyWindowInfo`, as reported by the ObjC side.
#[derive(Debug, Clone, PartialEq)]
pub struct RawWindow {
    pub id: u32,
    pub pid: i32,
    pub layer: i32,
    pub alpha: f64,
    pub width: f64,
    pub height: f64,
    /// Display the window is on; 0 = none.
    pub display: u32,
    pub app_name: String,
    pub title: String,
}

/// A switchable window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub id: u32,
    pub pid: i32,
    pub app_name: String,
    /// Empty until filled in (see [`titles_needed`]).
    pub title: String,
}

impl Window {
    /// The label shown in the panel: "App — Title", or just the app name.
    pub fn display_title(&self) -> String {
        if !self.title.is_empty() && self.title != self.app_name {
            format!("{} — {}", self.app_name, self.title)
        } else if self.app_name.is_empty() {
            "Untitled".to_owned()
        } else {
            self.app_name.clone()
        }
    }
}

/// Keeps real app windows, front to back: layer 0 (menubar, dock, shadows,
/// tooltips etc. live on other layers), visible, not tiny, not ours — and, when
/// the cursor's display is known, only those on it. Following the cursor
/// rather than focus means an empty display doesn't surface another display's
/// windows.
pub fn switchable(raw: Vec<RawWindow>, self_pid: i32, cursor_display: Option<u32>) -> Vec<Window> {
    raw.into_iter()
        .filter(|w| {
            w.layer == 0
                && w.alpha > MIN_ALPHA
                && w.pid != self_pid
                && w.width >= MIN_SIZE
                && w.height >= MIN_SIZE
                && cursor_display.is_none_or(|d| w.display == d)
        })
        .map(|w| Window {
            id: w.id,
            pid: w.pid,
            app_name: w.app_name,
            title: w.title,
        })
        .collect()
}

/// Window ids without a title, grouped by owning pid — so titles can be looked
/// up via Accessibility with one AX app query per app. `kCGWindowName` is empty
/// without Screen Recording permission, which we don't request.
pub fn titles_needed(windows: &[Window]) -> BTreeMap<i32, Vec<u32>> {
    let mut by_pid: BTreeMap<i32, Vec<u32>> = BTreeMap::new();
    for w in windows.iter().filter(|w| w.title.is_empty()) {
        by_pid.entry(w.pid).or_default().push(w.id);
    }
    by_pid
}

/// Applies looked-up `(window id, title)` pairs.
pub fn apply_titles(windows: &mut [Window], titles: &[(u32, String)]) {
    for (id, title) in titles {
        if let Some(w) = windows.iter_mut().find(|w| w.id == *id) {
            w.title.clone_from(title);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(id: u32) -> RawWindow {
        RawWindow {
            id,
            pid: 100,
            layer: 0,
            alpha: 1.0,
            width: 800.0,
            height: 600.0,
            display: 1,
            app_name: "Safari".into(),
            title: String::new(),
        }
    }

    fn ids(windows: &[Window]) -> Vec<u32> {
        windows.iter().map(|w| w.id).collect()
    }

    #[test]
    fn filters_non_windows() {
        let windows = vec![
            raw(1),
            RawWindow { layer: 25, ..raw(2) },
            RawWindow { alpha: 0.0, ..raw(3) },
            RawWindow { pid: 42, ..raw(4) },
            RawWindow { width: 30.0, ..raw(5) },
            RawWindow { height: 59.0, ..raw(6) },
            raw(7),
        ];
        assert_eq!(ids(&switchable(windows, 42, None)), vec![1, 7]);
    }

    #[test]
    fn filters_to_cursor_display() {
        let windows = vec![
            raw(1),
            RawWindow { display: 2, ..raw(2) },
            RawWindow { display: 0, ..raw(3) },
        ];
        assert_eq!(ids(&switchable(windows.clone(), 0, Some(2))), vec![2]);
        assert_eq!(ids(&switchable(windows, 0, None)), vec![1, 2, 3]);
    }

    #[test]
    fn display_title() {
        let w = |app: &str, title: &str| Window {
            id: 1,
            pid: 1,
            app_name: app.into(),
            title: title.into(),
        };
        assert_eq!(w("Safari", "Inbox").display_title(), "Safari — Inbox");
        assert_eq!(w("Safari", "").display_title(), "Safari");
        assert_eq!(w("Finder", "Finder").display_title(), "Finder");
        assert_eq!(w("", "").display_title(), "Untitled");
    }

    #[test]
    fn titles_round_trip() {
        let mut windows = switchable(
            vec![
                raw(1),
                RawWindow {
                    title: "Has one".into(),
                    ..raw(2)
                },
                RawWindow { pid: 7, ..raw(3) },
            ],
            0,
            None,
        );
        let needed = titles_needed(&windows);
        assert_eq!(needed, BTreeMap::from([(7, vec![3]), (100, vec![1])]));
        apply_titles(&mut windows, &[(3, "Three".into()), (99, "unknown".into())]);
        assert_eq!(windows[2].title, "Three");
        assert_eq!(windows[1].title, "Has one");
    }
}
