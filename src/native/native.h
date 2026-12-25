// The C API between Rust (src/*.rs) and the Objective-C in this directory.
//
// The ObjC side only talks to the OS — AppKit, CoreGraphics event taps,
// Accessibility, MultitouchSupport — and hands Rust plain data. All decisions
// (which hotkeys to register, what to switch to, what a key binding does) are made in
// Rust. src/native.rs mirrors every declaration here; keep the two in sync.
//
// Threading: everything runs on the main thread except the `touch_frame`
// callback, which MultitouchSupport invokes on a background thread.
// Strings passed in either direction are UTF-8 and only valid for the duration
// of the call; copy them if you need to keep them.

#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <sys/types.h>

// ---- callbacks into Rust ---------------------------------------------------

typedef enum {
    MacTabMouseLeftDown = 0,
    MacTabMouseLeftDragged = 1,
    MacTabMouseLeftUp = 2,
} MacTabMouseKind;

typedef enum {
    MacTabMousePass = 0,
    MacTabMouseToMiddle = 1,  // rewrite as the equivalent middle-button event
} MacTabMouseAction;

typedef struct {
    // Main thread, once, after the menu-bar item exists.
    void (*did_finish_launching)(void);
    // Main thread: a registered hotkey went down or up. No auto-repeat.
    void (*hotkey)(uint32_t hotkey_id, bool pressed);
    // Main thread: another app became frontmost. Either string may be empty.
    void (*app_activated)(const char *bundle_id, const char *name);
    // Main thread, from the mouse tap.
    MacTabMouseAction (*mouse_event)(MacTabMouseKind kind);
    // BACKGROUND thread: a multitouch frame. `cx`/`cy` is the centroid of the
    // touches in normalized (0..1) pad coordinates, valid when fingers > 0.
    void (*touch_frame)(int fingers, float cx, float cy, double timestamp);
    // Main thread: devices were re-registered; forget any in-progress touch.
    void (*touch_reset)(void);
    // Main thread: menu items.
    void (*reload_config)(void);
    void (*open_config)(void);
} MacTabCallbacks;

// Runs the AppKit app. Never returns. Call once, from the main thread.
void mactab_run(const MacTabCallbacks *callbacks) __attribute__((noreturn));

// ---- app (app.m) -----------------------------------------------------------

// NSLog the message (shows in the terminal under `make logs` and in the
// unified log for `make stream-logs`).
void mactab_log(const char *message);

// AXIsProcessTrusted(); with `prompt`, shows the system Accessibility prompt.
bool mactab_ax_trusted(bool prompt);

// Calls fn(ctx) on the main queue after `seconds`. Callable from any thread.
void mactab_after(double seconds, void (*fn)(void *ctx), void *ctx);

// Frontmost application. Calls sink(ctx, bundle_id, localized_name) once;
// either string may be empty. Does nothing if there is no frontmost app.
void mactab_frontmost_app(void (*sink)(void *ctx, const char *bundle_id, const char *name),
                          void *ctx);

// Updates the key-bindings status line in the menu-bar menu.
void mactab_tray_set_keymap_status(const char *title, const char *tooltip);

// ---- hotkeys (hotkeys.m) ---------------------------------------------------

// Registers a global hotkey → callbacks.hotkey(hotkey_id, …). `keycode` is a
// kVK_* virtual keycode, `flags` the CGEventFlags modifiers, matched exactly.
// The key is swallowed while registered. Needs no permission.
bool mactab_hotkey_register(uint32_t hotkey_id, uint16_t keycode, uint64_t flags);
// Does nothing if `hotkey_id` isn't registered.
void mactab_hotkey_unregister(uint32_t hotkey_id);
// Whether ⌘ is held right now.
bool mactab_command_down(void);
// The user's key-repeat settings, in seconds.
void mactab_key_repeat(double *delay, double *interval);
// Turns off macOS's own ⌘Tab and ⌘⇧Tab, restoring them when MacTab exits.
void mactab_native_switcher_disable(void);

// ---- mouse tap (taps.m) ----------------------------------------------------

// Creates the active session tap: left mouse down / dragged / up →
// callbacks.mouse_event. Only call once Accessibility-trusted: a tap created by
// an already-trusted process is authorized by Accessibility alone, with no
// extra Input Monitoring prompt. Returns false if creation failed.
bool mactab_mouse_tap_start(void);
// Destroys the tap (a merely disabled one still counts as mouse access).
void mactab_mouse_tap_stop(void);
// Posts a middle click (down + up) at the cursor.
void mactab_post_middle_click(void);

// ---- multitouch (multitouch.m) ---------------------------------------------

// Starts delivering callbacks.touch_frame from every multitouch device, and
// re-registers after wake / when a trackpad connects. Returns the number of
// devices found initially, or -1 if MultitouchSupport couldn't be loaded.
int mactab_multitouch_start(void);

// ---- windows (windows.m) ---------------------------------------------------

typedef struct {
    uint32_t window_id;
    pid_t pid;
    int layer;
    double alpha;  // 1.0 when not reported
    double width, height;
    uint32_t display;            // display the window is on; 0 = none
    const char *app_name;        // localized when available
    const char *title;           // kCGWindowName, usually empty (no Screen Recording)
} MacTabWindow;

// On-screen windows (== current Space), front-to-back, unfiltered apart from
// desktop elements. Calls sink once per window.
void mactab_list_windows(void (*sink)(void *ctx, const MacTabWindow *window), void *ctx);

// Display under the mouse cursor; 0 if it can't be determined.
uint32_t mactab_cursor_display(void);

// Looks up the AX titles of `pid`'s windows among `ids`, calling
// sink(ctx, window_id, title) for each one found. Synchronous AX calls into the
// app, bounded by a short timeout.
void mactab_window_titles(pid_t pid, const uint32_t *ids, size_t count,
                          void (*sink)(void *ctx, uint32_t window_id, const char *title),
                          void *ctx);

// Activates `pid` and AXRaises its window `window_id`.
void mactab_raise_window(pid_t pid, uint32_t window_id);

// ---- switcher panel (panel.m) ----------------------------------------------

typedef struct {
    pid_t pid;  // for the app icon
    const char *title;
} MacTabPanelRow;

// Shows (or refreshes) the panel on the cursor's display. `selected` < 0
// highlights nothing; zero rows shows "No windows".
void mactab_panel_show(const MacTabPanelRow *rows, size_t count, long selected);
void mactab_panel_select(long selected);
void mactab_panel_hide(void);
