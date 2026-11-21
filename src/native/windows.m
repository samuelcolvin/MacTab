#import <Cocoa/Cocoa.h>

#import "PrivateAPI.h"
#import "internal.h"

// Maps window bounds to the display the window is (mostly) on. kCGWindowBounds
// and CGDisplayBounds share the same global top-left-origin coordinate space,
// so no conversion is needed. Returns kCGNullDirectDisplay if nothing matches.
static CGDirectDisplayID DisplayForBounds(CGRect bounds) {
    CGDirectDisplayID display = kCGNullDirectDisplay;
    uint32_t count = 0;
    CGPoint center = CGPointMake(CGRectGetMidX(bounds), CGRectGetMidY(bounds));
    // The call succeeds even when the point lies on no display (count == 0,
    // display left untouched), so success alone isn't enough — require count == 1.
    if (CGGetDisplaysWithPoint(center, 1, &display, &count) == kCGErrorSuccess && count == 1) {
        return display;
    }
    // Center off every display (window straddling an edge, partly dragged
    // off-screen, …) — settle for any display the window intersects.
    if (CGGetDisplaysWithRect(bounds, 1, &display, &count) == kCGErrorSuccess && count == 1) {
        return display;
    }
    return kCGNullDirectDisplay;
}

uint32_t mactab_cursor_display(void) {
    // CGEventCreate(NULL) reads the cursor location with no extra permissions,
    // in the same global top-left-origin coordinates as CGGetDisplaysWithPoint.
    CGEventRef e = CGEventCreate(NULL);
    if (!e) return kCGNullDirectDisplay;
    CGPoint cursor = CGEventGetLocation(e);
    CFRelease(e);
    CGDirectDisplayID display = kCGNullDirectDisplay;
    uint32_t count = 0;
    if (CGGetDisplaysWithPoint(cursor, 1, &display, &count) == kCGErrorSuccess && count == 1) {
        return display;
    }
    return kCGNullDirectDisplay;
}

void mactab_list_windows(void (*sink)(void *ctx, const MacTabWindow *window), void *ctx) {
    // kCGWindowListOptionOnScreenOnly restricts results to the windows that are
    // currently on screen — i.e. the current Space — with no private APIs.
    // The array comes back in front-to-back z-order.
    CFArrayRef raw = CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID);
    if (!raw) return;

    NSMutableDictionary<NSNumber *, NSString *> *names = [NSMutableDictionary dictionary];
    CFIndex count = CFArrayGetCount(raw);
    for (CFIndex i = 0; i < count; i++) {
        NSDictionary *info = (__bridge NSDictionary *)CFArrayGetValueAtIndex(raw, i);

        CGRect bounds = CGRectZero;
        CFDictionaryRef boundsDict = (__bridge CFDictionaryRef)info[(__bridge NSString *)kCGWindowBounds];
        if (boundsDict) CGRectMakeWithDictionaryRepresentation(boundsDict, &bounds);

        pid_t pid = (pid_t)[info[(__bridge NSString *)kCGWindowOwnerPID] intValue];
        int layer = [info[(__bridge NSString *)kCGWindowLayer] intValue];
        NSNumber *alpha = info[(__bridge NSString *)kCGWindowAlpha];

        // Prefer the app's localized name; cache it per pid.
        NSString *appName = names[@(pid)];
        if (!appName && layer == 0) {
            NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
            appName = app.localizedName.length ? app.localizedName
                                               : (info[(__bridge NSString *)kCGWindowOwnerName] ?: @"");
            names[@(pid)] = appName;
        }

        MacTabWindow w = {
            .window_id = (uint32_t)[info[(__bridge NSString *)kCGWindowNumber] unsignedIntValue],
            .pid = pid,
            .layer = layer,
            .alpha = alpha ? alpha.doubleValue : 1.0,
            .width = bounds.size.width,
            .height = bounds.size.height,
            // Only layer-0 windows are candidates; skip the display lookup otherwise.
            .display = layer == 0 ? DisplayForBounds(bounds) : kCGNullDirectDisplay,
            .app_name = (appName ?: (NSString *)info[(__bridge NSString *)kCGWindowOwnerName] ?: @"").UTF8String,
            .title = ((NSString *)info[(__bridge NSString *)kCGWindowName] ?: @"").UTF8String,
        };
        sink(ctx, &w);
    }
    CFRelease(raw);
}

void mactab_window_titles(pid_t pid, const uint32_t *ids, size_t count,
                          void (*sink)(void *ctx, uint32_t window_id, const char *title),
                          void *ctx) {
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    if (!app) return;
    // Synchronous into the target app, on the main thread (which also services
    // the event taps) — a beachballed app must fail fast, not stall input.
    AXUIElementSetMessagingTimeout(app, 0.1);

    CFArrayRef axWindows = NULL;
    if (AXUIElementCopyAttributeValue(app, kAXWindowsAttribute, (CFTypeRef *)&axWindows) ==
            kAXErrorSuccess &&
        axWindows) {
        CFIndex n = CFArrayGetCount(axWindows);
        for (CFIndex i = 0; i < n; i++) {
            AXUIElementRef axWin = (AXUIElementRef)CFArrayGetValueAtIndex(axWindows, i);
            CGWindowID wid = kCGNullWindowID;
            if (_AXUIElementGetWindow(axWin, &wid) != kAXErrorSuccess) continue;
            BOOL wanted = NO;
            for (size_t j = 0; j < count; j++) wanted = wanted || ids[j] == wid;
            if (!wanted) continue;
            CFTypeRef title = NULL;
            if (AXUIElementCopyAttributeValue(axWin, kAXTitleAttribute, &title) == kAXErrorSuccess &&
                title) {
                if (CFGetTypeID(title) == CFStringGetTypeID()) {
                    sink(ctx, wid, ((__bridge NSString *)title).UTF8String ?: "");
                }
                CFRelease(title);
            }
        }
    }
    if (axWindows) CFRelease(axWindows);
    CFRelease(app);
}

void mactab_raise_window(pid_t pid, uint32_t window_id) {
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    if (!app) return;
    // Cap how long each AX call waits on the target app. The default is several
    // seconds; a beachballed app should fail fast rather than hang the raise.
    AXUIElementSetMessagingTimeout(app, 0.25);

    CFArrayRef axWindows = NULL;
    AXUIElementRef target = NULL;
    if (AXUIElementCopyAttributeValue(app, kAXWindowsAttribute, (CFTypeRef *)&axWindows) ==
            kAXErrorSuccess &&
        axWindows) {
        CFIndex n = CFArrayGetCount(axWindows);
        for (CFIndex i = 0; i < n; i++) {
            AXUIElementRef candidate = (AXUIElementRef)CFArrayGetValueAtIndex(axWindows, i);
            CGWindowID wid = kCGNullWindowID;
            if (_AXUIElementGetWindow(candidate, &wid) == kAXErrorSuccess && wid == window_id) {
                target = candidate;
                CFRetain(target);
                break;
            }
        }
    }

    // Activate the owning app first, then raise the specific window so it
    // becomes key rather than just some other window of that app.
    NSRunningApplication *running = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
    [running activateWithOptions:NSApplicationActivateIgnoringOtherApps];

    if (target) {
        AXUIElementPerformAction(target, kAXRaiseAction);
        AXUIElementSetAttributeValue(target, kAXMainAttribute, kCFBooleanTrue);
        CFRelease(target);
    }
    if (axWindows) CFRelease(axWindows);
    CFRelease(app);
}
