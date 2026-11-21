#import "MiniTOML.h"

static NSError *TOMLError(NSUInteger line, NSString *msg) {
    return [NSError errorWithDomain:@"MiniTOML"
                               code:1
                           userInfo:@{NSLocalizedDescriptionKey:
                                          [NSString stringWithFormat:@"line %lu: %@",
                                                                     (unsigned long)line, msg]}];
}

static BOOL IsBareKeyChar(unichar c) {
    return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
           (c >= '0' && c <= '9') || c == '_' || c == '-';
}

// Scans a quoted string starting at s[*i] (which must be ' or "). On success
// advances *i past the closing quote and returns the unescaped value.
static NSString *ScanString(NSString *s, NSUInteger *i, NSString **err) {
    unichar quote = [s characterAtIndex:*i];
    BOOL literal = (quote == '\'');
    NSMutableString *out = [NSMutableString string];
    NSUInteger n = s.length;
    for (NSUInteger j = *i + 1; j < n; j++) {
        unichar c = [s characterAtIndex:j];
        if (c == quote) {
            *i = j + 1;
            return out;
        }
        if (!literal && c == '\\') {
            if (++j >= n) break;
            unichar e = [s characterAtIndex:j];
            switch (e) {
                case 'n': [out appendString:@"\n"]; break;
                case 't': [out appendString:@"\t"]; break;
                case 'r': [out appendString:@"\r"]; break;
                case '"': [out appendString:@"\""]; break;
                case '\\': [out appendString:@"\\"]; break;
                default:
                    *err = [NSString stringWithFormat:@"unsupported escape \\%C", e];
                    return nil;
            }
            continue;
        }
        [out appendFormat:@"%C", c];
    }
    *err = @"unterminated string (multi-line strings are not supported)";
    return nil;
}

static void SkipSpace(NSString *s, NSUInteger *i) {
    while (*i < s.length) {
        unichar c = [s characterAtIndex:*i];
        if (c != ' ' && c != '\t') break;
        (*i)++;
    }
}

// After a value/header: only whitespace or a comment may follow.
static BOOL AtLineEnd(NSString *s, NSUInteger i) {
    SkipSpace(s, &i);
    return i >= s.length || [s characterAtIndex:i] == '#';
}

static NSString *ScanKey(NSString *s, NSUInteger *i, NSString **err) {
    if (*i >= s.length) { *err = @"expected a key"; return nil; }
    unichar c = [s characterAtIndex:*i];
    if (c == '"' || c == '\'') return ScanString(s, i, err);
    NSUInteger start = *i;
    while (*i < s.length && IsBareKeyChar([s characterAtIndex:*i])) (*i)++;
    if (*i == start) { *err = @"expected a key"; return nil; }
    return [s substringWithRange:NSMakeRange(start, *i - start)];
}

static id ScanValue(NSString *s, NSUInteger *i, NSString **err) {
    if (*i >= s.length) { *err = @"expected a value"; return nil; }
    unichar c = [s characterAtIndex:*i];
    if (c == '[') {
        NSMutableArray *arr = [NSMutableArray array];
        (*i)++;
        for (;;) {
            SkipSpace(s, i);
            if (*i >= s.length) { *err = @"unterminated array (multi-line arrays are not supported)"; return nil; }
            if ([s characterAtIndex:*i] == ']') { (*i)++; return arr; }
            id v = ScanValue(s, i, err);
            if (!v) return nil;
            [arr addObject:v];
            SkipSpace(s, i);
            if (*i < s.length && [s characterAtIndex:*i] == ',') { (*i)++; continue; }
            if (*i < s.length && [s characterAtIndex:*i] == ']') { (*i)++; return arr; }
            *err = @"expected ',' or ']' in array";
            return nil;
        }
    }
    if (c == '"' || c == '\'') {
        if ([s length] >= *i + 3 &&
            [[s substringWithRange:NSMakeRange(*i, 3)] isEqualToString:
                 [NSString stringWithFormat:@"%C%C%C", c, c, c]]) {
            *err = @"multi-line strings are not supported";
            return nil;
        }
        return ScanString(s, i, err);
    }
    // Bare token up to whitespace / comment.
    NSUInteger start = *i;
    while (*i < s.length) {
        unichar d = [s characterAtIndex:*i];
        if (d == ' ' || d == '\t' || d == '#' || d == ',' || d == ']') break;
        (*i)++;
    }
    NSString *tok = [s substringWithRange:NSMakeRange(start, *i - start)];
    if ([tok isEqualToString:@"true"]) return @YES;
    if ([tok isEqualToString:@"false"]) return @NO;
    NSScanner *sc = [NSScanner scannerWithString:[tok stringByReplacingOccurrencesOfString:@"_"
                                                                                withString:@""]];
    long long ll;
    double d;
    if ([sc scanLongLong:&ll] && sc.isAtEnd) return @(ll);
    sc.scanLocation = 0;
    if ([sc scanDouble:&d] && sc.isAtEnd) return @(d);
    *err = [NSString stringWithFormat:@"unsupported value '%@'", tok];
    return nil;
}

@implementation MiniTOML

+ (NSDictionary *)parse:(NSString *)text error:(NSError **)error {
    NSMutableDictionary *root = [NSMutableDictionary dictionary];
    NSMutableDictionary *current = root;
    NSArray<NSString *> *lines =
        [text componentsSeparatedByCharactersInSet:[NSCharacterSet newlineCharacterSet]];

    for (NSUInteger ln = 0; ln < lines.count; ln++) {
        NSString *line = lines[ln];
        NSUInteger lineNo = ln + 1;
        NSUInteger i = 0;
        NSString *err = nil;
        SkipSpace(line, &i);
        if (i >= line.length || [line characterAtIndex:i] == '#') continue;

        if ([line characterAtIndex:i] == '[') {
            BOOL isArray = (i + 1 < line.length && [line characterAtIndex:i + 1] == '[');
            i += isArray ? 2 : 1;
            SkipSpace(line, &i);
            NSString *name = ScanKey(line, &i, &err);
            if (!name) { if (error) *error = TOMLError(lineNo, err); return nil; }
            SkipSpace(line, &i);
            NSString *close = isArray ? @"]]" : @"]";
            if (i + close.length > line.length ||
                ![[line substringWithRange:NSMakeRange(i, close.length)] isEqualToString:close]) {
                if (error) *error = TOMLError(lineNo, @"malformed table header (dotted names are not supported)");
                return nil;
            }
            i += close.length;
            if (!AtLineEnd(line, i)) {
                if (error) *error = TOMLError(lineNo, @"unexpected text after table header");
                return nil;
            }
            id existing = root[name];
            NSMutableDictionary *table = [NSMutableDictionary dictionary];
            if (isArray) {
                if (existing && ![existing isKindOfClass:[NSMutableArray class]]) {
                    if (error) *error = TOMLError(lineNo, [NSString stringWithFormat:@"'%@' is not an array of tables", name]);
                    return nil;
                }
                NSMutableArray *arr = existing ?: [NSMutableArray array];
                [arr addObject:table];
                root[name] = arr;
            } else {
                if (existing) {
                    if (error) *error = TOMLError(lineNo, [NSString stringWithFormat:@"table '%@' defined twice", name]);
                    return nil;
                }
                root[name] = table;
            }
            current = table;
            continue;
        }

        NSString *key = ScanKey(line, &i, &err);
        if (!key) { if (error) *error = TOMLError(lineNo, err); return nil; }
        SkipSpace(line, &i);
        if (i >= line.length || [line characterAtIndex:i] != '=') {
            if (error) *error = TOMLError(lineNo, @"expected '=' (dotted keys are not supported)");
            return nil;
        }
        i++;
        SkipSpace(line, &i);
        id value = ScanValue(line, &i, &err);
        if (!value) { if (error) *error = TOMLError(lineNo, err); return nil; }
        if (!AtLineEnd(line, i)) {
            if (error) *error = TOMLError(lineNo, @"unexpected text after value");
            return nil;
        }
        if (current[key]) {
            if (error) *error = TOMLError(lineNo, [NSString stringWithFormat:@"duplicate key '%@'", key]);
            return nil;
        }
        current[key] = value;
    }
    return root;
}

@end
