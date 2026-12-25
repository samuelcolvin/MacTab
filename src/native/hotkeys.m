#import <Carbon/Carbon.h>
#import <Cocoa/Cocoa.h>
#import <signal.h>
#import <unistd.h>

#import "PrivateAPI.h"
#import "internal.h"

// Global hotkeys via Carbon's RegisterEventHotKey. Unlike an event tap, the
// system only tells us about the exact combinations we register, so MacTab
// never sees other typing, and no permission is needed.

static const OSType kSignature = 'MTab';
static NSMutableDictionary<NSNumber *, NSValue *> *gHotKeys;  // id → EventHotKeyRef

static OSStatus HotKeyHandler(EventHandlerCallRef next, EventRef event, void *ctx) {
    EventHotKeyID hk;
    if (GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, NULL, sizeof hk, NULL,
                          &hk) != noErr ||
        hk.signature != kSignature) {
        return eventNotHandledErr;
    }
    gCallbacks.hotkey(hk.id, GetEventKind(event) == kEventHotKeyPressed);
    return noErr;
}

bool mactab_hotkey_register(uint32_t hotkey_id, uint16_t keycode, uint64_t flags) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        gHotKeys = [NSMutableDictionary dictionary];
        const EventTypeSpec types[] = {{kEventClassKeyboard, kEventHotKeyPressed},
                                       {kEventClassKeyboard, kEventHotKeyReleased}};
        InstallEventHandler(GetEventDispatcherTarget(), HotKeyHandler, 2, types, NULL, NULL);
    });
    UInt32 mods = 0;
    if (flags & kCGEventFlagMaskCommand) mods |= cmdKey;
    if (flags & kCGEventFlagMaskShift) mods |= shiftKey;
    if (flags & kCGEventFlagMaskControl) mods |= controlKey;
    if (flags & kCGEventFlagMaskAlternate) mods |= optionKey;

    EventHotKeyRef ref = NULL;
    EventHotKeyID hk = {.signature = kSignature, .id = hotkey_id};
    if (RegisterEventHotKey(keycode, mods, hk, GetEventDispatcherTarget(), kEventHotKeyNoOptions,
                            &ref) != noErr) {
        return false;
    }
    gHotKeys[@(hotkey_id)] = [NSValue valueWithPointer:ref];
    return true;
}

void mactab_hotkey_unregister(uint32_t hotkey_id) {
    NSValue *ref = gHotKeys[@(hotkey_id)];
    if (!ref) return;
    UnregisterEventHotKey(ref.pointerValue);
    [gHotKeys removeObjectForKey:@(hotkey_id)];
}

bool mactab_command_down(void) {
    return (CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState) &
            kCGEventFlagMaskCommand) != 0;
}

void mactab_key_repeat(double *delay, double *interval) {
    *delay = NSEvent.keyRepeatDelay;
    *interval = NSEvent.keyRepeatInterval;
}

// ---- macOS's own ⌘Tab ------------------------------------------------------

static void SetNativeSwitcher(bool enabled) {
    CGSSetSymbolicHotKeyEnabled(kCGSHotKeyCommandTab, enabled);
    CGSSetSymbolicHotKeyEnabled(kCGSHotKeyCommandShiftTab, enabled);
}

// Best effort: the call isn't async-signal-safe, so the alarm kills us if it
// deadlocks. Returning with the default action restored lets the crash proceed.
static void CrashHandler(int sig) {
    signal(SIGALRM, SIG_DFL);
    alarm(2);
    SetNativeSwitcher(true);
    signal(sig, SIG_DFL);
}

static void IgnoreSignal(int sig) {}

// The disabled state lives in the window server and outlives the process, so
// put ⌘Tab back however we exit. Only SIGKILL gets past this.
static void RestoreOnExit(void) {
    [NSNotificationCenter.defaultCenter addObserverForName:NSApplicationWillTerminateNotification
                                                    object:nil
                                                     queue:nil
                                                usingBlock:^(NSNotification *note) {
                                                    SetNativeSwitcher(true);
                                                }];
    static dispatch_source_t sources[3];
    const int quit[] = {SIGTERM, SIGINT, SIGHUP};
    for (int i = 0; i < 3; i++) {
        // A handler rather than SIG_IGN, which key-binding commands would inherit.
        signal(quit[i], IgnoreSignal);
        sources[i] = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, (uintptr_t)quit[i], 0,
                                            dispatch_get_main_queue());
        dispatch_source_set_event_handler(sources[i], ^{ [NSApp terminate:nil]; });
        dispatch_resume(sources[i]);
    }
    const int crash[] = {SIGABRT, SIGSEGV, SIGBUS, SIGILL, SIGTRAP, SIGFPE};
    for (int i = 0; i < 6; i++) signal(crash[i], CrashHandler);
}

void mactab_native_switcher_disable(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{ RestoreOnExit(); });
    SetNativeSwitcher(false);
}
