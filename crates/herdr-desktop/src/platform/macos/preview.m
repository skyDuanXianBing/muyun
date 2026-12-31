// Loopback-only, unprivileged WebKit overlay. No configuration, cookie store,
// content controller, protocol handler or user script is shared with the shell.
#import <WebKit/WebKit.h>

static BOOL allowed(NSURL *url) {
    if (!url || url.user || url.password || url.absoluteString.length > 8192) return NO;
    NSURLComponents *parts = [NSURLComponents componentsWithURL:url resolvingAgainstBaseURL:YES];
    if (!parts || parts.user || parts.password || parts.port.unsignedLongLongValue > 65535) return NO;
    NSString *scheme = parts.scheme.lowercaseString;
    if (![scheme isEqual:@"http"] && ![scheme isEqual:@"https"]) return NO;
    NSString *host = parts.host.lowercaseString;
    if (![@[@"localhost", @"127.0.0.1", @"[::1]", @"::1"] containsObject:host]) return NO;
    // Also require a literal authority (no encoded delimiters, shortened IPv4,
    // backslashes, userinfo or parser-dependent port syntax).
    static NSRegularExpression *authority;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        authority = [NSRegularExpression regularExpressionWithPattern:@"^https?://(localhost|127\\.0\\.0\\.1|\\[::1\\])(:[0-9]+)?([/?#]|$)" options:NSRegularExpressionCaseInsensitive error:nil];
    });
    NSString *raw = url.absoluteString;
    return [authority firstMatchInString:raw options:0 range:NSMakeRange(0,raw.length)] != nil;
}

@interface MuyunPreview : NSObject <WKNavigationDelegate,WKUIDelegate>
@property(nonatomic,strong) WKWebView *view;
@property(nonatomic,weak) WKWebView *owner;
@property(nonatomic,copy) NSString *requested;
@property(nonatomic,copy) NSString *failure;
@property(nonatomic) BOOL rulesReady;
@property(nonatomic) BOOL stopped;
@end

@implementation MuyunPreview
- (void)emit {
    WKWebView *owner = self.owner;
    if (!owner || !self.requested) return;
    WKWebView *v = self.view;
    NSString *url = allowed(v.URL) ? v.URL.absoluteString : self.requested;
    NSMutableDictionary *data = [@{@"url":url, @"loading":(v.loading && !self.failure ? @YES : @NO), @"canBack":@(v.canGoBack), @"canForward":@(v.canGoForward)} mutableCopy];
    if (self.failure) data[@"error"] = self.failure;
    if (v.title.length && v.title.length <= 512) data[@"title"] = v.title;
    // The application receives structured data in its own page. No code is
    // ever injected into the untrusted view or interpolated from its response.
    [owner callAsyncJavaScript:@"window.hostReceive([{event:'web.state',data:state}])" arguments:@{@"state":data} inFrame:nil inContentWorld:WKContentWorld.pageWorld completionHandler:nil];
}
- (void)blockNavigation { self.failure = @"blocked"; [self emit]; }
- (void)load {
    if (!self.owner || !self.rulesReady || self.stopped || !self.requested) return;
    self.failure = nil;
    [self.view loadRequest:[NSURLRequest requestWithURL:[NSURL URLWithString:self.requested] cachePolicy:NSURLRequestReloadIgnoringLocalCacheData timeoutInterval:20]];
    [self emit];
}
- (void)prepare:(WKWebViewConfiguration *)configuration {
    configuration.websiteDataStore = WKWebsiteDataStore.nonPersistentDataStore;
    configuration.userContentController = [WKUserContentController new];
    configuration.preferences.javaScriptCanOpenWindowsAutomatically = NO;
    configuration.preferences.fraudulentWebsiteWarningEnabled = NO;
    self.view = [[WKWebView alloc] initWithFrame:NSZeroRect configuration:configuration];
    self.view.navigationDelegate = self;
    self.view.UIDelegate = self;
    self.view.hidden = YES;
    for (NSString *key in @[@"title",@"canGoBack",@"canGoForward",@"loading"]) {
        [self.view addObserver:self forKeyPath:key options:NSKeyValueObservingOptionNew context:NULL];
    }
    self.view.allowsLinkPreview = NO;
    [self.owner.superview addSubview:self.view];
    // Delegate callbacks alone can be too late for an HTTP redirect. Deny all
    // non-loopback loads in WebKit itself before starting the first request.
    NSMutableArray *rules = [NSMutableArray arrayWithObject:@{@"trigger":@{@"url-filter":@".*"},@"action":@{@"type":@"block"}}];
    // Content blockers support a smaller regex grammar (no alternation).
    for (NSString *host in @[@"localhost", @"127\\.0\\.0\\.1", @"\\[::1\\]"]) {
        NSString *pattern = [NSString stringWithFormat:@"^https?://%@(:[0-9]+)?/",host];
        [rules addObject:@{@"trigger":@{@"url-filter":pattern}, @"action":@{@"type":@"ignore-previous-rules"}}];
    }
    NSString *json = [[NSString alloc] initWithData:[NSJSONSerialization dataWithJSONObject:rules options:0 error:nil] encoding:NSUTF8StringEncoding];
    __weak MuyunPreview *weak = self;
    [WKContentRuleListStore.defaultStore compileContentRuleListForIdentifier:@"muyun-local-only-v1" encodedContentRuleList:json completionHandler:^(WKContentRuleList *list, NSError *err) {
        MuyunPreview *s = weak;
        if (!s.owner) return;
        if (!list || err) { NSLog(@"Loopback preview policy unavailable: %@",err.localizedDescription); [s blockNavigation]; return; }
        [s.view.configuration.userContentController addContentRuleList:list];
        s.rulesReady = YES;
        [s load];
    }];
}
- (void)observeValueForKeyPath:(NSString *)key ofObject:(id)object change:(NSDictionary *)change context:(void *)ctx {
    if (object == self.view) [self emit];
}
- (void)dealloc {
    for (NSString *key in @[@"title",@"canGoBack",@"canGoForward",@"loading"]) [self.view removeObserver:self forKeyPath:key];
}
- (void)webView:(WKWebView *)webView decidePolicyForNavigationAction:(WKNavigationAction *)action decisionHandler:(void (^)(WKNavigationActionPolicy))handler {
    BOOL pass = action.targetFrame && !action.shouldPerformDownload && allowed(action.request.URL);
    if (!pass) [self blockNavigation];
    else if (action.targetFrame.mainFrame) { self.failure = nil; self.requested = action.request.URL.absoluteString; }
    handler(pass ? WKNavigationActionPolicyAllow : WKNavigationActionPolicyCancel);
}
- (void)webView:(WKWebView *)webView decidePolicyForNavigationResponse:(WKNavigationResponse *)response decisionHandler:(void (^)(WKNavigationResponsePolicy))handler {
    NSString *disposition = [response.response isKindOfClass:NSHTTPURLResponse.class] ? [(NSHTTPURLResponse *)response.response valueForHTTPHeaderField:@"Content-Disposition"] : nil;
    BOOL pass = allowed(response.response.URL) && response.canShowMIMEType && ![disposition.lowercaseString containsString:@"attachment"];
    if (!pass) [self blockNavigation];
    handler(pass ? WKNavigationResponsePolicyAllow : WKNavigationResponsePolicyCancel);
}
- (void)webView:(WKWebView *)v didReceiveServerRedirectForProvisionalNavigation:(WKNavigation *)n {
    if (!allowed(v.URL)) { [v stopLoading]; [self blockNavigation]; }
}
- (void)webView:(WKWebView *)v didStartProvisionalNavigation:(WKNavigation *)n { [self emit]; }
- (void)webView:(WKWebView *)v didFinishNavigation:(WKNavigation *)n { [self emit]; }
- (void)webViewWebContentProcessDidTerminate:(WKWebView *)v { self.failure = @"failed"; [self emit]; }
- (void)fail:(NSError *)e {
    if (e.code == NSURLErrorCancelled || self.stopped || [self.failure isEqual:@"blocked"]) return;
    NSURL *url = e.userInfo[NSURLErrorFailingURLErrorKey];
    if (url && !allowed(url)) self.failure = @"blocked";
    else if (e.code == NSURLErrorTimedOut) self.failure = @"timeout";
    else if (e.code == NSURLErrorCannotConnectToHost || e.code == NSURLErrorCannotFindHost) self.failure = @"refused";
    else if (e.code <= NSURLErrorSecureConnectionFailed && e.code >= NSURLErrorClientCertificateRequired) self.failure = @"certificate";
    else self.failure = @"failed";
    [self emit];
}
- (void)webView:(WKWebView *)v didFailNavigation:(WKNavigation *)n withError:(NSError *)e { [self fail:e]; }
- (void)webView:(WKWebView *)v didFailProvisionalNavigation:(WKNavigation *)n withError:(NSError *)e { [self fail:e]; }
- (void)webView:(WKWebView *)v didReceiveAuthenticationChallenge:(NSURLAuthenticationChallenge *)challenge completionHandler:(void (^)(NSURLSessionAuthChallengeDisposition, NSURLCredential *))completion {
    BOOL tls = [challenge.protectionSpace.authenticationMethod isEqual:NSURLAuthenticationMethodServerTrust];
    completion(tls ? NSURLSessionAuthChallengePerformDefaultHandling : NSURLSessionAuthChallengeCancelAuthenticationChallenge,nil);
}
- (WKWebView *)webView:(WKWebView *)v createWebViewWithConfiguration:(WKWebViewConfiguration *)c forNavigationAction:(WKNavigationAction *)a windowFeatures:(WKWindowFeatures *)f { [self blockNavigation]; return nil; }
- (void)webView:(WKWebView *)v runOpenPanelWithParameters:(WKOpenPanelParameters *)p initiatedByFrame:(WKFrameInfo *)f completionHandler:(void (^)(NSArray<NSURL *> *))completion { completion(nil); }
- (void)webView:(WKWebView *)v requestMediaCapturePermissionForOrigin:(WKSecurityOrigin *)o initiatedByFrame:(WKFrameInfo *)f type:(WKMediaCaptureType)t decisionHandler:(void (^)(WKPermissionDecision))completion { completion(WKPermissionDecisionDeny); }
// macOS WebKit has no public location-grant API. Deny both delegate
// variants on systems that ask for a per-origin decision; never request
// location access on behalf of a local page.
- (void)_webView:(WKWebView *)view requestGeolocationPermissionForFrame:(WKFrameInfo *)frame decisionHandler:(void (^)(BOOL))completion { completion(NO); }
- (void)_webView:(WKWebView *)view requestGeolocationPermissionForOrigin:(WKSecurityOrigin *)origin initiatedByFrame:(WKFrameInfo *)frame decisionHandler:(void (^)(WKPermissionDecision))completion { completion(WKPermissionDecisionDeny); }
- (void)webView:(WKWebView *)v runJavaScriptAlertPanelWithMessage:(NSString *)m initiatedByFrame:(WKFrameInfo *)f completionHandler:(void (^)(void))completion { completion(); }
- (void)webView:(WKWebView *)v runJavaScriptConfirmPanelWithMessage:(NSString *)m initiatedByFrame:(WKFrameInfo *)f completionHandler:(void (^)(BOOL))completion { completion(NO); }
- (void)webView:(WKWebView *)v runJavaScriptTextInputPanelWithPrompt:(NSString *)p defaultText:(NSString *)t initiatedByFrame:(WKFrameInfo *)f completionHandler:(void (^)(NSString *))completion { completion(nil); }
@end

bool muyun_preview_allowed(NSString *value) { return allowed([NSURL URLWithString:value]); }
void *muyun_preview_new(WKWebView *owner, WKWebViewConfiguration *config) {
    MuyunPreview *preview = [MuyunPreview new];
    preview.owner = owner;
    [preview prepare:config];
    return (__bridge_retained void *)preview;
}
void muyun_preview_open(MuyunPreview *preview,NSString *url) {
    preview.requested = url;
    preview.stopped = NO;
    [preview load];
}
void muyun_preview_frame(MuyunPreview *preview,NSRect frame) {
    NSRect bounds = preview.owner.superview.bounds;
    if (!preview.owner.superview.isFlipped) frame.origin.y = NSHeight(bounds)-NSMaxY(frame);
    preview.view.frame = NSIntersectionRect(frame,bounds);
}
void muyun_preview_visible(MuyunPreview *preview,bool visible) { preview.view.hidden = !visible; }
void muyun_preview_go(MuyunPreview *preview,int action) {
    preview.stopped = action == 3;
    switch (action) {
        case 0: [preview.view goBack]; break;
        case 1: [preview.view goForward]; break;
        case 2: [preview load]; break;
        case 3: [preview.view stopLoading]; break;
    }
    [preview emit];
}
void muyun_preview_close(MuyunPreview *preview) {
    preview.owner = nil;
    preview.view.UIDelegate = nil;
    preview.view.navigationDelegate = nil;
    [preview.view stopLoading];
    [preview.view removeFromSuperview];
}
