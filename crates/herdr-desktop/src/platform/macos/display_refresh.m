// WebKit SPI, deliberately isolated here. No preference domain is written.
// Never let a missing selector, an ABI change or an Objective-C exception
// prevent a window from opening on a different version of macOS.
#import <WebKit/WebKit.h>
#import <os/log.h>

@protocol MuyunWebKitFeatures
+ (id)_features;
- (NSString *)key;
- (void)_setEnabled:(BOOL)enabled forFeature:(id)feature;
@end

static NSString *const preferenceKey = @"PreferPageRenderingUpdatesNear60FPSEnabled";

static BOOL returnsObject(id receiver, SEL selector) {
    if (![receiver respondsToSelector:selector]) return NO;
    NSMethodSignature *signature = [receiver methodSignatureForSelector:selector];
    return signature.numberOfArguments == 2 && signature.methodReturnType[0] == '@';
}

static BOOL configure(WKWebViewConfiguration *config, Class<MuyunWebKitFeatures> cls) {
    @try {
        SEL setter = @selector(_setEnabled:forFeature:);
        if (!returnsObject(cls, @selector(_features))) return NO;
        id features = [cls _features];
        if (![features isKindOfClass:NSArray.class] && ![features isKindOfClass:NSSet.class])
            return NO;

        // Configure a fresh object and install only on success. A throwing
        // setter cannot leave the original configuration partially changed.
        WKPreferences<MuyunWebKitFeatures> *prefs = [(id)cls new];
        if (![prefs respondsToSelector:setter]) return NO;
        NSMethodSignature *sig = [prefs methodSignatureForSelector:setter];
        if (sig.numberOfArguments != 4 || sig.methodReturnType[0] != 'v' ||
            strcmp([sig getArgumentTypeAtIndex:2], @encode(BOOL)) != 0 ||
            [sig getArgumentTypeAtIndex:3][0] != '@') return NO;

        for (id feature in features) {
            if (!returnsObject(feature, @selector(key))) continue;
            id key = [(id<MuyunWebKitFeatures>)feature key];
            if (![key isKindOfClass:NSString.class] || ![key isEqualToString:preferenceKey])
                continue;
            [prefs _setEnabled:NO forFeature:feature];
            config.preferences = prefs;
            return YES;
        }
    } @catch (__unused id exception) {
        return NO;
    }
    return NO;
}

void muyun_prefer_display_refresh(WKWebViewConfiguration *config) {
    if (!configure(config, (Class<MuyunWebKitFeatures>)WKPreferences.class)) {
        static dispatch_once_t logged;
        dispatch_once(&logged, ^{
            os_log(OS_LOG_DEFAULT, "Muyun: display refresh preference unavailable; using WebKit defaults");
        });
    }
}
