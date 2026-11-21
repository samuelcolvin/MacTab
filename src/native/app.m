#import <Cocoa/Cocoa.h>
#import "AppDelegate.h"

// Entry point called from Rust's main (src/main.rs). Must run on the main
// thread; never returns — "Quit MacTab" terminates the process.
void mactab_run(void) {
    @autoreleasepool {
        NSApplication *app = [NSApplication sharedApplication];
        // Accessory app: no Dock icon, no menu bar — it just lives in the
        // background and reacts to the ⌘Tab hotkey.
        [app setActivationPolicy:NSApplicationActivationPolicyAccessory];
        AppDelegate *delegate = [[AppDelegate alloc] init];
        app.delegate = delegate;
        [app run];
    }
}
