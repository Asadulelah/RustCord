// mac.m: what a trial on GitHub's Mac does with windows, the mouse and the screen.
//   clang -fobjc-arc -framework AppKit -framework ApplicationServices mac.m -o mac
//   mac windows PID | usage PID | move X Y | click X Y | size PID W H | place PID X Y | minimize PID 0/1 | full PID 0/1
//   mac hide PID 0/1 | front PID | cover X Y W H SECONDS | screen [retina]
//   mac display W H SECONDS : a made-up screen of W x H points and twice as many pixels (a MacBook's), as the main one
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#include <libproc.h>
#include <mach/mach_time.h>
#include <sys/resource.h>

// CoreGraphics' own made-up screens, which no header has.
@interface CGVirtualDisplayMode : NSObject
- (instancetype)initWithWidth:(NSUInteger)width height:(NSUInteger)height refreshRate:(CGFloat)rate;
@end
@interface CGVirtualDisplaySettings : NSObject
@property(retain, nonatomic) NSArray *modes;
@property(nonatomic) unsigned int hiDPI;
@end
@interface CGVirtualDisplayDescriptor : NSObject
@property(retain, nonatomic) dispatch_queue_t queue;
@property(retain, nonatomic) NSString *name;
@property(nonatomic) CGSize sizeInMillimeters;
@property(nonatomic) unsigned int maxPixelsWide, maxPixelsHigh, productID, vendorID, serialNum;
@property(nonatomic) CGPoint redPrimary, greenPrimary, bluePrimary, whitePoint;
@end
@interface CGVirtualDisplay : NSObject
@property(readonly, nonatomic) unsigned int displayID;
- (instancetype)initWithDescriptor:(CGVirtualDisplayDescriptor *)descriptor;
- (BOOL)applySettings:(CGVirtualDisplaySettings *)settings;
@end

static int display(unsigned w, unsigned h, double seconds) {
    CGVirtualDisplayDescriptor *d = [[NSClassFromString(@"CGVirtualDisplayDescriptor") alloc] init];
    if (!d) { printf("error: no made-up screens here\n"); return 1; }
    d.queue = dispatch_get_main_queue();
    d.name = @"MacBook";
    d.sizeInMillimeters = CGSizeMake(w * 0.2, h * 0.2);
    d.maxPixelsWide = 2 * w;
    d.maxPixelsHigh = 2 * h;
    d.productID = 0x1234;
    d.vendorID = 0x3456;
    d.serialNum = 1;
    // More colours than sRGB, as a MacBook's has.
    d.redPrimary = CGPointMake(0.680, 0.320);
    d.greenPrimary = CGPointMake(0.265, 0.690);
    d.bluePrimary = CGPointMake(0.150, 0.060);
    d.whitePoint = CGPointMake(0.3127, 0.3290);
    CGVirtualDisplay *v = [[NSClassFromString(@"CGVirtualDisplay") alloc] initWithDescriptor:d];
    CGVirtualDisplaySettings *s = [[NSClassFromString(@"CGVirtualDisplaySettings") alloc] init];
    s.hiDPI = 1;
    s.modes = @[ [[NSClassFromString(@"CGVirtualDisplayMode") alloc] initWithWidth:w height:h refreshRate:60] ];
    BOOL ok = v && [v applySettings:s];
    printf("made-up screen %u: %s\n", v.displayID, ok ? "on" : "error, refused");
    fflush(stdout);
    if (!ok) return 1;
    [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:1.5]];
    CGDirectDisplayID old = CGMainDisplayID();
    CGDisplayConfigRef c;
    CGBeginDisplayConfiguration(&c);
    CGConfigureDisplayOrigin(c, v.displayID, 0, 0);
    if (old != v.displayID) CGConfigureDisplayOrigin(c, old, (int32_t)w, 0);
    printf("as the main one: %d\n", CGCompleteDisplayConfiguration(c, kCGConfigureForSession));
    fflush(stdout);
    [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:seconds]];
    return 0;
}

static AXUIElementRef window(pid_t pid) {
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    CFTypeRef list = NULL;
    AXError e = AXUIElementCopyAttributeValue(app, kAXWindowsAttribute, &list);
    if (e || !list || !CFArrayGetCount(list)) {
        printf("no window for accessibility: error %d, trusted %d\n", e, AXIsProcessTrusted());
        exit(1);
    }
    return (AXUIElementRef)CFArrayGetValueAtIndex(list, 0);
}

static void mouse(CGEventType type, double x, double y) {
    CGEventRef e = CGEventCreateMouseEvent(NULL, type, CGPointMake(x, y), kCGMouseButtonLeft);
    CGEventPost(kCGHIDEventTap, e);
    CFRelease(e);
}

int main(int argc, char **argv) {
    @autoreleasepool {
        NSString *what = argc > 1 ? @(argv[1]) : @"";
        double n[8] = {0};
        for (int i = 2; i < argc && i < 10; i++) n[i - 2] = atof(argv[i]);
        pid_t pid = (pid_t)n[0];
        AXError e = 0;
        if ([what isEqual:@"windows"]) {
            NSArray *all = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionAll, kCGNullWindowID));
            for (NSDictionary *w in all) {
                if ([w[(id)kCGWindowOwnerPID] intValue] != pid) continue;
                CGRect r;
                CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)w[(id)kCGWindowBounds], &r);
                printf("%d %.0f %.0f %.0f %.0f %d %d\n", [w[(id)kCGWindowNumber] intValue], r.origin.x, r.origin.y, r.size.width, r.size.height,
                       [w[(id)kCGWindowIsOnscreen] boolValue], [w[(id)kCGWindowLayer] intValue]);
            }
        } else if ([what isEqual:@"usage"]) {
            // CPU ms, footprint MB, highest footprint MB, wake-ups, MB resident.
            struct rusage_info_v4 u;
            if (proc_pid_rusage(pid, RUSAGE_INFO_V4, (rusage_info_t *)&u)) { printf("gone\n"); return 1; }
            mach_timebase_info_data_t t;
            mach_timebase_info(&t);
            double ms = (double)(u.ri_user_time + u.ri_system_time) * t.numer / t.denom / 1e6;
            printf("%.0f %.1f %.1f %llu %.1f\n", ms, u.ri_phys_footprint / 1048576.0, u.ri_lifetime_max_phys_footprint / 1048576.0,
                   u.ri_pkg_idle_wkups + u.ri_interrupt_wkups, u.ri_resident_size / 1048576.0);
        } else if ([what isEqual:@"move"]) {
            mouse(kCGEventMouseMoved, n[0], n[1]);
        } else if ([what isEqual:@"click"]) {
            mouse(kCGEventMouseMoved, n[0], n[1]);
            usleep(80000);
            mouse(kCGEventLeftMouseDown, n[0], n[1]);
            usleep(80000);
            mouse(kCGEventLeftMouseUp, n[0], n[1]);
        } else if ([what isEqual:@"size"]) {
            CGSize s = CGSizeMake(n[1], n[2]);
            e = AXUIElementSetAttributeValue(window(pid), kAXSizeAttribute, AXValueCreate(kAXValueCGSizeType, &s));
        } else if ([what isEqual:@"place"]) {
            CGPoint p = CGPointMake(n[1], n[2]);
            e = AXUIElementSetAttributeValue(window(pid), kAXPositionAttribute, AXValueCreate(kAXValueCGPointType, &p));
        } else if ([what isEqual:@"minimize"]) {
            e = AXUIElementSetAttributeValue(window(pid), kAXMinimizedAttribute, n[1] ? kCFBooleanTrue : kCFBooleanFalse);
        } else if ([what isEqual:@"full"]) {
            e = AXUIElementSetAttributeValue(window(pid), CFSTR("AXFullScreen"), n[1] ? kCFBooleanTrue : kCFBooleanFalse);
        } else if ([what isEqual:@"hide"] || [what isEqual:@"front"]) {
            NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
            BOOL ok = [what isEqual:@"hide"] && n[1] ? [app hide] : ([app unhide], [app activateWithOptions:NSApplicationActivateAllWindows]);
            printf("%s: %d\n", what.UTF8String, ok);
        } else if ([what isEqual:@"cover"]) {
            // A window over everything there, which hides what is behind it.
            [NSApplication sharedApplication];
            [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
            CGFloat height = NSScreen.screens[0].frame.size.height;
            NSRect r = NSMakeRect(n[0], height - n[1] - n[3], n[2], n[3]);
            NSWindow *w = [[NSWindow alloc] initWithContentRect:r styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO];
            w.backgroundColor = NSColor.orangeColor;
            w.opaque = YES;
            w.level = NSFloatingWindowLevel;
            [w orderFrontRegardless];
            NSDate *end = [NSDate dateWithTimeIntervalSinceNow:n[4]];
            while (end.timeIntervalSinceNow > 0) {
                NSEvent *ev = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:end inMode:NSDefaultRunLoopMode dequeue:YES];
                if (ev) [NSApp sendEvent:ev];
            }
        } else if ([what isEqual:@"display"]) {
            return display((unsigned)n[0], (unsigned)n[1], n[2]);
        } else if ([what isEqual:@"screen"]) {
            CGDirectDisplayID d = CGMainDisplayID();
            NSDictionary *o = @{ (__bridge NSString *)kCGDisplayShowDuplicateLowResolutionModes : @YES };
            NSArray *all = CFBridgingRelease(CGDisplayCopyAllDisplayModes(d, (__bridge CFDictionaryRef)o));
            CGDisplayModeRef best = NULL;
            for (id x in all) {
                CGDisplayModeRef m = (__bridge CGDisplayModeRef)x;
                size_t w = CGDisplayModeGetWidth(m), pw = CGDisplayModeGetPixelWidth(m);
                if (pw == 2 * w && (!best || w > CGDisplayModeGetWidth(best))) best = m;
            }
            if (argc > 2) printf("retina: %s\n", best ? (CGDisplaySetDisplayMode(d, best, NULL) ? "refused" : "on") : "no such mode");
            CGDisplayModeRef now = CGDisplayCopyDisplayMode(d);
            printf("screen %zux%zu points, %zux%zu pixels, %lu modes, trusted %d\n", CGDisplayModeGetWidth(now), CGDisplayModeGetHeight(now),
                   CGDisplayModeGetPixelWidth(now), CGDisplayModeGetPixelHeight(now), (unsigned long)all.count, AXIsProcessTrusted());
        } else {
            printf("what?\n");
            return 1;
        }
        if (e) printf("%s: error %d, trusted %d\n", what.UTF8String, e, AXIsProcessTrusted());
        return e ? 1 : 0;
    }
}
