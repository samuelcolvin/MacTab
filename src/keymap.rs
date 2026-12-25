//! Global hotkeys → shell commands, from the `[[keymap]]` entries in the config.

use std::collections::HashSet;
use std::process::{Command, Stdio};
use std::{env, thread};

use crate::config::KeymapEntry;
use crate::native::flags;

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
    /// [`flags`] that must be held, exactly.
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
}

impl Keymap {
    pub fn set_bindings(&mut self, bindings: Vec<Binding>) {
        self.bindings = bindings;
    }

    pub fn len(&self) -> usize {
        self.bindings.len()
    }

    pub fn get(&self, index: usize) -> Option<&Binding> {
        self.bindings.get(index)
    }

    /// The bindings that apply while `frontmost` (bundle id, name) is in
    /// front, with their indexes, in config order.
    pub fn active<'a>(&'a self, frontmost: Option<&'a (String, String)>) -> impl Iterator<Item = (usize, &'a Binding)> {
        self.bindings
            .iter()
            .enumerate()
            .filter(move |(_, b)| !b.excluded_for(frontmost))
    }
}

/// Variables passed through from MacTab's environment to commands; everything
/// else is dropped. Commands inherit nothing incidental from however MacTab was
/// started (e.g. `EDITOR=vim` from a dev shell, which `open` hands on to the
/// launched app, where it puts zsh into vi mode).
const PASSED_ENV: &[&str] = &["HOME", "USER", "LOGNAME", "SHELL", "TMPDIR", "__CF_USER_TEXT_ENCODING"];

/// The starting `PATH`, as launchd sets it; the login shell extends it.
const BASE_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// The environment commands run with: [`PASSED_ENV`] (where set) plus [`BASE_PATH`].
fn command_env(lookup: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
    PASSED_ENV
        .iter()
        .filter_map(|&k| lookup(k).map(|v| (k, v)))
        .chain([("PATH", BASE_PATH.to_owned())])
        .collect()
}

/// Runs `binding`'s command in the background via the user's login shell, in a
/// minimal environment (see [`PASSED_ENV`]); `-l` then sets up PATH etc. from
/// .zprofile, as for a new terminal. Failures are logged.
pub fn run(binding: &Binding, log: fn(&str)) {
    let shell = env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/zsh".into());
    let child = Command::new(shell)
        .args(["-l", "-c", &binding.command])
        .env_clear()
        .envs(command_env(|k| env::var(k).ok()))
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

    #[test]
    fn command_env_is_minimal() {
        let env = command_env(|k| match k {
            "HOME" => Some("/Users/me".into()),
            "SHELL" => Some("/bin/zsh".into()),
            _ => None,
        });
        assert_eq!(
            env,
            [
                ("HOME", "/Users/me".to_owned()),
                ("SHELL", "/bin/zsh".to_owned()),
                ("PATH", BASE_PATH.to_owned()),
            ]
        );
    }

    fn binding(key: &str, exclude: &[&str]) -> Binding {
        Binding::from_entry(&KeymapEntry {
            key: key.into(),
            command: format!("run {key}"),
            exclude_apps: exclude.iter().map(|s| (*s).to_owned()).collect(),
        })
        .unwrap()
    }

    const F13: u16 = 105;
    const SECTION: u16 = 10;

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
    fn exclude_apps_by_bundle_id_or_name() {
        let mut k = Keymap::default();
        k.set_bindings(vec![
            binding("section", &["com.mitchellh.ghostty", "Safari"]),
            binding("f13", &[]),
        ]);
        let active = |bundle: &str, name: &str| -> Vec<usize> {
            let app = (bundle.to_owned(), name.to_owned());
            k.active(Some(&app)).map(|(i, _)| i).collect()
        };
        assert_eq!(active("com.mitchellh.ghostty", "Ghostty"), [1]);
        assert_eq!(active("com.apple.Safari", "safari"), [1]);
        assert_eq!(active("com.google.Chrome", "Google Chrome"), [0, 1]);
        assert_eq!(k.active(None).count(), 2, "no frontmost app");
    }
}
