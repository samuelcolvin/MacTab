# MacTab

A minimal, free, open Alt-Tab replacement for macOS, written in Rust with a thin
Objective-C layer for the macOS APIs.

Behaviour (per your requirements):

- **Current Space only** — cycles just the windows on the desktop you're on;
  selecting one never teleports you to another Space.
- **Hold ⌘, tap Tab** — Windows-style: hold ⌘, tap Tab to advance, release ⌘ to
  commit. `⌘⇧Tab` goes backward. `Esc` cancels. macOS's built-in ⌘Tab app
  switcher is suppressed while this runs.
- **MRU order** — uses window z-order as a most-recently-used proxy, so the
  previously-focused window is always one tap away.

It also turns a **three-finger trackpad click or tap in Chrome into a middle
click**: on a link it opens a new background tab, on a tab it closes it. Clicks
in other apps, and with other finger counts, are passed through unchanged.

And it runs **shell commands from global hotkeys** defined in a TOML config
(see [Key bindings](#key-bindings)).

No "Pro" nag, no Screen Recording permission (no thumbnails). Only Accessibility
permission is required.

## Build & run

```sh
make cert     # once per machine: create the local signing certificate
make          # build build/MacTab.app
make run      # build and launch (open)
make logs     # build and run in the foreground with NSLog output in the terminal
```

On first launch macOS will ask for **Accessibility** permission
(System Settings › Privacy & Security › Accessibility). Grant it; MacTab starts working within a second, with no relaunch.
The app is an agent (no Dock icon); quit it from its **menu-bar icon**
(rectangle icon → Quit MacTab, ⌘Q).

### What it can see

- **Keyboard:** only the shortcuts it registers (⌘Tab, ⌘⇧Tab, your key bindings,
  and ⌘Esc while switching). There is no keyboard event tap, so it never sees
  other typing.
- **Mouse:** left clicks and drags, only while Chrome is frontmost.
- **Other apps:** window titles when the picker opens, and raising the window you
  choose. This is what needs the Accessibility permission.

macOS's own ⌘Tab is turned off while MacTab runs and restored when it exits. If
MacTab is force-killed (`kill -9`) it stays off: start MacTab again, and it comes
back when you quit.

## make targets

| Target                   | What it does                                                                        |
|--------------------------|-------------------------------------------------------------------------------------|
| `make cert`              | Create the self-signed signing certificate (once per machine).                      |
| `make` / `make all`      | Build `build/MacTab.app`.                                                           |
| `make run`               | Build and launch via `open`.                                                        |
| `make logs`              | Build and run in the foreground so `NSLog` prints to the terminal (Ctrl-C to quit). |
| `make stream-logs`       | Stream the installed app's logs from the unified log.                               |
| `make install`           | Copy the app to `/Applications` (override with `PREFIX=~/Applications`).            |
| `make uninstall`         | Remove the app and its login item.                                                  |
| `make startup-install`   | Install, then register a LaunchAgent so MacTab starts at login.                     |
| `make startup-uninstall` | Remove the login item only.                                                         |
| `make test`              | Run the unit tests (`cargo test`).                                                  |
| `make lint`              | `cargo fmt` + `cargo clippy` (pedantic, warnings are errors).                       |
| `make clean`             | Delete `build/` and cargo's `target/`.                                              |

### Launch at login

```sh
make startup-install     # installs to /Applications and starts at every login
make startup-uninstall   # stop launching at login
```

This writes a per-user LaunchAgent to
`~/Library/LaunchAgents/dev.pydantic.mactab.plist` pointing at the installed
binary. It launches at login but is not
kept alive — quitting from the menu bar keeps it quit until the next login.

Alternatively, add `MacTab.app` under System Settings › General › Login Items.

## Signing

Builds are signed with a self-signed certificate, "MacTab Local Signing", in
your login keychain (`make cert` creates it), so the Accessibility grant
survives rebuilds. Without it `make` falls back to ad-hoc signing with a
warning; ad-hoc signatures are tied to the binary's hash, so every build looks
like a new app and needs `tccutil reset Accessibility dev.pydantic.mactab` and
a re-grant.

## Key bindings

Global hotkeys are read from `~/.config/mactab/config.toml`
(`$XDG_CONFIG_HOME/mactab/config.toml` if set). Menu-bar icon → **Open Config
File** creates an example; **Reload Config** (⌘R) applies edits.

```toml
[[keymap]]
key = "f13"
command = "open -na Ghostty"

[[keymap]]
key = "f14"
command = "open -na Ghostty --args -e ssh my-server"

# Left alone in Ghostty, which binds § itself.
[[keymap]]
key = "section"
command = "open -na Ghostty"
exclude_apps = ["com.mitchellh.ghostty"]
```

- `key`: optional modifiers (`cmd`, `shift`, `ctrl`, `alt`) and a key name joined
  with `+` — e.g. `"f13"`, `"cmd+shift+t"`, `"ctrl+alt+space"`. Key names are
  `a`–`z`, `0`–`9`, `f1`–`f20`, `space`, `tab`, `return`, `escape`, `delete`,
  arrows, `home`/`end`/`pageup`/`pagedown`, `section` (`§`) and punctuation.
- `command`: run with your login shell (`$SHELL -l -c`) in a clean environment, so your PATH applies as in a new terminal.
- `exclude_apps`: bundle IDs or app names where the key is left alone.

A bound key is swallowed, so the frontmost app never sees it. If the config has
an error, the menu shows it and the previous bindings stay active.

## Three-finger middle click

- Finger counts come from Apple's private `MultitouchSupport.framework`
  (loaded with `dlopen`), which covers the built-in trackpad and Magic
  Trackpads. Callbacks are re-registered after sleep and when a trackpad
  connects.
- A mouse event tap rewrites a left click as a middle click when exactly three
  fingers are down. It exists only while Chrome is frontmost.
- With tap-to-click on, a three-finger *tap* produces no click event at all,
  so taps are detected from the touch data (exactly three fingers, lifted
  within 300 ms, moving less than 4% of the pad) and a middle click is posted
  at the cursor.
- Run with `MACTAB_DEBUG=1` to log finger counts and tap decisions.
- Caveats: with Accessibility "three-finger drag" on, drags in Chrome become
  middle-button drags; with the "Look up" three-finger tap gesture on, a tap
  does both. Only the *frontmost* app is checked, so the first click into a
  background Chrome window is a normal click.
