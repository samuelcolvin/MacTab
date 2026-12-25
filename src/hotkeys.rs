//! Which global hotkeys to register, and what each one does.
//!
//! Hotkeys rather than a keyboard event tap, so MacTab only ever learns of the
//! combinations it registered. A registered key is swallowed, so the set is kept
//! as small as possible: bindings excluded in the frontmost app are dropped, and
//! ⌘Esc is only taken while switching.

use crate::keymap::Keymap;
use crate::native::flags;

const KVK_TAB: u16 = 0x30;
const KVK_ESCAPE: u16 = 0x35;

/// A key plus the exact modifiers ([`flags`]) held with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Combo {
    pub keycode: u16,
    pub modifiers: u64,
}

impl Combo {
    /// A unique id for the OS: the modifier bits (17–20) above the keycode.
    pub fn id(self) -> u32 {
        let modifiers = u32::try_from(self.modifiers >> 1).unwrap_or(0);
        modifiers | u32::from(self.keycode)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Run the key binding at this index in the keymap.
    Run(usize),
    /// ⌘Tab / ⌘⇧Tab.
    Switch { backward: bool },
    /// Esc while switching.
    Cancel,
}

pub type Hotkey = (Combo, Action);

/// The hotkeys that should be registered. `switcher`: whether we've taken over
/// ⌘Tab; `switching`: whether a switch is in progress.
pub fn wanted(keymap: &Keymap, frontmost: Option<&(String, String)>, switcher: bool, switching: bool) -> Vec<Hotkey> {
    const CMD: u64 = flags::COMMAND;
    const CMD_SHIFT: u64 = flags::COMMAND | flags::SHIFT;
    let combo = |keycode, modifiers| Combo { keycode, modifiers };

    // Bindings come first so that they win over ⌘Tab handling.
    let mut all: Vec<Hotkey> = keymap
        .active(frontmost)
        .map(|(i, b)| (combo(b.keycode, b.modifiers), Action::Run(i)))
        .collect();
    if switcher {
        all.push((combo(KVK_TAB, CMD), Action::Switch { backward: false }));
        all.push((combo(KVK_TAB, CMD_SHIFT), Action::Switch { backward: true }));
    }
    if switching {
        all.push((combo(KVK_ESCAPE, CMD), Action::Cancel));
        all.push((combo(KVK_ESCAPE, CMD_SHIFT), Action::Cancel));
    }

    // The OS takes each combination once; the first claim wins.
    let mut out: Vec<Hotkey> = Vec::new();
    for hotkey in all {
        if !out.iter().any(|(c, _)| *c == hotkey.0) {
            out.push(hotkey);
        }
    }
    out
}

/// The hotkeys currently registered with the OS.
#[derive(Debug, Default)]
pub struct Registry {
    current: Vec<Hotkey>,
}

impl Registry {
    /// Makes `wanted` the registered set, touching only the differences. A
    /// combination that fails to register isn't retried until it has been
    /// dropped and wanted again.
    pub fn sync(&mut self, wanted: Vec<Hotkey>, mut register: impl FnMut(Combo), mut unregister: impl FnMut(Combo)) {
        let has = |list: &[Hotkey], combo| list.iter().any(|(c, _)| *c == combo);
        for (combo, _) in &self.current {
            if !has(&wanted, *combo) {
                unregister(*combo);
            }
        }
        for (combo, _) in &wanted {
            if !has(&self.current, *combo) {
                register(*combo);
            }
        }
        self.current = wanted;
    }

    pub fn action(&self, id: u32) -> Option<Action> {
        self.current.iter().find(|(c, _)| c.id() == id).map(|(_, a)| *a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::KeymapEntry;
    use crate::keymap::Binding;

    fn keymap(entries: &[(&str, &[&str])]) -> Keymap {
        let mut k = Keymap::default();
        k.set_bindings(
            entries
                .iter()
                .map(|(key, exclude)| {
                    Binding::from_entry(&KeymapEntry {
                        key: (*key).into(),
                        command: "x".into(),
                        exclude_apps: exclude.iter().map(|s| (*s).to_owned()).collect(),
                    })
                    .unwrap()
                })
                .collect(),
        );
        k
    }

    fn actions(hotkeys: &[Hotkey]) -> Vec<Action> {
        hotkeys.iter().map(|(_, a)| *a).collect()
    }

    const NEXT: Action = Action::Switch { backward: false };
    const PREVIOUS: Action = Action::Switch { backward: true };

    #[test]
    fn takes_only_what_is_needed() {
        let k = keymap(&[("f13", &[])]);
        assert_eq!(actions(&wanted(&k, None, false, false)), [Action::Run(0)]);
        assert_eq!(
            actions(&wanted(&k, None, true, false)),
            [Action::Run(0), NEXT, PREVIOUS]
        );
        assert_eq!(
            actions(&wanted(&k, None, true, true)),
            [Action::Run(0), NEXT, PREVIOUS, Action::Cancel, Action::Cancel]
        );
    }

    #[test]
    fn first_claim_on_a_combination_wins() {
        let k = keymap(&[("f13", &["Ghostty"]), ("F13", &[]), ("cmd+tab", &[])]);
        assert_eq!(
            actions(&wanted(&k, None, true, false)),
            [Action::Run(0), Action::Run(2), PREVIOUS]
        );
        // Excluded in Ghostty, so the later binding applies there.
        let ghostty = ("x".to_owned(), "Ghostty".to_owned());
        assert_eq!(
            actions(&wanted(&k, Some(&ghostty), true, false)),
            [Action::Run(1), Action::Run(2), PREVIOUS]
        );
    }

    #[test]
    fn ids_are_unique_per_combination() {
        let all = [0, flags::SHIFT, flags::CONTROL, flags::ALTERNATE, flags::COMMAND];
        let mut ids: Vec<u32> = all
            .iter()
            .flat_map(|&modifiers| [0, 10, 127].map(|keycode| Combo { keycode, modifiers }.id()))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 15);
    }

    #[test]
    fn sync_only_touches_differences() {
        let k = keymap(&[("section", &["Ghostty"]), ("f13", &[])]);
        let ghostty = ("x".to_owned(), "Ghostty".to_owned());
        let mut r = Registry::default();
        let mut sync = |front| {
            let (mut added, mut removed) = (Vec::new(), Vec::new());
            r.sync(
                wanted(&k, front, false, false),
                |c| added.push(c.keycode),
                |c| removed.push(c.keycode),
            );
            (added, removed)
        };
        assert_eq!(sync(None), (vec![10, 105], vec![]));
        assert_eq!(sync(None), (vec![], vec![]));
        assert_eq!(sync(Some(&ghostty)), (vec![], vec![10]));
        assert_eq!(sync(None), (vec![10], vec![]));
        assert_eq!(r.action(10), Some(Action::Run(0)));
        assert_eq!(r.action(11), None);
    }
}
