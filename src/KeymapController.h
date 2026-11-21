#import <Cocoa/Cocoa.h>

// Global hotkeys → shell commands, configured in a TOML file:
//
//   ~/.config/mactab/config.toml   ($XDG_CONFIG_HOME/mactab/config.toml if set)
//
//   [[keymap]]
//   key = "f13"
//   command = "open -na Ghostty"
//
// Owns its own active keyboard tap (separate from the ⌘Tab tap) that swallows
// bound key-downs/key-ups. Call -start only once Accessibility-trusted (see
// AppDelegate).
NS_ASSUME_NONNULL_BEGIN

@interface KeymapController : NSObject
@property(nonatomic, readonly) NSString *configPath;
@property(nonatomic, readonly) NSUInteger bindingCount;
// Last load error (nil if the config loaded cleanly or doesn't exist).
@property(nonatomic, readonly, nullable) NSString *lastError;
- (BOOL)start;
- (void)reload;
// Writes a commented example config if none exists yet.
- (void)createExampleConfigIfMissing;
@end

NS_ASSUME_NONNULL_END
