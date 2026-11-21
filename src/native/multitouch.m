#import <Cocoa/Cocoa.h>
#import <IOKit/IOKitLib.h>
#import <dlfcn.h>

#import "internal.h"

// Finger counts and positions from the private MultitouchSupport framework
// (loaded with dlopen). Each contact frame arrives on a background thread and
// is forwarded to Rust as (finger count, centroid, timestamp); the gesture
// logic lives in src/middle_click.rs.

typedef CFTypeRef MTDeviceRef;
typedef int (*MTContactCallback)(MTDeviceRef device, const void *touches, int numTouches,
                                 double timestamp, int frame);

// One touch. The layout is undocumented; this is the one used by MiddleClick
// and other long-lived tools. Only the normalized position (0..1) is read.
typedef struct { float x, y; } MTPoint;
typedef struct { MTPoint pos, vel; } MTVector;
typedef struct {
    int frame;
    double timestamp;
    int identifier, state, fingerId, handId;
    MTVector normalized;
    float size;
    int zero1;
    float angle, majorAxis, minorAxis;
    MTVector mm;
    int zero2[2];
    float unk2;
} MTTouch;
_Static_assert(sizeof(MTTouch) == 96, "unexpected MTTouch layout");

static CFArrayRef (*MTDeviceCreateList)(void);
static void (*MTRegisterContactFrameCallback)(MTDeviceRef, MTContactCallback);
static void (*MTUnregisterContactFrameCallback)(MTDeviceRef, MTContactCallback);
static void (*MTDeviceStart)(MTDeviceRef, int);
static void (*MTDeviceStop)(MTDeviceRef);

static BOOL LoadMultitouch(void) {
    static BOOL loaded;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        void *h = dlopen("/System/Library/PrivateFrameworks/MultitouchSupport.framework/"
                         "MultitouchSupport", RTLD_LAZY);
        if (!h) return;
        MTDeviceCreateList = dlsym(h, "MTDeviceCreateList");
        MTRegisterContactFrameCallback = dlsym(h, "MTRegisterContactFrameCallback");
        MTUnregisterContactFrameCallback = dlsym(h, "MTUnregisterContactFrameCallback");
        MTDeviceStart = dlsym(h, "MTDeviceStart");
        MTDeviceStop = dlsym(h, "MTDeviceStop");
        loaded = MTDeviceCreateList && MTRegisterContactFrameCallback &&
                 MTUnregisterContactFrameCallback && MTDeviceStart && MTDeviceStop;
    });
    return loaded;
}

static int ContactFrame(MTDeviceRef device, const void *touches, int n, double timestamp,
                        int frame) {
    float cx = 0, cy = 0;
    if (n > 0 && touches) {
        const MTTouch *t = touches;
        for (int i = 0; i < n; i++) {
            cx += t[i].normalized.pos.x;
            cy += t[i].normalized.pos.y;
        }
        cx /= n;
        cy /= n;
    }
    gCallbacks.touch_frame(n, cx, cy, timestamp);
    return 0;
}

// Owns the device list and the wake / device-arrival observers.
@interface MultitouchWatcher : NSObject {
    CFArrayRef _devices;
    IONotificationPortRef _ioPort;
    io_iterator_t _ioIterator;
}
- (int)registerDevices;
- (void)devicesChanged;
@end

static void DevicesMatched(void *refcon, io_iterator_t it) {
    BOOL any = NO;
    io_object_t o;
    while ((o = IOIteratorNext(it))) {
        IOObjectRelease(o);
        any = YES;
    }
    if (any) [(__bridge MultitouchWatcher *)refcon devicesChanged];
}

@implementation MultitouchWatcher

// (Re)register the contact callback on every multitouch device.
- (int)registerDevices {
    if (_devices) {
        for (CFIndex i = 0; i < CFArrayGetCount(_devices); i++) {
            MTDeviceRef dev = CFArrayGetValueAtIndex(_devices, i);
            MTUnregisterContactFrameCallback(dev, ContactFrame);
            MTDeviceStop(dev);
        }
        CFRelease(_devices);
        _devices = NULL;
    }
    // Stale devices may never report their fingers lifting.
    gCallbacks.touch_reset();

    _devices = MTDeviceCreateList();
    if (!_devices) return 0;
    CFIndex n = CFArrayGetCount(_devices);
    for (CFIndex i = 0; i < n; i++) {
        MTDeviceRef dev = CFArrayGetValueAtIndex(_devices, i);
        MTRegisterContactFrameCallback(dev, ContactFrame);
        MTDeviceStart(dev, 0);
    }
    return (int)n;
}

- (void)reregister {
    int n = [self registerDevices];
    mactab_log([NSString stringWithFormat:@"[MiddleClick] Re-registered %d multitouch device(s)", n].UTF8String);
}

// Multitouch device handles go stale across sleep and when a Magic Trackpad
// connects, so re-register on either event.
- (void)watchDevices {
    [[NSWorkspace sharedWorkspace].notificationCenter
        addObserver:self
           selector:@selector(devicesChanged)
               name:NSWorkspaceDidWakeNotification
             object:nil];

    _ioPort = IONotificationPortCreate(MACH_PORT_NULL);
    CFRunLoopAddSource(CFRunLoopGetMain(), IONotificationPortGetRunLoopSource(_ioPort),
                       kCFRunLoopCommonModes);
    if (IOServiceAddMatchingNotification(_ioPort, kIOFirstMatchNotification,
                                         IOServiceMatching("AppleMultitouchDevice"),
                                         DevicesMatched, (__bridge void *)self,
                                         &_ioIterator) == KERN_SUCCESS) {
        // Drain the devices present at launch; this arms the notification.
        io_object_t o;
        while ((o = IOIteratorNext(_ioIterator))) IOObjectRelease(o);
    }
}

// Debounced: wake and device arrival tend to come in bursts.
- (void)devicesChanged {
    [NSObject cancelPreviousPerformRequestsWithTarget:self
                                             selector:@selector(reregister)
                                               object:nil];
    [self performSelector:@selector(reregister) withObject:nil afterDelay:1.0];
}

@end

static MultitouchWatcher *gWatcher;

int mactab_multitouch_start(void) {
    if (!LoadMultitouch()) return -1;
    if (!gWatcher) {
        gWatcher = [MultitouchWatcher new];
        [gWatcher watchDevices];
    }
    return [gWatcher registerDevices];
}
