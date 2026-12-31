// Only the application page gets this subclass. A DOM event, a clipboard
// read, or a different WKWebView cannot mint or replay a folder drop.
#import <WebKit/WebKit.h>

@interface MuyunSidebarView : WKWebView
@property(nonatomic, copy) NSArray<NSString *> *pendingPaths;
@property(nonatomic) NSTimeInterval deadline;
@end

@implementation MuyunSidebarView
- (void)captureFolders:(NSPasteboard *)board {
        NSArray *urls = [board readObjectsForClasses:@[NSURL.class]
            options:@{NSPasteboardURLReadingFileURLsOnlyKey:@YES}];
        NSMutableArray *paths = [NSMutableArray array];
        for (NSURL *url in urls) {
            if (paths.count == 200) break;
            if (url.isFileURL && url.path.isAbsolutePath && url.path.length <= 4096)
                [paths addObject:url.path];
        }
        self.pendingPaths = paths;
        self.deadline = NSProcessInfo.processInfo.systemUptime + 3.0;
}

- (BOOL)performDragOperation:(id<NSDraggingInfo>)sender {
    self.pendingPaths = nil;
    if (sender.draggingDestinationWindow == self.window && !sender.draggingSource)
        [self captureFolders:sender.draggingPasteboard];
    BOOL accepted = [super performDragOperation:sender];
    if (!accepted) self.pendingPaths = nil;
    return accepted;
}
@end

void *muyun_sidebar_create(NSRect frame, WKWebViewConfiguration *config) {
    return (__bridge_retained void *)[[MuyunSidebarView alloc] initWithFrame:frame configuration:config];
}
void *muyun_take_drop(MuyunSidebarView *view) {
    NSArray *paths = view.pendingPaths;
    view.pendingPaths = nil;
    if (!paths.count || NSProcessInfo.processInfo.systemUptime > view.deadline) return NULL;
    NSData *data = [NSJSONSerialization dataWithJSONObject:paths options:0 error:nil];
    return (__bridge_retained void *)[[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
}
