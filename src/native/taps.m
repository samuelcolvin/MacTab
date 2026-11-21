#import <Cocoa/Cocoa.h>

#import "internal.h"

// Both taps are active session taps on the main run loop, so their callbacks
// (and hence the Rust handlers) always run on the main thread. Returning NULL
// swallows an event — swallowing the ⌘Tab keyDown is what keeps macOS's native
// switcher from appearing.

static CFMachPortRef gKeyTap, gMouseTap;

static bool InstallTap(CFMachPortRef *slot, CGEventMask mask, CGEventTapCallBack callback) {
    *slot = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap,
                             kCGEventTapOptionDefault,  // active: may consume
                             mask, callback, NULL);
    if (!*slot) return false;
    CFRunLoopSourceRef source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, *slot, 0);
    CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
    CFRelease(source);
    CGEventTapEnable(*slot, true);
    return true;
}

static CGEventRef KeyTapCallback(CGEventTapProxy proxy, CGEventType type, CGEventRef event,
                                 void *refcon) {
    MacTabKeyEvent ev = {0};
    switch (type) {
        case kCGEventTapDisabledByTimeout:
        case kCGEventTapDisabledByUserInput:
            // The system disables a tap whose callback runs too long — turn it
            // straight back on.
            if (gKeyTap) CGEventTapEnable(gKeyTap, true);
            return event;
        case kCGEventKeyDown: ev.kind = MacTabKeyDown; break;
        case kCGEventKeyUp: ev.kind = MacTabKeyUp; break;
        case kCGEventFlagsChanged: ev.kind = MacTabFlagsChanged; break;
        default: return event;
    }
    ev.keycode = (uint16_t)CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode);
    ev.flags = CGEventGetFlags(event);
    ev.autorepeat = CGEventGetIntegerValueField(event, kCGKeyboardEventAutorepeat) != 0;
    return gCallbacks.key_event(&ev) ? NULL : event;
}

bool mactab_key_tap_start(void) {
    return InstallTap(&gKeyTap,
                      CGEventMaskBit(kCGEventKeyDown) | CGEventMaskBit(kCGEventKeyUp) |
                          CGEventMaskBit(kCGEventFlagsChanged),
                      KeyTapCallback);
}

static CGEventRef MouseTapCallback(CGEventTapProxy proxy, CGEventType type, CGEventRef event,
                                   void *refcon) {
    MacTabMouseKind kind;
    CGEventType middle;
    switch (type) {
        case kCGEventTapDisabledByTimeout:
        case kCGEventTapDisabledByUserInput:
            if (gMouseTap) CGEventTapEnable(gMouseTap, true);
            return event;
        case kCGEventLeftMouseDown: kind = MacTabMouseLeftDown; middle = kCGEventOtherMouseDown; break;
        case kCGEventLeftMouseDragged: kind = MacTabMouseLeftDragged; middle = kCGEventOtherMouseDragged; break;
        case kCGEventLeftMouseUp: kind = MacTabMouseLeftUp; middle = kCGEventOtherMouseUp; break;
        default: return event;
    }
    if (gCallbacks.mouse_event(kind) == MacTabMouseToMiddle) {
        CGEventSetType(event, middle);
        CGEventSetIntegerValueField(event, kCGMouseEventButtonNumber, kCGMouseButtonCenter);
    }
    return event;
}

bool mactab_mouse_tap_start(void) {
    return InstallTap(&gMouseTap,
                      CGEventMaskBit(kCGEventLeftMouseDown) | CGEventMaskBit(kCGEventLeftMouseUp) |
                          CGEventMaskBit(kCGEventLeftMouseDragged),
                      MouseTapCallback);
}

void mactab_post_middle_click(void) {
    CGEventRef here = CGEventCreate(NULL);
    if (!here) return;
    CGPoint pos = CGEventGetLocation(here);
    CFRelease(here);
    for (int i = 0; i < 2; i++) {
        CGEventType type = i == 0 ? kCGEventOtherMouseDown : kCGEventOtherMouseUp;
        CGEventRef ev = CGEventCreateMouseEvent(NULL, type, pos, kCGMouseButtonCenter);
        if (!ev) return;
        CGEventSetIntegerValueField(ev, kCGMouseEventClickState, 1);
        CGEventPost(kCGHIDEventTap, ev);
        CFRelease(ev);
    }
}
