//! `~/.config/mactab/config.toml` (or `$XDG_CONFIG_HOME/mactab/config.toml`).

use std::path::{Path, PathBuf};
use std::{env, fs, io};

use serde::Deserialize;

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub keymap: Vec<KeymapEntry>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct KeymapEntry {
    /// Modifiers and a key name joined with '+', e.g. "f13", "cmd+shift+t".
    pub key: String,
    /// Shell command, run via the user's login shell.
    pub command: String,
    /// Bundle IDs or app names where the binding is inactive.
    #[serde(default)]
    pub exclude_apps: Vec<String>,
}

pub const EXAMPLE: &str = r#"# MacTab config. Reload from the menu bar item after editing.
#
# Each [[keymap]] binds a key to a shell command, run via your login shell
# (so your PATH applies). `key` is an optional set of modifiers
# (cmd, shift, ctrl, alt) and a key name joined with '+', e.g. "f13",
# "cmd+shift+t", "ctrl+alt+space". Optional `exclude_apps` lists bundle IDs
# or app names where the key is left alone, e.g. ["com.mitchellh.ghostty"].

[[keymap]]
key = "f13"
command = "open -na Ghostty"
"#;

pub fn path() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(|| home().join(".config"), PathBuf::from);
    base.join("mactab").join("config.toml")
}

pub fn home() -> PathBuf {
    env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

/// Reads and parses the config. A missing file is `Ok(None)`.
pub fn load(path: &Path) -> Result<Option<Config>, String> {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text).map(Some),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Parses config text; errors are one line, prefixed with the line number.
pub fn parse(text: &str) -> Result<Config, String> {
    toml::from_str(text).map_err(|e| {
        let message = e.message().trim();
        match e.span() {
            Some(span) => {
                let line = text[..span.start.min(text.len())].matches('\n').count() + 1;
                format!("line {line}: {message}")
            }
            None => message.to_owned(),
        }
    })
}

/// Writes [`EXAMPLE`] to `path` unless something is already there.
pub fn create_example_if_missing(path: &Path) -> io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, EXAMPLE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_keymap() {
        let config = parse(
            r#"
            [[keymap]]
            key = "f13"
            command = 'open -na Ghostty'

            [[keymap]]
            key = "section"
            command = "open -na Ghostty"
            exclude_apps = ["com.mitchellh.ghostty"]
            "#,
        )
        .unwrap();
        assert_eq!(config.keymap.len(), 2);
        assert_eq!(config.keymap[0].command, "open -na Ghostty");
        assert_eq!(config.keymap[0].exclude_apps, Vec::<String>::new());
        assert_eq!(config.keymap[1].exclude_apps, ["com.mitchellh.ghostty"]);
    }

    #[test]
    fn example_parses() {
        assert_eq!(parse(EXAMPLE).unwrap().keymap.len(), 1);
    }

    #[test]
    fn empty_is_default() {
        assert_eq!(parse("").unwrap(), Config::default());
    }

    #[test]
    fn errors_name_the_line() {
        let err = parse("[[keymap]]\nkey = \"f13\"\ncomand = \"x\"\n").unwrap_err();
        assert!(err.starts_with("line 3: unknown field `comand`"), "{err}");
        let err = parse("[[keymap]]\nkey = \"f13\"\n").unwrap_err();
        assert!(err.contains("missing field `command`"), "{err}");
        assert!(!err.contains('\n'), "{err}");
    }
}
