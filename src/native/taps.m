#import <Cocoa/Cocoa.h>

#import "internal.h"

// An active session tap on the main run loop, so its callback (and hence the
// Rust handler) always runs on the main thread. It exists only while Rust wants
// it: macOS reports any app holding a tap as accessing the mouse.

static CFMachPortRef gMouseTap;
static CFRunLoopSourceRef gMouseSource;

static CGEventRef MouseTapCallback(CGEventTapProxy proxy, CGEventType type, CGEventRef event,
                                   void *refcon) {
    MacTabMouseKind kind;
    CGEventType middle;
    switch (type) {
        // The system disables a tap whose callback runs too long — turn it
        // straight back on.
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
    if (gMouseTap) return true;
    gMouseTap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap,
                                 kCGEventTapOptionDefault,  // active: may rewrite
                                 CGEventMaskBit(kCGEventLeftMouseDown) |
                                     CGEventMaskBit(kCGEventLeftMouseUp) |
                                     CGEventMaskBit(kCGEventLeftMouseDragged),
                                 MouseTapCallback, NULL);
    if (!gMouseTap) return false;
    gMouseSource = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, gMouseTap, 0);
    CFRunLoopAddSource(CFRunLoopGetMain(), gMouseSource, kCFRunLoopCommonModes);
    CGEventTapEnable(gMouseTap, true);
    return true;
}

void mactab_mouse_tap_stop(void) {
    if (!gMouseTap) return;
    CGEventTapEnable(gMouseTap, false);
    CFRunLoopRemoveSource(CFRunLoopGetMain(), gMouseSource, kCFRunLoopCommonModes);
    CFMachPortInvalidate(gMouseTap);
    CFRelease(gMouseSource);
    CFRelease(gMouseTap);
    gMouseSource = NULL;
    gMouseTap = NULL;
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
