#import "KeymapController.h"
#import "MiniTOML.h"

#import <Carbon/Carbon.h>

// Only these modifier bits take part in matching. In particular the fn
// (SecondaryFn) and NumericPad bits are ignored: macOS sets fn on F-key and
// arrow-key events by itself, so requiring an exact match would break them.
static const CGEventFlags kModifierMask = kCGEventFlagMaskCommand |
                                          kCGEventFlagMaskShift |
                                          kCGEventFlagMaskControl |
                                          kCGEventFlagMaskAlternate;

@interface KeyBinding : NSObject
@property(nonatomic, assign) CGKeyCode keycode;
@property(nonatomic, assign) CGEventFlags modifiers;  // subset of kModifierMask
@property(nonatomic, copy) NSString *spec;            // as written, for logs
@property(nonatomic, copy) NSString *command;
// Bundle IDs or app names (lowercased) where this binding is inactive: the key
// passes through untouched when one of them is frontmost.
@property(nonatomic, copy) NSSet<NSString *> *excludeApps;
@end
@implementation KeyBinding
@end

@interface KeymapController () {
    CFMachPortRef _tap;
    CFRunLoopSourceRef _runLoopSource;
}
@property(nonatomic, copy) NSArray<KeyBinding *> *bindings;
// Keycodes whose key-down we swallowed, so we swallow the matching key-up too
// (even if the modifiers changed in between).
@property(nonatomic, strong) NSMutableIndexSet *swallowedKeys;
@property(nonatomic, readwrite, nullable) NSString *lastError;
- (CGEventRef)handleEventOfType:(CGEventType)type event:(CGEventRef)event;
@end

static CGEventRef KeymapTapCallback(CGEventTapProxy proxy, CGEventType type,
                                    CGEventRef event, void *refcon) {
    KeymapController *self = (__bridge KeymapController *)refcon;
    return [self handleEventOfType:type event:event];
}

static NSDictionary<NSString *, NSNumber *> *KeyNames(void) {
    static NSDictionary *names;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        names = @{
            @"a": @(kVK_ANSI_A), @"b": @(kVK_ANSI_B), @"c": @(kVK_ANSI_C),
            @"d": @(kVK_ANSI_D), @"e": @(kVK_ANSI_E), @"f": @(kVK_ANSI_F),
            @"g": @(kVK_ANSI_G), @"h": @(kVK_ANSI_H), @"i": @(kVK_ANSI_I),
            @"j": @(kVK_ANSI_J), @"k": @(kVK_ANSI_K), @"l": @(kVK_ANSI_L),
            @"m": @(kVK_ANSI_M), @"n": @(kVK_ANSI_N), @"o": @(kVK_ANSI_O),
            @"p": @(kVK_ANSI_P), @"q": @(kVK_ANSI_Q), @"r": @(kVK_ANSI_R),
            @"s": @(kVK_ANSI_S), @"t": @(kVK_ANSI_T), @"u": @(kVK_ANSI_U),
            @"v": @(kVK_ANSI_V), @"w": @(kVK_ANSI_W), @"x": @(kVK_ANSI_X),
            @"y": @(kVK_ANSI_Y), @"z": @(kVK_ANSI_Z),
            @"0": @(kVK_ANSI_0), @"1": @(kVK_ANSI_1), @"2": @(kVK_ANSI_2),
            @"3": @(kVK_ANSI_3), @"4": @(kVK_ANSI_4), @"5": @(kVK_ANSI_5),
            @"6": @(kVK_ANSI_6), @"7": @(kVK_ANSI_7), @"8": @(kVK_ANSI_8),
            @"9": @(kVK_ANSI_9),
            @"f1": @(kVK_F1),   @"f2": @(kVK_F2),   @"f3": @(kVK_F3),
            @"f4": @(kVK_F4),   @"f5": @(kVK_F5),   @"f6": @(kVK_F6),
            @"f7": @(kVK_F7),   @"f8": @(kVK_F8),   @"f9": @(kVK_F9),
            @"f10": @(kVK_F10), @"f11": @(kVK_F11), @"f12": @(kVK_F12),
            @"f13": @(kVK_F13), @"f14": @(kVK_F14), @"f15": @(kVK_F15),
            @"f16": @(kVK_F16), @"f17": @(kVK_F17), @"f18": @(kVK_F18),
            @"f19": @(kVK_F19), @"f20": @(kVK_F20),
            @"space": @(kVK_Space), @"tab": @(kVK_Tab),
            @"return": @(kVK_Return), @"enter": @(kVK_Return),
            @"escape": @(kVK_Escape), @"esc": @(kVK_Escape),
            @"delete": @(kVK_Delete), @"backspace": @(kVK_Delete),
            @"forwarddelete": @(kVK_ForwardDelete),
            @"home": @(kVK_Home), @"end": @(kVK_End),
            @"pageup": @(kVK_PageUp), @"pagedown": @(kVK_PageDown),
            @"left": @(kVK_LeftArrow), @"right": @(kVK_RightArrow),
            @"up": @(kVK_UpArrow), @"down": @(kVK_DownArrow),
            @"section": @(kVK_ISO_Section), @"§": @(kVK_ISO_Section),
            @"grave": @(kVK_ANSI_Grave), @"`": @(kVK_ANSI_Grave),
            @"minus": @(kVK_ANSI_Minus), @"-": @(kVK_ANSI_Minus),
            @"equal": @(kVK_ANSI_Equal), @"=": @(kVK_ANSI_Equal),
            @"[": @(kVK_ANSI_LeftBracket), @"]": @(kVK_ANSI_RightBracket),
            @";": @(kVK_ANSI_Semicolon), @"'": @(kVK_ANSI_Quote),
            @",": @(kVK_ANSI_Comma), @".": @(kVK_ANSI_Period),
            @"/": @(kVK_ANSI_Slash), @"\\": @(kVK_ANSI_Backslash),
        };
    });
    return names;
}

// Parses "f13", "cmd+shift+k", "ctrl+alt+space" ... Returns nil + *err on failure.
static KeyBinding *ParseKeySpec(NSString *spec, NSString **err) {
    NSArray<NSString *> *parts = [spec.lowercaseString componentsSeparatedByString:@"+"];
    CGEventFlags mods = 0;
    for (NSUInteger i = 0; i + 1 < parts.count; i++) {
        NSString *m = [parts[i] stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
        if ([@[@"cmd", @"command", @"⌘"] containsObject:m]) mods |= kCGEventFlagMaskCommand;
        else if ([@[@"shift", @"⇧"] containsObject:m]) mods |= kCGEventFlagMaskShift;
        else if ([@[@"ctrl", @"control", @"⌃"] containsObject:m]) mods |= kCGEventFlagMaskControl;
        else if ([@[@"alt", @"opt", @"option", @"⌥"] containsObject:m]) mods |= kCGEventFlagMaskAlternate;
        else {
            *err = [NSString stringWithFormat:@"unknown modifier '%@' in key \"%@\"", m, spec];
            return nil;
        }
    }
    NSString *keyName = [parts.lastObject stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
    NSNumber *code = KeyNames()[keyName];
    if (!code) {
        *err = [NSString stringWithFormat:@"unknown key '%@' in key \"%@\"", keyName, spec];
        return nil;
    }
    KeyBinding *b = [KeyBinding new];
    b.keycode = (CGKeyCode)code.unsignedShortValue;
    b.modifiers = mods;
    b.spec = spec;
    return b;
}

static NSString *const kExampleConfig =
    @"# MacTab config. Reload from the menu bar item after editing.\n"
    @"#\n"
    @"# Each [[keymap]] binds a key to a shell command, run via your login shell\n"
    @"# (so your PATH applies). `key` is an optional set of modifiers\n"
    @"# (cmd, shift, ctrl, alt) and a key name joined with '+', e.g. \"f13\",\n"
    @"# \"cmd+shift+t\", \"ctrl+alt+space\". Optional `exclude_apps` lists bundle IDs\n"
    @"# or app names where the key is left alone, e.g. [\"com.mitchellh.ghostty\"].\n"
    @"\n"
    @"[[keymap]]\n"
    @"key = \"f13\"\n"
    @"command = \"open -na Ghostty\"\n"
    @"\n"
    @"[[keymap]]\n"
    @"key = \"f14\"\n"
    @"command = \"open -na Ghostty --args -e ssh samuel-mbp\"\n";

@implementation KeymapController

- (instancetype)init {
    if ((self = [super init])) {
        _swallowedKeys = [NSMutableIndexSet indexSet];
        _bindings = @[];
        NSString *base = NSProcessInfo.processInfo.environment[@"XDG_CONFIG_HOME"];
        if (base.length == 0) base = [NSHomeDirectory() stringByAppendingPathComponent:@".config"];
        _configPath = [[base stringByAppendingPathComponent:@"mactab"]
            stringByAppendingPathComponent:@"config.toml"];
    }
    return self;
}

- (NSUInteger)bindingCount {
    return self.bindings.count;
}

- (BOOL)start {
    [self reload];

    _tap = CGEventTapCreate(kCGSessionEventTap,
                            kCGHeadInsertEventTap,
                            kCGEventTapOptionDefault,  // active: may consume
                            CGEventMaskBit(kCGEventKeyDown) | CGEventMaskBit(kCGEventKeyUp),
                            KeymapTapCallback,
                            (__bridge void *)self);
    if (!_tap) {
        NSLog(@"[Keymap] Failed to create event tap — is Accessibility permission granted?");
        return NO;
    }
    _runLoopSource = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, _tap, 0);
    CFRunLoopAddSource(CFRunLoopGetMain(), _runLoopSource, kCFRunLoopCommonModes);
    CGEventTapEnable(_tap, true);
    return YES;
}

- (void)reload {
    NSError *readErr = nil;
    NSString *text = [NSString stringWithContentsOfFile:self.configPath
                                               encoding:NSUTF8StringEncoding
                                                  error:&readErr];
    if (!text) {
        self.bindings = @[];
        if ([NSFileManager.defaultManager fileExistsAtPath:self.configPath]) {
            self.lastError = readErr.localizedDescription;
            NSLog(@"[Keymap] Can't read %@: %@", self.configPath, self.lastError);
        } else {
            self.lastError = nil;
            NSLog(@"[Keymap] No config at %@ — no key bindings.", self.configPath);
        }
        return;
    }

    NSError *parseErr = nil;
    NSDictionary *doc = [MiniTOML parse:text error:&parseErr];
    if (!doc) {
        // Keep the previous bindings so a typo mid-edit doesn't drop them all.
        self.lastError = parseErr.localizedDescription;
        NSLog(@"[Keymap] %@: %@ (keeping previous bindings)", self.configPath, self.lastError);
        return;
    }

    id entries = doc[@"keymap"] ?: @[];
    if (![entries isKindOfClass:[NSArray class]]) {
        self.lastError = @"'keymap' must be written as [[keymap]] entries";
        NSLog(@"[Keymap] %@: %@ (keeping previous bindings)", self.configPath, self.lastError);
        return;
    }

    NSMutableArray<KeyBinding *> *bindings = [NSMutableArray array];
    NSMutableArray<NSString *> *problems = [NSMutableArray array];
    NSUInteger idx = 0;
    for (NSDictionary *entry in entries) {
        idx++;
        id key = entry[@"key"], command = entry[@"command"];
        if (![key isKindOfClass:[NSString class]] || ![command isKindOfClass:[NSString class]]) {
            [problems addObject:[NSString stringWithFormat:
                @"keymap #%lu needs string 'key' and 'command'", (unsigned long)idx]];
            continue;
        }
        NSString *err = nil;
        KeyBinding *b = ParseKeySpec(key, &err);
        if (!b) {
            [problems addObject:[NSString stringWithFormat:@"keymap #%lu: %@", (unsigned long)idx, err]];
            continue;
        }
        b.command = command;
        id exclude = entry[@"exclude_apps"] ?: @[];
        if ([exclude isKindOfClass:[NSString class]]) exclude = @[exclude];
        NSMutableSet *apps = [NSMutableSet set];
        BOOL ok = [exclude isKindOfClass:[NSArray class]];
        for (id app in (ok ? exclude : @[])) {
            if (![app isKindOfClass:[NSString class]]) { ok = NO; break; }
            [apps addObject:[app lowercaseString]];
        }
        if (!ok) {
            [problems addObject:[NSString stringWithFormat:
                @"keymap #%lu: 'exclude_apps' must be a list of strings", (unsigned long)idx]];
            continue;
        }
        b.excludeApps = apps;
        [bindings addObject:b];
        NSLog(@"[Keymap] %@ → %@%@", b.spec, b.command,
              apps.count ? [NSString stringWithFormat:@" (except in %@)",
                               [apps.allObjects componentsJoinedByString:@", "]] : @"");
    }
    self.bindings = bindings;
    self.lastError = problems.count ? [problems componentsJoinedByString:@"; "] : nil;
    if (self.lastError) NSLog(@"[Keymap] %@: %@", self.configPath, self.lastError);
    NSLog(@"[Keymap] Loaded %lu binding(s) from %@", (unsigned long)bindings.count, self.configPath);
}

- (void)createExampleConfigIfMissing {
    NSFileManager *fm = NSFileManager.defaultManager;
    if ([fm fileExistsAtPath:self.configPath]) return;
    [fm createDirectoryAtPath:self.configPath.stringByDeletingLastPathComponent
  withIntermediateDirectories:YES attributes:nil error:nil];
    NSError *err = nil;
    if (![kExampleConfig writeToFile:self.configPath atomically:YES
                            encoding:NSUTF8StringEncoding error:&err]) {
        NSLog(@"[Keymap] Couldn't write example config: %@", err.localizedDescription);
    }
}

- (CGEventRef)handleEventOfType:(CGEventType)type event:(CGEventRef)event {
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        if (_tap) CGEventTapEnable(_tap, true);
        return event;
    }

    CGKeyCode keycode = (CGKeyCode)CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode);

    if (type == kCGEventKeyUp) {
        if ([self.swallowedKeys containsIndex:keycode]) {
            [self.swallowedKeys removeIndex:keycode];
            return NULL;
        }
        return event;
    }
    if (type != kCGEventKeyDown) return event;

    CGEventFlags mods = CGEventGetFlags(event) & kModifierMask;
    for (KeyBinding *b in self.bindings) {
        if (b.keycode != keycode || b.modifiers != mods) continue;
        if (b.excludeApps.count && [self frontmostAppIsIn:b.excludeApps]) continue;
        [self.swallowedKeys addIndex:keycode];
        // Holding the key auto-repeats; swallow those but run only once.
        if (!CGEventGetIntegerValueField(event, kCGKeyboardEventAutorepeat)) {
            NSString *command = b.command, *spec = b.spec;
            // Spawn off the tap callback so a slow fork can't stall the tap.
            dispatch_async(dispatch_get_main_queue(), ^{
                [KeymapController runCommand:command forKey:spec];
            });
        }
        return NULL;
    }
    return event;
}

- (BOOL)frontmostAppIsIn:(NSSet<NSString *> *)apps {
    NSRunningApplication *front = NSWorkspace.sharedWorkspace.frontmostApplication;
    NSString *bundleID = front.bundleIdentifier.lowercaseString;
    NSString *name = front.localizedName.lowercaseString;
    return (bundleID && [apps containsObject:bundleID]) || (name && [apps containsObject:name]);
}

+ (void)runCommand:(NSString *)command forKey:(NSString *)spec {
    // A login shell (-l) picks up the user's PATH from .zprofile etc, which
    // matters when MacTab is started by launchd with a bare environment.
    NSString *shell = NSProcessInfo.processInfo.environment[@"SHELL"];
    if (shell.length == 0) shell = @"/bin/zsh";
    NSTask *task = [NSTask new];
    task.executableURL = [NSURL fileURLWithPath:shell];
    task.arguments = @[@"-l", @"-c", command];
    task.currentDirectoryURL = [NSURL fileURLWithPath:NSHomeDirectory()];
    task.standardInput = [NSFileHandle fileHandleWithNullDevice];
    task.terminationHandler = ^(NSTask *t) {
        if (t.terminationStatus != 0) {
            NSLog(@"[Keymap] %@: `%@` exited with status %d", spec, command, t.terminationStatus);
        }
    };
    NSError *err = nil;
    if (![task launchAndReturnError:&err]) {
        NSLog(@"[Keymap] %@: failed to run `%@`: %@", spec, command, err.localizedDescription);
    }
}

@end
