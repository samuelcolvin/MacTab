#import <Cocoa/Cocoa.h>

#import "internal.h"

static const CGFloat kRowHeight = 44.0;
static const CGFloat kIconSize = 32.0;
static const CGFloat kPadding = 12.0;
static const CGFloat kPanelWidth = 560.0;
static const CGFloat kCornerRadius = 16.0;

@interface PanelRow : NSObject
@property(nonatomic, copy) NSString *title;
@property(nonatomic, strong) NSImage *icon;  // may be nil
@end
@implementation PanelRow
@end

#pragma mark - Content view (custom drawn)

@interface SwitcherContentView : NSView
@property(nonatomic, strong) NSArray<PanelRow *> *rows;
@property(nonatomic, assign) NSInteger selectedIndex;
@end

@implementation SwitcherContentView

- (BOOL)isFlipped { return YES; }  // rows drawn top-to-bottom

- (void)drawRect:(NSRect)dirtyRect {
    // Rounded translucent background.
    NSBezierPath *bg = [NSBezierPath bezierPathWithRoundedRect:self.bounds
                                                       xRadius:kCornerRadius
                                                       yRadius:kCornerRadius];
    [[NSColor colorWithWhite:0.12 alpha:0.92] setFill];
    [bg fill];

    NSDictionary *titleAttrs = @{
        NSFontAttributeName: [NSFont systemFontOfSize:14 weight:NSFontWeightMedium],
        NSForegroundColorAttributeName: [NSColor colorWithWhite:0.95 alpha:1.0],
    };
    NSDictionary *selAttrs = @{
        NSFontAttributeName: [NSFont systemFontOfSize:14 weight:NSFontWeightSemibold],
        NSForegroundColorAttributeName: [NSColor whiteColor],
    };

    // Empty state: no windows on this Space.
    if (self.rows.count == 0) {
        NSString *msg = @"No windows";
        NSDictionary *emptyAttrs = @{
            NSFontAttributeName: [NSFont systemFontOfSize:14 weight:NSFontWeightMedium],
            NSForegroundColorAttributeName: [NSColor colorWithWhite:0.6 alpha:1.0],
        };
        NSSize sz = [msg sizeWithAttributes:emptyAttrs];
        NSPoint p = NSMakePoint((self.bounds.size.width - sz.width) / 2.0,
                                (self.bounds.size.height - sz.height) / 2.0);
        [msg drawAtPoint:p withAttributes:emptyAttrs];
        return;
    }

    for (NSInteger i = 0; i < (NSInteger)self.rows.count; i++) {
        PanelRow *r = self.rows[i];
        CGFloat y = kPadding + i * kRowHeight;
        NSRect row = NSMakeRect(kPadding, y, kPanelWidth - 2 * kPadding, kRowHeight);

        if (i == self.selectedIndex) {
            NSBezierPath *hl = [NSBezierPath bezierPathWithRoundedRect:row xRadius:10 yRadius:10];
            [[NSColor colorWithRed:0.20 green:0.48 blue:0.98 alpha:0.90] setFill];
            [hl fill];
        }

        CGFloat iconY = y + (kRowHeight - kIconSize) / 2.0;
        NSRect iconRect = NSMakeRect(row.origin.x + 8, iconY, kIconSize, kIconSize);
        if (r.icon) {
            [r.icon drawInRect:iconRect
                      fromRect:NSZeroRect
                     operation:NSCompositingOperationSourceOver
                      fraction:1.0
                respectFlipped:YES
                         hints:nil];
        }

        NSRect textRect = NSMakeRect(iconRect.origin.x + kIconSize + 12, y,
                                     row.size.width - kIconSize - 40, kRowHeight);
        NSDictionary *attrs = (i == self.selectedIndex) ? selAttrs : titleAttrs;
        NSSize sz = [r.title sizeWithAttributes:attrs];
        NSPoint tp = NSMakePoint(textRect.origin.x, y + (kRowHeight - sz.height) / 2.0);
        // Truncate manually by clipping.
        [NSGraphicsContext saveGraphicsState];
        [NSBezierPath clipRect:textRect];
        [r.title drawAtPoint:tp withAttributes:attrs];
        [NSGraphicsContext restoreGraphicsState];
    }
}

@end

#pragma mark - Panel

// A borderless, non-activating floating panel that lists windows and
// highlights the current selection. It never becomes key, so it does not
// disturb the front app while ⌘ is held.
@interface SwitcherPanel : NSPanel
@property(nonatomic, strong) SwitcherContentView *list;
@end

@implementation SwitcherPanel

- (instancetype)init {
    self = [super initWithContentRect:NSMakeRect(0, 0, kPanelWidth, 100)
                            styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
                              backing:NSBackingStoreBuffered
                                defer:NO];
    if (self) {
        self.floatingPanel = YES;
        self.level = NSPopUpMenuWindowLevel;
        self.opaque = NO;
        self.backgroundColor = [NSColor clearColor];
        self.hasShadow = YES;
        self.hidesOnDeactivate = NO;
        self.becomesKeyOnlyIfNeeded = YES;
        self.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
                                  NSWindowCollectionBehaviorTransient |
                                  NSWindowCollectionBehaviorIgnoresCycle;

        _list = [[SwitcherContentView alloc] initWithFrame:self.contentView.bounds];
        _list.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        [self.contentView addSubview:_list];
    }
    return self;
}

// Never steal key/main focus from the app being switched away from.
- (BOOL)canBecomeKeyWindow { return NO; }
- (BOOL)canBecomeMainWindow { return NO; }

@end

static SwitcherPanel *gPanel;

void mactab_panel_show(const MacTabPanelRow *rows, size_t count, long selected) {
    if (!gPanel) gPanel = [[SwitcherPanel alloc] init];

    NSMutableArray<PanelRow *> *list = [NSMutableArray arrayWithCapacity:count];
    NSMutableDictionary<NSNumber *, NSImage *> *icons = [NSMutableDictionary dictionary];
    for (size_t i = 0; i < count; i++) {
        PanelRow *r = [PanelRow new];
        r.title = @(rows[i].title);
        NSImage *icon = icons[@(rows[i].pid)];
        if (!icon) {
            icon = [NSRunningApplication runningApplicationWithProcessIdentifier:rows[i].pid].icon;
            if (icon) icons[@(rows[i].pid)] = icon;
        }
        r.icon = icon;
        [list addObject:r];
    }
    gPanel.list.rows = list;
    gPanel.list.selectedIndex = selected;

    // Empty list still reserves one row's worth of height for the message.
    NSUInteger nrows = MAX(count, (size_t)1);
    CGFloat height = 2 * kPadding + nrows * kRowHeight;
    NSRect frame = NSMakeRect(0, 0, kPanelWidth, height);

    // Show on the display under the cursor — the same display the window list
    // was filtered to. mainScreen would follow keyboard focus, which can be on
    // another display.
    NSScreen *screen = [NSScreen mainScreen];
    NSPoint mouse = [NSEvent mouseLocation];
    for (NSScreen *s in [NSScreen screens]) {
        if (NSMouseInRect(mouse, s.frame, NO)) {
            screen = s;
            break;
        }
    }
    NSRect vis = screen.visibleFrame;
    frame.origin.x = vis.origin.x + (vis.size.width - kPanelWidth) / 2.0;
    frame.origin.y = vis.origin.y + (vis.size.height - height) / 2.0;

    [gPanel setFrame:frame display:YES];
    [gPanel.list setNeedsDisplay:YES];
    [gPanel orderFrontRegardless];
}

void mactab_panel_select(long selected) {
    gPanel.list.selectedIndex = selected;
    [gPanel.list setNeedsDisplay:YES];
}

void mactab_panel_hide(void) {
    [gPanel orderOut:nil];
}
