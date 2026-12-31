#import <Foundation/Foundation.h>
#import <ImageIO/ImageIO.h>

// Metadata only: never allocate the decoded bitmap in the host.
int muyun_original_image(const uint8_t *bytes, size_t len) {
    @autoreleasepool {
        NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:len freeWhenDone:NO];
        NSDictionary *opts = @{(__bridge NSString *)kCGImageSourceShouldCache: @NO};
        CGImageSourceRef source = CGImageSourceCreateWithData((__bridge CFDataRef)data,
                                                             (__bridge CFDictionaryRef)opts);
        if (!source) return 0;
        int result = 0;
        @try {
            if (CGImageSourceGetCount(source) == 1 && CGImageSourceGetStatus(source) == kCGImageStatusComplete) {
                NSDictionary *properties = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(source, 0, (__bridge CFDictionaryRef)opts));
                uint64_t w = [properties[(__bridge NSString *)kCGImagePropertyPixelWidth] unsignedLongLongValue];
                uint64_t h = [properties[(__bridge NSString *)kCGImagePropertyPixelHeight] unsignedLongLongValue];
                if (w && h) result = w > 40000000 / h ? 2 : 1;
            }
        } @catch (__unused id e) { result = 0; }
        @finally { CFRelease(source); }
        return result;
    }
}
