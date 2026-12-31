// Isolated AppKit pasteboard; no Finder automation or general clipboard access.
#import "../../src/platform/macos/folder_drop.m"
int main(void) {
    @autoreleasepool {
        [NSApplication.sharedApplication setActivationPolicy:NSApplicationActivationPolicyProhibited];
        MuyunSidebarView *v = (__bridge_transfer id)muyun_sidebar_create(NSMakeRect(0,0,300,300), [WKWebViewConfiguration new]);
        NSPasteboard *board = [NSPasteboard pasteboardWithUniqueName];
        NSURL *directory = [NSURL fileURLWithPath:NSTemporaryDirectory() isDirectory:YES];
        NSCAssert([board writeObjects:@[directory]], @"test pasteboard");
        [v captureFolders:board];
        NSString *paths = (__bridge_transfer id)muyun_take_drop(v);
        NSCAssert(paths && !muyun_take_drop(v), @"single use");
        [v captureFolders:board];
        v.deadline = 0;
        NSCAssert(!muyun_take_drop(v), @"deadline");
        [board releaseGlobally];
        puts("isolated pasteboard, single-use and expiry passed");
    }
}
