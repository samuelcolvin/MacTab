//! Global hotkeys → shell commands, from the `[[keymap]]` entries in the config.

use std::collections::HashSet;
use std::process::{Command, Stdio};
use std::{env, thread};

use crate::config::KeymapEntry;
use crate::native::{KeyEvent, KeyKind, flags};

/// Only these modifiers take part in matching. In particular the fn and
/// numeric-pad bits are ignored: macOS sets fn on F-key and arrow-key events by
/// itself, so requiring an exact match would break them.
const MODIFIER_MASK: u64 = flags::COMMAND | flags::SHIFT | flags::CONTROL | flags::ALTERNATE;

/// Key names → `kVK_*` virtual keycodes (generated from Carbon's `Events.h`).
const KEY_NAMES: &[(&str, u16)] = &[
    ("a", 0),
    ("b", 11),
    ("c", 8),
    ("d", 2),
    ("e", 14),
    ("f", 3),
    ("g", 5),
    ("h", 4),
    ("i", 34),
    ("j", 38),
    ("k", 40),
    ("l", 37),
    ("m", 46),
    ("n", 45),
    ("o", 31),
    ("p", 35),
    ("q", 12),
    ("r", 15),
    ("s", 1),
    ("t", 17),
    ("u", 32),
    ("v", 9),
    ("w", 13),
    ("x", 7),
    ("y", 16),
    ("z", 6),
    ("0", 29),
    ("1", 18),
    ("2", 19),
    ("3", 20),
    ("4", 21),
    ("5", 23),
    ("6", 22),
    ("7", 26),
    ("8", 28),
    ("9", 25),
    ("f1", 122),
    ("f2", 120),
    ("f3", 99),
    ("f4", 118),
    ("f5", 96),
    ("f6", 97),
    ("f7", 98),
    ("f8", 100),
    ("f9", 101),
    ("f10", 109),
    ("f11", 103),
    ("f12", 111),
    ("f13", 105),
    ("f14", 107),
    ("f15", 113),
    ("f16", 106),
    ("f17", 64),
    ("f18", 79),
    ("f19", 80),
    ("f20", 90),
    ("space", 49),
    ("tab", 48),
    ("return", 36),
    ("enter", 36),
    ("escape", 53),
    ("esc", 53),
    ("delete", 51),
    ("backspace", 51),
    ("forwarddelete", 117),
    ("home", 115),
    ("end", 119),
    ("pageup", 116),
    ("pagedown", 121),
    ("left", 123),
    ("right", 124),
    ("up", 126),
    ("down", 125),
    ("section", 10),
    ("§", 10),
    ("grave", 50),
    ("`", 50),
    ("minus", 27),
    ("-", 27),
    ("equal", 24),
    ("=", 24),
    ("[", 33),
    ("]", 30),
    (";", 41),
    ("'", 39),
    (",", 43),
    (".", 47),
    ("/", 44),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// As written in the config, for logs.
    pub spec: String,
    pub keycode: u16,
    /// Subset of [`MODIFIER_MASK`].
    pub modifiers: u64,
    pub command: String,
    /// Lowercased bundle IDs / app names where the key passes through untouched.
    pub exclude_apps: HashSet<String>,
}

impl Binding {
    pub fn from_entry(entry: &KeymapEntry) -> Result<Self, String> {
        let (keycode, modifiers) = parse_key(&entry.key)?;
        Ok(Self {
            spec: entry.key.clone(),
            keycode,
            modifiers,
            command: entry.command.clone(),
            exclude_apps: entry.exclude_apps.iter().map(|a| a.to_lowercase()).collect(),
        })
    }

    /// Whether the binding is excluded for a frontmost app (bundle id, name).
    fn excluded_for(&self, app: Option<&(String, String)>) -> bool {
        app.is_some_and(|(bundle_id, name)| {
            self.exclude_apps.contains(&bundle_id.to_lowercase()) || self.exclude_apps.contains(&name.to_lowercase())
        })
    }
}

/// Parses "f13", "cmd+shift+k", "ctrl+alt+space"... into (keycode, modifiers).
pub fn parse_key(spec: &str) -> Result<(u16, u64), String> {
    let lower = spec.to_lowercase();
    let mut parts: Vec<&str> = lower.split('+').map(str::trim).collect();
    let key = parts.pop().unwrap_or_default();
    let mut modifiers = 0;
    for m in parts {
        modifiers |= match m {
            "cmd" | "command" | "⌘" => flags::COMMAND,
            "shift" | "⇧" => flags::SHIFT,
            "ctrl" | "control" | "⌃" => flags::CONTROL,
            "alt" | "opt" | "option" | "⌥" => flags::ALTERNATE,
            _ => return Err(format!("unknown modifier '{m}' in key \"{spec}\"")),
        };
    }
    let keycode = KEY_NAMES
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, code)| *code)
        .ok_or_else(|| format!("unknown key '{key}' in key \"{spec}\""))?;
    Ok((keycode, modifiers))
}

#[derive(Debug, Default)]
pub struct Keymap {
    bindings: Vec<Binding>,
    /// Keycodes whose key-down we swallowed, so the matching key-up is
    /// swallowed too (even if the modifiers changed in between).
    swallowed: HashSet<u16>,
}

/// What to do with a key event.
#[derive(Debug, PartialEq, Eq)]
pub enum KeyOutcome<'a> {
    Pass,
    Swallow,
    /// Swallow it and run the binding's command.
    Run(&'a Binding),
}

impl Keymap {
    pub fn set_bindings(&mut self, bindings: Vec<Binding>) {
        self.bindings = bindings;
    }

    pub fn len(&self) -> usize {
        self.bindings.len()
    }

    /// `frontmost` is only called when a binding with `exclude_apps` matches.
    pub fn handle_key(
        &mut self,
        event: &KeyEvent,
        frontmost: impl FnOnce() -> Option<(String, String)>,
    ) -> KeyOutcome<'_> {
        match event.kind {
            KeyKind::Up if self.swallowed.remove(&event.keycode) => KeyOutcome::Swallow,
            KeyKind::Down => {
                let mods = event.flags & MODIFIER_MASK;
                let mut frontmost = Some(frontmost);
                let mut app = None;
                for b in &self.bindings {
                    if b.keycode != event.keycode || b.modifiers != mods {
                        continue;
                    }
                    if !b.exclude_apps.is_empty() {
                        if let Some(f) = frontmost.take() {
                            app = f();
                        }
                        if b.excluded_for(app.as_ref()) {
                            continue;
                        }
                    }
                    self.swallowed.insert(event.keycode);
                    // Holding the key auto-repeats; swallow those but run only once.
                    return if event.autorepeat {
                        KeyOutcome::Swallow
                    } else {
                        KeyOutcome::Run(b)
                    };
                }
                KeyOutcome::Pass
            }
            _ => KeyOutcome::Pass,
        }
    }
}

/// Runs `binding`'s command in the background via the user's login shell
/// (`-l` picks up PATH from .zprofile etc., which matters when launchd starts
/// MacTab with a bare environment). Failures are logged.
pub fn run(binding: &Binding, log: fn(&str)) {
    let shell = env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/zsh".into());
    let child = Command::new(shell)
        .args(["-l", "-c", &binding.command])
        .current_dir(crate::config::home())
        .stdin(Stdio::null())
        .spawn();
    let (spec, command) = (binding.spec.clone(), binding.command.clone());
    match child {
        // Reap it off the main thread, reporting a failure.
        Ok(mut child) => {
            thread::spawn(move || match child.wait() {
                Ok(status) if !status.success() => log(&format!("[Keymap] {spec}: `{command}` exited with {status}")),
                Ok(_) => {}
                Err(e) => log(&format!("[Keymap] {spec}: waiting for `{command}`: {e}")),
            });
        }
        Err(e) => log(&format!("[Keymap] {spec}: failed to run `{command}`: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(key: &str, exclude: &[&str]) -> Binding {
        Binding::from_entry(&KeymapEntry {
            key: key.into(),
            command: format!("run {key}"),
            exclude_apps: exclude.iter().map(|s| (*s).to_owned()).collect(),
        })
        .unwrap()
    }

    fn down(keycode: u16, flags: u64) -> KeyEvent {
        KeyEvent {
            kind: KeyKind::Down,
            keycode,
            flags,
            autorepeat: false,
        }
    }

    fn up(keycode: u16) -> KeyEvent {
        KeyEvent {
            kind: KeyKind::Up,
            keycode,
            flags: 0,
            autorepeat: false,
        }
    }

    const FN: u64 = 0x80_0000;
    const F13: u16 = 105;
    const SECTION: u16 = 10;

    fn ran(outcome: &KeyOutcome<'_>) -> Option<String> {
        match outcome {
            KeyOutcome::Run(b) => Some(b.command.clone()),
            _ => None,
        }
    }

    #[test]
    fn parses_specs() {
        assert_eq!(parse_key("f13"), Ok((F13, 0)));
        assert_eq!(parse_key("F14"), Ok((107, 0)));
        assert_eq!(parse_key("Cmd + Shift + T"), Ok((17, flags::COMMAND | flags::SHIFT)));
        assert_eq!(parse_key("ctrl+opt+space"), Ok((49, flags::CONTROL | flags::ALTERNATE)));
        assert_eq!(parse_key("section"), Ok((SECTION, 0)));
        assert_eq!(parse_key("§"), Ok((SECTION, 0)));
        assert_eq!(
            parse_key("hyper+a").unwrap_err(),
            "unknown modifier 'hyper' in key \"hyper+a\""
        );
        assert_eq!(
            parse_key("cmd+f99").unwrap_err(),
            "unknown key 'f99' in key \"cmd+f99\""
        );
    }

    #[test]
    fn matches_ignoring_fn_and_swallows_key_up() {
        let mut k = Keymap::default();
        k.set_bindings(vec![binding("f13", &[])]);
        assert_eq!(ran(&k.handle_key(&down(F13, FN), || None)).as_deref(), Some("run f13"));
        assert_eq!(k.handle_key(&up(F13), || None), KeyOutcome::Swallow);
        assert_eq!(k.handle_key(&up(F13), || None), KeyOutcome::Pass, "only once");
        assert_eq!(
            k.handle_key(&down(F13, flags::COMMAND), || None),
            KeyOutcome::Pass,
            "modifiers must match"
        );
        assert_eq!(k.handle_key(&down(0, 0), || None), KeyOutcome::Pass);
    }

    #[test]
    fn autorepeat_is_swallowed_without_running() {
        let mut k = Keymap::default();
        k.set_bindings(vec![binding("f13", &[])]);
        let repeat = KeyEvent {
            autorepeat: true,
            ..down(F13, 0)
        };
        assert_eq!(k.handle_key(&repeat, || None), KeyOutcome::Swallow);
    }

    #[test]
    fn exclude_apps_by_bundle_id_or_name() {
        let mut k = Keymap::default();
        k.set_bindings(vec![binding("section", &["com.mitchellh.ghostty", "Safari"])]);
        let app = |bundle: &str, name: &str| Some((bundle.to_owned(), name.to_owned()));
        assert_eq!(
            k.handle_key(&down(SECTION, 0), || app("com.mitchellh.ghostty", "Ghostty")),
            KeyOutcome::Pass
        );
        assert_eq!(
            k.handle_key(&up(SECTION), || None),
            KeyOutcome::Pass,
            "key-up passes too"
        );
        assert_eq!(
            k.handle_key(&down(SECTION, 0), || app("com.apple.Safari", "safari")),
            KeyOutcome::Pass
        );
        assert!(ran(&k.handle_key(&down(SECTION, 0), || app("com.google.Chrome", "Google Chrome"))).is_some());
        assert!(
            ran(&k.handle_key(&down(SECTION, 0), || None)).is_some(),
            "no frontmost app"
        );
    }

    #[test]
    fn frontmost_only_queried_when_needed() {
        let mut k = Keymap::default();
        k.set_bindings(vec![binding("f13", &[])]);
        let outcome = k.handle_key(&down(F13, 0), || panic!("not needed"));
        assert!(ran(&outcome).is_some());
    }

    #[test]
    fn excluded_binding_falls_through_to_a_later_one() {
        let mut k = Keymap::default();
        k.set_bindings(vec![binding("f13", &["Ghostty"]), binding("F13", &[])]);
        let outcome = k.handle_key(&down(F13, 0), || Some(("x".into(), "Ghostty".into())));
        assert_eq!(ran(&outcome).as_deref(), Some("run F13"));
    }
}
