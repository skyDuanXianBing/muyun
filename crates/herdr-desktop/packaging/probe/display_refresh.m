// No windows, agents, defaults or real services. Compile with:
// xcrun clang -fobjc-arc -fobjc-exceptions -framework WebKit -framework Foundation ...
#import "../../src/platform/macos/display_refresh.m"
#include <assert.h>

@interface Key : NSObject
@property(copy) NSString *key;
@end
@implementation Key
@end
@interface MissingSetter : NSObject
@end
@implementation MissingSetter
+ (NSArray *)_features { return @[]; }
@end
@interface WrongABI : MissingSetter
@end
@implementation WrongABI
- (void)_setEnabled:(double)value forFeature:(id)feature { abort(); }
@end
@interface Reject : MissingSetter
@end
@implementation Reject
+ (NSArray *)_features {
    Key *k = [Key new];
    k.key = preferenceKey;
    return @[[NSObject new], k];
}
- (void)_setEnabled:(BOOL)value forFeature:(id)feature {
    @throw [NSException exceptionWithName:@"test" reason:nil userInfo:nil];
}
@end
@interface OtherKey : Reject
@end
@implementation OtherKey
+ (NSArray *)_features {
    Key *k = [Key new];
    k.key = [preferenceKey stringByAppendingString:@"Changed"];
    return @[k];
}
- (void)_setEnabled:(BOOL)value forFeature:(id)feature { abort(); }
@end

int main(void) {
    @autoreleasepool {
        WKWebViewConfiguration *config = [WKWebViewConfiguration new];
        WKPreferences *original = config.preferences;
        for (Class cls in @[NSObject.class, MissingSetter.class, WrongABI.class,
                            OtherKey.class, Reject.class]) {
            assert(!configure(config, (Class<MuyunWebKitFeatures>)cls));
            assert(config.preferences == original);
        }
        puts("unchanged defaults: missing feature list, missing setter, incompatible ABI, other key, exception");
        muyun_prefer_display_refresh(config);
        if (config.preferences == original) {
            puts("system WebKit: unavailable, using default");
        } else {
            puts("system WebKit: applied display-following preference");
        }
    }
    return 0;
}
