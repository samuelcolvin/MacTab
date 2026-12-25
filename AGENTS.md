# AGENTS.md

This file provides guidance to coding agents when working with code in this repository.

## What this is

MacTab is a minimal, free Alt-Tab window switcher for macOS. It replaces macOS's
⌘Tab: hold ⌘ and tap Tab to cycle windows **on the current Space only** (⌘⇧Tab
reverses, Esc cancels). It is a background agent app (`LSUIElement`, no Dock icon)
with a menu-bar item. Only Accessibility permission (listed under
"System & App Protection Override" in macOS 27.3's settings) is required — no Screen
Recording, no thumbnails. It also maps a three-finger trackpad click/tap in Chrome
to a middle click, and runs shell commands from global hotkeys defined in a TOML
config.

It's a Rust binary with a thin Objective-C (ARC) layer, the same split as
`../nextcall`: **Rust owns every decision; the ObjC in `src/native/` only talks to
the OS** and exposes plain C functions/structs, declared in `src/native/native.h`
and mirrored in `src/native.rs` (keep the two in sync).

## Build & run

There is **no Xcode project**. The `Makefile` runs `cargo build --release`; `build.rs`
compiles every `src/native/*.m` with the `cc` crate and links the frameworks, then
the Makefile copies `target/release/mactab` into the bundle as `MacTab` and signs it.

```sh
make cert     # once per machine: self-signed signing identity in the login keychain
make          # build build/MacTab.app
make logs     # build + run in foreground so NSLog prints to the terminal (Ctrl-C to quit)
make run      # build + launch via `open`
make install  # copy to /Applications (override PREFIX=~/Applications)
make startup-install    # install + register a login LaunchAgent
make test     # cargo test
make lint     # cargo fmt + clippy (pedantic, -D warnings)
make clean
```

`make logs` is the primary dev loop. Quit the installed MacTab first: hotkeys go to
every app that registered them, so two copies would both act on each press. The logic
(switcher state machine, window filtering, hotkey selection, key and config parsing,
touch-gesture detection) has unit tests
in each Rust module; anything touching the OS is verified manually (run it and
exercise ⌘Tab, the key bindings and the three-finger click). Pointing
`XDG_CONFIG_HOME` at a scratch dir lets you run a build against a test config.

### Toolchain gotcha

The Command Line Tools SDK has been broken on some machines, so the `Makefile`
uses Xcode's SDK (`/Applications/Xcode.app/.../MacOSX.sdk`) when it exists and
falls back to `xcrun --show-sdk-path` otherwise, exported as `SDKROOT` (honoured by
both rustc and `cc`). The deployment target (12.0) is pinned in `.cargo/config.toml`
and must match `LSMinimumSystemVersion` in `Info.plist`.

## Architecture

Startup: `main.rs` → `native::run` → `mactab_run()` in `app.m` (accessory
`NSApplication`, menu-bar item) → `did_finish_launching` callback back into Rust.

### Rust (`src/`)

- **`main.rs`** — app state (a main-thread `thread_local` `RefCell<App>`), the
  `extern "C"` callbacks ObjC invokes (`CALLBACKS`), and `NativePlatform`, the
  switcher's side effects over `native`. Taking over ⌘Tab and creating the mouse
  tap wait for Accessibility trust (`start_when_trusted`, polling every second).
  **This ordering is deliberate and load-bearing:** an active tap created
  while *already* Accessibility-trusted is authorized by Accessibility alone, with
  no Input Monitoring prompt. Creating it earlier brings back that second prompt.
  Config and key bindings are loaded at launch regardless (they need no permission).
  While switching, `poll_command` polls for ⌘ being released and `repeat_tab`
  repeats a held Tab, since hotkeys report neither. `sync_hotkeys` and
  `sync_mouse_tap` bring the OS in line with the current state; call them after
  changing anything they depend on (config, frontmost app, trust, switching).
- **`hotkeys.rs`** — which global hotkeys to register right now (key bindings not
  excluded in the frontmost app, ⌘Tab/⌘⇧Tab, and ⌘Esc only while switching), and
  `Registry`, which diffs that against what is registered. **There is deliberately
  no keyboard event tap:** with hotkeys MacTab never sees other typing, and a tap
  keeps macOS 27.3's privacy indicator on for as long as it exists (see below).
- **`native.rs`** — FFI declarations and safe wrappers. `native::after` runs a
  closure on the main queue after a delay (used for the show timer, deferred
  raises, polling and the tap grace period).
- **`switcher.rs`** — the hold-⌘/tap-Tab state machine, written against a
  `Platform` trait (mocked in tests). The panel appears only after `SHOW_DELAY` (a
  quick tap commits first: instant switch, no flash); a generation counter discards
  stale show timers. Initial selection is index 1 (the previous window). Zero windows
  still takes over ⌘Tab and shows "No windows". Titles are resolved only when the
  panel actually appears. Raising is deferred off the hotkey callback so a hung app
  can't stall input.
- **`windows.rs`** — filters the raw window list: layer 0, visible, ≥ 60×60, not
  our PID, and on the display under the cursor. On-screen-only *is* the
  current-Space filter. `kCGWindowName` is empty without Screen Recording, so
  titles come from AX, one query per app (`titles_needed`).
- **`keymap.rs` / `config.rs`** — `~/.config/mactab/config.toml`
  (`$XDG_CONFIG_HOME` respected), parsed with `serde` + `toml`
  (`deny_unknown_fields`). `[[keymap]]` entries: `key = "cmd+f13"`,
  `command = "..."`, optional `exclude_apps = ["bundle.id" or "App Name"]` (the key
  is unregistered while one is frontmost). Modifiers match exactly.
  Commands run via `$SHELL -l -c` in a minimal environment (`PASSED_ENV`: HOME,
  USER, SHELL etc. plus a base PATH), so nothing leaks from however MacTab was
  started and the login shell sets up PATH as for a new terminal.
  Reloaded from the menu; a parse error keeps the previous bindings. Bindings
  win over the switcher's own keys.
- **`middle_click.rs`** — three-finger click/tap in Chrome → middle click. A
  three-finger left click is rewritten in place (until mouse-up). Taps generate
  no click event, so `Gesture` detects them from touch frames (duration +
  centroid movement) and a middle click is posted after a 50 ms grace period
  unless a real click arrived. Touch frames arrive on a **background thread**,
  so this state is in `SHARED` (atomics + `Mutex`). `MACTAB_DEBUG=1` logs
  finger counts and decisions.

### Objective-C (`src/native/`)

- **`native.h`** — the whole C API. **`internal.h`** — shared between `.m` files only.
- **`app.m`** — `NSApplication` + menu-bar item, `mactab_log` (NSLog, so output
  reaches both `make logs` and `make stream-logs`), AX trust, `mactab_after`,
  frontmost app and its changes (`app_activated`).
- **`hotkeys.m`** — Carbon `RegisterEventHotKey`, ⌘ state, key-repeat settings, and
  turning off macOS's own ⌘Tab (private `CGSSetSymbolicHotKeyEnabled`). That setting
  **outlives the process**, so it is restored on quit, SIGTERM/SIGINT/SIGHUP and,
  best effort, crashes. After a SIGKILL, ⌘Tab stays off until MacTab next runs and
  exits.
- **`taps.m`** — the mouse tap (left down/drag/up), an active session tap on the
  **main run loop**, created when Chrome comes to the front and destroyed when it
  leaves; re-enables it if the system disabled it; posts the synthetic middle click.
- **`multitouch.m`** — the private `MultitouchSupport.framework` (`dlopen`ed),
  forwards (finger count, centroid, timestamp); re-registers devices on wake and
  on `AppleMultitouchDevice` arrival.
- **`windows.m`** — `CGWindowListCopyWindowInfo`, window → display mapping,
  cursor display, AX titles, and raising (activate app, then `AXRaise`). Matches a
  `CGWindowID` to an AX element via the private `_AXUIElementGetWindow`
  (private functions are declared in `PrivateAPI.h`).
- **`panel.m`** — the overlay: a non-activating, never-key `NSPanel`
  (`canBecomeKeyWindow` returns NO so it never steals focus) with a custom-drawn
  flipped view, placed on the cursor's display.

## Conventions & constraints

- New logic goes in Rust; add an ObjC function only for an OS call, passing plain
  data. Callbacks must not panic (unwinding out of `extern "C"` aborts the app); `with_app` uses
  `try_borrow_mut` and skips rather than panicking on re-entry, so don't call ObjC
  that synchronously calls back into Rust while holding the app state.
- **ARC is on** in the ObjC, but CoreFoundation/CoreGraphics objects (`CFArrayRef`,
  `AXUIElementRef`, `CGEventRef`, `CFMachPortRef`) are **not** ARC-managed — release
  them manually with `CFRelease`, matching the existing code.
- Adding an ObjC source file needs no build edit — `build.rs` globs `src/native/*.m`.
  A new framework must be added to the link list in `build.rs`.
- **Privacy indicator (macOS 27.3+):** the menu bar shows MacTab while it holds an
  event tap, makes AX calls into another app, or posts events, and for a while
  afterwards. So window switches always register; don't add anything that does so
  while idle. To see what triggered it:
  `log show --last 10m --info --predicate 'process == "AXVisualSupportAgent"'`.
- **Signing:** with the self-signed "MacTab Local Signing" identity (`make cert`,
  `make-cert.sh`) and identifier `dev.pydantic.mactab`, so the designated
  requirement — and the TCC grant — is stable across rebuilds. If the identity is
  missing it falls back to ad-hoc, whose code hash changes every build and
  invalidates the grant. To reset while testing:
  `tccutil reset Accessibility dev.pydantic.mactab` (and `... ListenEvent ...` for
  Input Monitoring).
- Tunables are `const`s at the top of their module (e.g. `SHOW_DELAY` in
  `switcher.rs`, tap thresholds in `middle_click.rs`); panel layout constants are
  at the top of `panel.m`. The switcher hotkey is hard-coded to ⌘ + Tab in
  `hotkeys.rs`.
