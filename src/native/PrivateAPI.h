// Declarations for the private functions we link against.
//
// _AXUIElementGetWindow maps an AXUIElement (an app's AXWindow) to its
// CoreGraphics window id (CGWindowID). This is the reliable way to match a
// window we enumerated via CGWindowListCopyWindowInfo() to the AX element we
// need in order to raise it. It has been stable across macOS releases for
// years and is what AltTab, Rectangle, yabai, etc. all use.
#import <ApplicationServices/ApplicationServices.h>

extern AXError _AXUIElementGetWindow(AXUIElementRef element, CGWindowID *identifier);

// Turns one of the system's own shortcuts on or off. A registered ⌘Tab hotkey
// loses to the Dock's, so ours only works with that one off. The setting lives
// in the window server, not our process: it must be undone on exit.
enum {
    kCGSHotKeyCommandTab = 1,
    kCGSHotKeyCommandShiftTab = 2,
};
extern CGError CGSSetSymbolicHotKeyEnabled(int hotKey, bool enabled);
