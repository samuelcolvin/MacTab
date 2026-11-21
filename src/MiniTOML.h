#import <Foundation/Foundation.h>

// A deliberately tiny TOML-subset parser — enough for MacTab's config, with no
// third-party dependency. Supports:
//   - comments (# ...), blank lines
//   - [table] and [[array.of.tables]] headers (single-level names only)
//   - key = value, with bare or quoted keys
//   - values: "basic strings" (\" \\ \n \t \r escapes), 'literal strings',
//     true/false, integers, floats, and single-line arrays of those
//     (e.g. ["a", "b"])
// Not supported (reported as an error): multi-line strings and arrays, inline
// tables, dotted keys, dates.
//
// Returns the document as nested NSDictionary / NSArray<NSDictionary> /
// NSString / NSNumber, or nil with *error set (message includes the line).
@interface MiniTOML : NSObject
+ (nullable NSDictionary *)parse:(nonnull NSString *)text
                           error:(NSError *_Nullable *_Nullable)error;
@end
