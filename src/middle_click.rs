//! Three-finger click / tap in Chrome → middle click (open link in a new tab,
//! close the tab under the cursor).
//!
//! Two inputs are combined:
//! - multitouch frames (finger count + centroid), on a background thread;
//! - the mouse tap, which sees every left click on the main thread, and exists
//!   only while Chrome is frontmost. If exactly three fingers are down, the
//!   click is rewritten in place as a middle click.
//!
//! With tap-to-click on, a three-finger *tap* generates no click event at all,
//! so taps are detected from the touch data and a middle click is posted.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

use crate::native::{MouseAction, MouseKind};

/// Bundle identifiers of the apps where the remapping applies.
const TARGET_APPS: &[&str] = &[
    "com.google.Chrome",
    "com.google.Chrome.beta",
    "com.google.Chrome.dev",
    "com.google.Chrome.canary",
];

const FINGERS: i32 = 3;
/// A tap must lift within this many seconds of the first touch...
const TAP_MAX_SECS: f64 = 0.3;
/// ...and the fingers' centroid must move less than this (fraction of the pad).
const TAP_MAX_MOVE: f32 = 0.04;
/// After a tap, wait this long for a real click from the same touch before
/// posting a middle click.
pub const TAP_CLICK_GRACE: Duration = Duration::from_millis(50);

pub fn is_target_app(bundle_id: &str) -> bool {
    TARGET_APPS.contains(&bundle_id)
}

/// One touch sequence: first finger down to last finger up.
#[derive(Debug, Default)]
pub struct Gesture {
    active: bool,
    start: f64,
    peak: i32,
    origin: Option<(f32, f32)>,
    moved: bool,
}

/// What a frame meant for the gesture.
#[derive(Debug, Default, PartialEq)]
pub struct FrameOutcome {
    /// A new touch sequence started.
    pub started: bool,
    /// The sequence ended (last finger lifted).
    pub ended: Option<Ended>,
}

#[derive(Debug, PartialEq)]
pub struct Ended {
    pub peak: i32,
    pub secs: f64,
    pub moved: bool,
    pub is_tap: bool,
}

impl Gesture {
    /// Feeds one multitouch frame: `fingers` down, with centroid `(cx, cy)`.
    pub fn frame(&mut self, fingers: i32, cx: f32, cy: f32, timestamp: f64) -> FrameOutcome {
        let mut out = FrameOutcome::default();
        if fingers > 0 && !self.active {
            *self = Self {
                active: true,
                start: timestamp,
                ..Self::default()
            };
            out.started = true;
        }
        self.peak = self.peak.max(fingers);

        if fingers == FINGERS {
            match self.origin {
                None => self.origin = Some((cx, cy)),
                Some((ox, oy)) if (cx - ox).hypot(cy - oy) > TAP_MAX_MOVE => self.moved = true,
                Some(_) => {}
            }
        }

        if fingers == 0 && self.active {
            self.active = false;
            let secs = timestamp - self.start;
            out.ended = Some(Ended {
                peak: self.peak,
                secs,
                moved: self.moved,
                is_tap: self.peak == FINGERS && self.origin.is_some() && !self.moved && secs <= TAP_MAX_SECS,
            });
        }
        out
    }

    pub const fn new() -> Self {
        Self {
            active: false,
            start: 0.0,
            peak: 0,
            origin: None,
            moved: false,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

/// State shared between the multitouch thread and the main thread.
pub struct Shared {
    /// Fingers currently on the trackpad.
    pub fingers_down: AtomicI32,
    /// Set by any real left click, so a three-finger *click* (already remapped
    /// by the mouse tap) isn't also reported as a tap.
    pub clicked: AtomicBool,
    pub gesture: Mutex<Gesture>,
}

pub static SHARED: Shared = Shared {
    fingers_down: AtomicI32::new(0),
    clicked: AtomicBool::new(false),
    gesture: Mutex::new(Gesture::new()),
};

/// Remaps left-button events while a three-finger click is in progress.
/// Main thread only.
#[derive(Debug, Default)]
pub struct MouseRemap {
    remapping: bool,
}

impl MouseRemap {
    /// `target_frontmost` is only called for a three-finger mouse-down.
    pub fn handle(&mut self, kind: MouseKind, fingers: i32, target_frontmost: impl FnOnce() -> bool) -> MouseAction {
        match kind {
            MouseKind::Down => {
                SHARED.clicked.store(true, Ordering::SeqCst);
                if fingers == FINGERS && target_frontmost() {
                    self.remapping = true;
                    MouseAction::ToMiddle
                } else {
                    MouseAction::Pass
                }
            }
            // Keep remapping until mouse-up even if a finger lifts mid-click.
            MouseKind::Dragged if self.remapping => MouseAction::ToMiddle,
            MouseKind::Up if self.remapping => {
                self.remapping = false;
                MouseAction::ToMiddle
            }
            _ => MouseAction::Pass,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_still_three_finger_touch_is_a_tap() {
        let mut g = Gesture::default();
        assert!(g.frame(1, 0.5, 0.5, 10.0).started);
        g.frame(3, 0.50, 0.50, 10.02);
        g.frame(3, 0.51, 0.50, 10.1);
        g.frame(2, 0.6, 0.6, 10.15);
        let ended = g.frame(0, 0.0, 0.0, 10.2).ended.unwrap();
        assert!(ended.is_tap, "{ended:?}");
        assert_eq!(ended.peak, 3);
    }

    #[test]
    fn slow_moved_or_wrong_count_is_not_a_tap() {
        let tap = |frames: &[(i32, f32, f64)]| {
            let mut g = Gesture::default();
            frames
                .iter()
                .find_map(|&(n, x, t)| g.frame(n, x, 0.5, t).ended)
                .unwrap()
                .is_tap
        };
        assert!(!tap(&[(3, 0.5, 0.0), (0, 0.0, 0.5)]), "too slow");
        assert!(!tap(&[(3, 0.5, 0.0), (3, 0.6, 0.1), (0, 0.0, 0.2)]), "moved");
        assert!(!tap(&[(3, 0.5, 0.0), (4, 0.5, 0.1), (0, 0.0, 0.2)]), "four fingers");
        assert!(!tap(&[(2, 0.5, 0.0), (0, 0.0, 0.1)]), "two fingers");
        assert!(tap(&[(3, 0.5, 0.0), (0, 0.0, 0.2)]));
    }

    #[test]
    fn reset_drops_in_progress_touch() {
        let mut g = Gesture::default();
        g.frame(3, 0.5, 0.5, 0.0);
        g.reset();
        assert_eq!(g.frame(0, 0.0, 0.0, 0.1), FrameOutcome::default());
    }

    #[test]
    fn three_finger_click_is_remapped_until_mouse_up() {
        let mut m = MouseRemap::default();
        assert_eq!(m.handle(MouseKind::Down, 3, || true), MouseAction::ToMiddle);
        // A finger lifting mid-click doesn't stop the remap.
        assert_eq!(
            m.handle(MouseKind::Dragged, 2, || unreachable!()),
            MouseAction::ToMiddle
        );
        assert_eq!(m.handle(MouseKind::Up, 2, || unreachable!()), MouseAction::ToMiddle);
        assert_eq!(m.handle(MouseKind::Up, 3, || unreachable!()), MouseAction::Pass);
    }

    #[test]
    fn other_clicks_pass() {
        let mut m = MouseRemap::default();
        assert_eq!(m.handle(MouseKind::Down, 3, || false), MouseAction::Pass, "not Chrome");
        assert_eq!(m.handle(MouseKind::Down, 1, || unreachable!()), MouseAction::Pass);
        assert_eq!(m.handle(MouseKind::Dragged, 1, || unreachable!()), MouseAction::Pass);
        assert_eq!(m.handle(MouseKind::Up, 1, || unreachable!()), MouseAction::Pass);
    }
}
