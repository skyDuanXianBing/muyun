#import <AppKit/AppKit.h>
#import <UserNotifications/UserNotifications.h>

// UserNotifications raises on unbundled command line tools and test probes.
static UNUserNotificationCenter *center(void) {
    if (!NSBundle.mainBundle.bundleIdentifier.length || ![NSBundle.mainBundle.bundlePath.pathExtension isEqual:@"app"]) return nil;
    return UNUserNotificationCenter.currentNotificationCenter;
}

@interface MuyunNotifications : NSObject <UNUserNotificationCenterDelegate>
@end
static MuyunNotifications *coordinator;
static NSString *clicked;
@implementation MuyunNotifications
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions))completion {
    completion(UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionList);
}
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
 didReceiveNotificationResponse:(UNNotificationResponse *)response
          withCompletionHandler:(void (^)(void))completion {
    if ([response.actionIdentifier isEqual:UNNotificationDefaultActionIdentifier]) {
        NSString *session = response.notification.request.content.userInfo[@"session"];
        dispatch_async(dispatch_get_main_queue(), ^{
            if (![session isKindOfClass:NSString.class]) return;
            @synchronized (coordinator) { clicked = session; }
            [NSApp activateIgnoringOtherApps:YES];
            [NSApp.mainWindow makeKeyAndOrderFront:nil];
        });
    }
    completion();
}
@end

void muyun_notify_install(void) {
    if (!coordinator) {
        coordinator = [MuyunNotifications new];
        center().delegate = coordinator;
    }
}
void *muyun_notify_take(void) {
    @autoreleasepool {
        @synchronized (coordinator) {
            NSString *value = clicked;
            clicked = nil;
            return (__bridge_retained void *)value;
        }
    }
}
// Called on a dedicated settings worker, never the main or catalog thread.
int muyun_notify_permission(bool enable) {
    @autoreleasepool {
        UNUserNotificationCenter *c = center();
        if (!c) return 0;
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        __block int permission = 0;
        [c getNotificationSettingsWithCompletionHandler:^(UNNotificationSettings *s) {
            if (s.authorizationStatus == UNAuthorizationStatusNotDetermined && enable) {
                [c requestAuthorizationWithOptions:UNAuthorizationOptionAlert completionHandler:^(BOOL granted,NSError *err) {
                    permission = err ? -1 : (granted ? 1 : 2);
                    dispatch_semaphore_signal(sem);
                }];
            } else {
                if (s.authorizationStatus == UNAuthorizationStatusDenied) permission = 2;
                else if (s.authorizationStatus != UNAuthorizationStatusNotDetermined) permission = 1;
                dispatch_semaphore_signal(sem);
            }
        }];
        if (dispatch_semaphore_wait(sem,dispatch_time(DISPATCH_TIME_NOW,(enable ? 60 : 3)*NSEC_PER_SEC))) return -1;
        return permission;
    }
}
void muyun_notify_send(const char *session,const char *title,const char *subtitle) {
    @autoreleasepool {
        UNUserNotificationCenter *c = center();
        if (!c) return;
        UNMutableNotificationContent *content = [UNMutableNotificationContent new];
        content.title = @(title);
        content.subtitle = @(subtitle);
        content.userInfo = @{@"session": @(session)};
        [c addNotificationRequest:[UNNotificationRequest requestWithIdentifier:@(session) content:content trigger:nil] withCompletionHandler:nil];
    }
}
void muyun_badge(size_t count) {
    dispatch_async(dispatch_get_main_queue(), ^{
        NSApp.dockTile.badgeLabel = count ? @(count).stringValue : nil;
    });
}
void muyun_notify_settings(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        [NSWorkspace.sharedWorkspace openURL:[NSURL URLWithString:@"x-apple.systempreferences:com.apple.Notifications-Settings.extension"]];
    });
}
