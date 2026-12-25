#import <Cocoa/Cocoa.h>

#import "internal.h"

MacTabCallbacks gCallbacks;

@interface MacTabAppDelegate : NSObject <NSApplicationDelegate>
@property(nonatomic, strong) NSStatusItem *statusItem;
@property(nonatomic, strong) NSMenuItem *keymapStatus;
@end

@implementation MacTabAppDelegate

- (void)applicationDidFinishLaunching:(NSNotification *)note {
    [self setupStatusItem];
    [NSWorkspace.sharedWorkspace.notificationCenter
        addObserver:self
           selector:@selector(appActivated:)
               name:NSWorkspaceDidActivateApplicationNotification
             object:nil];
    gCallbacks.did_finish_launching();
}

- (void)appActivated:(NSNotification *)note {
    NSRunningApplication *app = note.userInfo[NSWorkspaceApplicationKey];
    gCallbacks.app_activated(app.bundleIdentifier.UTF8String ?: "",
                             app.localizedName.UTF8String ?: "");
}

- (void)setupStatusItem {
    self.statusItem = [[NSStatusBar systemStatusBar]
        statusItemWithLength:NSVariableStatusItemLength];

    NSImage *icon = [NSImage imageWithSystemSymbolName:@"rectangle.on.rectangle"
                             accessibilityDescription:@"MacTab"];
    icon.template = YES;  // adapts to light/dark menu bar
    self.statusItem.button.image = icon;
    self.statusItem.button.toolTip = @"MacTab — hold ⌘, tap Tab";

    NSMenu *menu = [[NSMenu alloc] init];
    NSMenuItem *hint = [[NSMenuItem alloc]
        initWithTitle:@"Hold ⌘, tap Tab to switch" action:nil keyEquivalent:@""];
    hint.enabled = NO;
    [menu addItem:hint];
    NSMenuItem *clickHint = [[NSMenuItem alloc]
        initWithTitle:@"Three-finger click in Chrome = middle click" action:nil keyEquivalent:@""];
    clickHint.enabled = NO;
    [menu addItem:clickHint];
    [menu addItem:[NSMenuItem separatorItem]];
    self.keymapStatus = [[NSMenuItem alloc] initWithTitle:@"Key bindings: not loaded"
                                                   action:nil keyEquivalent:@""];
    self.keymapStatus.enabled = NO;
    [menu addItem:self.keymapStatus];
    NSMenuItem *reload = [[NSMenuItem alloc]
        initWithTitle:@"Reload Config" action:@selector(reloadConfig:) keyEquivalent:@"r"];
    reload.target = self;
    [menu addItem:reload];
    NSMenuItem *openConfig = [[NSMenuItem alloc]
        initWithTitle:@"Open Config File" action:@selector(openConfig:) keyEquivalent:@""];
    openConfig.target = self;
    [menu addItem:openConfig];
    [menu addItem:[NSMenuItem separatorItem]];
    NSMenuItem *github = [[NSMenuItem alloc]
        initWithTitle:@"View at github.com/samuelcolvin/MacTab" action:@selector(openGitHub:) keyEquivalent:@""];
    github.target = self;
    [menu addItem:github];
    [menu addItem:[NSMenuItem separatorItem]];
    [menu addItemWithTitle:@"Quit MacTab"
                    action:@selector(terminate:)
             keyEquivalent:@"q"];
    self.statusItem.menu = menu;
}

- (void)reloadConfig:(id)sender {
    gCallbacks.reload_config();
}

- (void)openConfig:(id)sender {
    gCallbacks.open_config();
}

- (void)openGitHub:(id)sender {
    [[NSWorkspace sharedWorkspace]
        openURL:[NSURL URLWithString:@"https://github.com/samuelcolvin/MacTab"]];
}

@end

static MacTabAppDelegate *gDelegate;

void mactab_run(const MacTabCallbacks *callbacks) {
    gCallbacks = *callbacks;
    @autoreleasepool {
        NSApplication *app = [NSApplication sharedApplication];
        // Accessory app: no Dock icon, no menu bar — it just lives in the
        // background and reacts to the ⌘Tab hotkey.
        [app setActivationPolicy:NSApplicationActivationPolicyAccessory];
        gDelegate = [[MacTabAppDelegate alloc] init];
        app.delegate = gDelegate;
        [app run];
    }
    exit(0);
}

void mactab_log(const char *message) {
    // Not NSLog(@"%s"): that decodes the C string as MacRoman, mangling UTF-8.
    NSLog(@"%@", @(message) ?: @"<invalid UTF-8>");
}

bool mactab_ax_trusted(bool prompt) {
    if (!prompt) return AXIsProcessTrusted();
    NSDictionary *opts = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt: @YES};
    return AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)opts);
}

void mactab_after(double seconds, void (*fn)(void *ctx), void *ctx) {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(seconds * NSEC_PER_SEC)),
                   dispatch_get_main_queue(), ^{ fn(ctx); });
}

void mactab_frontmost_app(void (*sink)(void *ctx, const char *bundle_id, const char *name),
                          void *ctx) {
    NSRunningApplication *front = NSWorkspace.sharedWorkspace.frontmostApplication;
    if (!front) return;
    sink(ctx, front.bundleIdentifier.UTF8String ?: "", front.localizedName.UTF8String ?: "");
}

void mactab_tray_set_keymap_status(const char *title, const char *tooltip) {
    gDelegate.keymapStatus.title = @(title);
    gDelegate.keymapStatus.toolTip = @(tooltip);
}
