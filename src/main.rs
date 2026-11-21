//! MacTab entry point. For now all app logic lives in the Objective-C in
//! `src/native/`; Rust just hands control to it on the main thread.

unsafe extern "C" {
    /// Runs the AppKit app (`src/native/app.m`). Never returns.
    fn mactab_run() -> !;
}

fn main() {
    // SAFETY: called once, from the main thread, as AppKit requires.
    unsafe { mactab_run() }
}
