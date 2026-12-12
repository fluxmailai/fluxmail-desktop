// Capture-only macOS window routing for the GPUI shell. native/scripts/capture.sh loads it into
// a development build with DYLD_INSERT_LIBRARIES; release bundles never include it.
// Adapted from the godot-virtual-capture skill's helper.
#import <Cocoa/Cocoa.h>
#import <CoreGraphics/CoreGraphics.h>
#import <objc/runtime.h>
#include <unistd.h>

// CGVirtualDisplay is a private macOS API. Resolve its classes at runtime so
// an unsupported macOS version fails before Fluxmail can open a window.
@interface NSObject (FluxmailCaptureVirtualDisplay)
- (instancetype)initWithDescriptor:(id)descriptor;
- (instancetype)initWithWidth:(NSUInteger)width height:(NSUInteger)height refreshRate:(double)rate;
- (BOOL)applySettings:(id)settings;
- (CGDirectDisplayID)displayID;
@end

static id captureDisplay;
static CGDirectDisplayID captureID;
static CGDirectDisplayID originalMain;
static NSRect captureRect;
static pid_t initialFrontmost;
static int activationCount;
static int windowRoutes;
static dispatch_source_t watchdog;
static IMP originalInit;
static IMP originalFrame;
static IMP originalPolicy;
static IMP originalBehavior;

static void fail(const char *message) {
    fprintf(stderr, "capture: %s\n", message);
    fflush(stderr);
    // Release a display made before the failure. Left to the process exit, macOS can keep it
    // until the user logs out.
    captureDisplay = nil;
    _exit(78);
}

static void replace(Class cls, SEL selector, IMP replacement, IMP *previous) {
    Method method = class_getInstanceMethod(cls, selector);
    if (!method) fail("This macOS version lacks a required window method.");
    if (previous) *previous = method_getImplementation(method);
    class_replaceMethod(cls, selector, replacement, method_getTypeEncoding(method));
}

static void ignore(id self, SEL selector) {}
static void ignoreObject(id self, SEL selector, id argument) {}
static void ignoreBool(id self, SEL selector, BOOL argument) {}
static BOOL never(id self, SEL selector) { return NO; }
static BOOL policy(id self, SEL selector, NSApplicationActivationPolicy requested) {
    return ((BOOL (*)(id, SEL, NSApplicationActivationPolicy))originalPolicy)(
        self, selector, NSApplicationActivationPolicyProhibited);
}

static NSRect routed(NSRect rect) {
    if (!CGDisplayIsOnline(captureID) || CGMainDisplayID() != originalMain)
        fail("The capture display disconnected or the main display changed.");
    if (rect.size.width > captureRect.size.width || rect.size.height > captureRect.size.height)
        fail("The capture window is larger than the virtual display.");
    windowRoutes++;
    rect.origin.x = captureRect.origin.x + (captureRect.size.width - rect.size.width) / 2;
    rect.origin.y = captureRect.origin.y + (captureRect.size.height - rect.size.height) / 2;
    return rect;
}

static void behavior(id self, SEL selector, NSWindowCollectionBehavior requested) {
    ((void (*)(id, SEL, NSWindowCollectionBehavior))originalBehavior)(self, selector,
        NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorStationary |
        NSWindowCollectionBehaviorFullScreenAuxiliary);
}

static id initWindow(id self, SEL selector, NSRect rect, NSWindowStyleMask style,
                     NSBackingStoreType backing, BOOL defer) {
    self = ((id (*)(id, SEL, NSRect, NSWindowStyleMask, NSBackingStoreType, BOOL))originalInit)(
        self, selector, routed(rect), style, backing, defer);
    if (self) {
        [self setCollectionBehavior:NSWindowCollectionBehaviorCanJoinAllSpaces];
        [self setHidesOnDeactivate:NO];
        [self setIgnoresMouseEvents:YES];
    }
    return self;
}

static void frame(id self, SEL selector, NSRect rect, BOOL display) {
    ((void (*)(id, SEL, NSRect, BOOL))originalFrame)(self, selector, routed(rect), display);
}
static NSRect constrain(id self, SEL selector, NSRect rect, NSScreen *screen) { return routed(rect); }
static void keyFront(id self, SEL selector, id sender) { [self orderFront:sender]; }

static void finish(void) {
    dispatch_source_cancel(watchdog);
    BOOL confined = YES;
    for (NSWindow *window in NSApp.windows) {
        if (window.visible && !NSContainsRect(captureRect, window.frame)) confined = NO;
    }
    fprintf(stderr, "capture: focus activations=%d, initial app=%d, final app=%d\n",
        activationCount, initialFrontmost,
        NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier);
    const char *report = getenv("FLUXMAIL_CAPTURE_REPORT");
    if (report) {
        FILE *file = fopen(report, "w");
        if (file) {
            fprintf(file, "{\"display_id\":%u,\"activation_count\":%d,\"window_routes\":%d,\"windows_confined\":%s,"
                "\"main_display_unchanged\":%s}\n", captureID, activationCount, windowRoutes, confined ? "true" : "false",
                CGMainDisplayID() == originalMain ? "true" : "false");
            fclose(file);
        }
    }
    // Hide windows before disconnecting, so macOS cannot move them to the desk.
    for (NSWindow *window in NSApp.windows) [window orderOut:nil];
    captureDisplay = nil;
    // The runner checks that WindowServer removes it before releasing the lock.
}

__attribute__((constructor)) static void initialize(void) {
    if (!getenv("FLUXMAIL_CAPTURE_ISOLATED")) return;
    // Child processes, such as the Node mail service, must not load the helper and add a display.
    unsetenv("DYLD_INSERT_LIBRARIES");
    unsetenv("FLUXMAIL_CAPTURE_ISOLATED");
    @autoreleasepool {
        // GPUI registers its own application and window classes after this runs, so the hooks
        // go on the AppKit base classes, which GPUI's classes inherit these methods from.
        replace(NSApplication.class, @selector(activateIgnoringOtherApps:), (IMP)ignoreBool, NULL);
        replace(NSApplication.class, @selector(activate), (IMP)ignore, NULL);
        replace(NSApplication.class, @selector(setActivationPolicy:), (IMP)policy, &originalPolicy);
        replace(NSWindow.class, @selector(makeKeyAndOrderFront:), (IMP)keyFront, NULL);
        replace(NSWindow.class, @selector(makeKeyWindow), (IMP)ignore, NULL);
        replace(NSWindow.class, @selector(makeMainWindow), (IMP)ignore, NULL);
        replace(NSWindow.class, @selector(toggleFullScreen:), (IMP)ignoreObject, NULL);
        if (getenv("FLUXMAIL_CAPTURE_PREFLIGHT")) {
            FILE *marker = fopen(getenv("FLUXMAIL_CAPTURE_PREFLIGHT"), "w");
            if (!marker) fail("Could not write the capture preflight result.");
            fputs("ready\n", marker);
            fclose(marker);
            return;
        }
        originalMain = CGMainDisplayID();
        initialFrontmost = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
        unsigned int width = 1600, height = 1000;
        if (getenv("FLUXMAIL_CAPTURE_DISPLAY_WIDTH")) width = atoi(getenv("FLUXMAIL_CAPTURE_DISPLAY_WIDTH"));
        if (getenv("FLUXMAIL_CAPTURE_DISPLAY_HEIGHT")) height = atoi(getenv("FLUXMAIL_CAPTURE_DISPLAY_HEIGHT"));
        if (width < 640 || width > 7680 || height < 360 || height > 4320)
            fail("Virtual display dimensions must be between 640x360 and 7680x4320.");
        Class descriptorClass = NSClassFromString(@"CGVirtualDisplayDescriptor");
        Class displayClass = NSClassFromString(@"CGVirtualDisplay");
        Class settingsClass = NSClassFromString(@"CGVirtualDisplaySettings");
        Class modeClass = NSClassFromString(@"CGVirtualDisplayMode");
        if (!descriptorClass || !displayClass || !settingsClass || !modeClass)
            fail("This macOS version does not provide virtual displays.");
        id descriptor = [descriptorClass new];
        [descriptor setValue:@"Fluxmail Capture" forKey:@"name"];
        [descriptor setValue:@(width) forKey:@"maxPixelsWide"];
        [descriptor setValue:@(height) forKey:@"maxPixelsHigh"];
        [descriptor setValue:[NSValue valueWithSize:NSMakeSize(width * 25.4 / 96, height * 25.4 / 96)] forKey:@"sizeInMillimeters"];
        [descriptor setValue:@(0x4858) forKey:@"vendorID"];
                // Reuse one monitor identity across runs, so macOS doesn't keep a profile per capture.
        // It differs from the Godot helper's, so the two can't be mistaken for each other.
        [descriptor setValue:@(0x464D) forKey:@"productID"];
        [descriptor setValue:@(0x464D0001) forKey:@"serialNum"];
        captureDisplay = [[displayClass alloc] initWithDescriptor:descriptor];
        if (!captureDisplay) fail("macOS could not create the virtual display.");
        id settings = [settingsClass new];
        [settings setValue:@(0) forKey:@"hiDPI"];
        [settings setValue:@[[[modeClass alloc] initWithWidth:width height:height refreshRate:60]] forKey:@"modes"];
        if (![captureDisplay applySettings:settings]) fail("macOS could not configure the virtual display.");
        captureID = [captureDisplay displayID];
        CGDirectDisplayID displays[32];
        uint32_t count = 0;
        CGGetOnlineDisplayList(32, displays, &count);
        int right = 0, bottom = 0;
        for (uint32_t i = 0; i < count; i++) {
            if (displays[i] != captureID) {
                CGRect existing = CGDisplayBounds(displays[i]);
                right = MAX(right, (int)CGRectGetMaxX(existing));
                bottom = MAX(bottom, (int)CGRectGetMaxY(existing));
            }
        }
        CGDisplayConfigRef config;
        if (CGBeginDisplayConfiguration(&config) != kCGErrorSuccess) fail("Could not arrange the virtual display.");
        if (CGConfigureDisplayOrigin(config, captureID, right, bottom - 1) != kCGErrorSuccess ||
            CGConfigureDisplayMirrorOfDisplay(config, captureID, kCGNullDirectDisplay) != kCGErrorSuccess) {
            CGCancelDisplayConfiguration(config);
            fail("Could not place the virtual display beside the desktop.");
        }
        if (CGCompleteDisplayConfiguration(config, kCGConfigureForSession) != kCGErrorSuccess)
            fail("Could not apply the virtual display arrangement.");
        CGRect bounds = CGDisplayBounds(captureID);
        captureRect = NSMakeRect(bounds.origin.x,
            CGDisplayBounds(originalMain).size.height - bounds.origin.y - bounds.size.height,
            bounds.size.width, bounds.size.height);
        if (!CGDisplayIsOnline(captureID) || CGDisplayIsInMirrorSet(captureID) ||
            CGMainDisplayID() != originalMain) fail("The virtual display is not isolated from the desktop.");
        replace(NSWindow.class, @selector(initWithContentRect:styleMask:backing:defer:), (IMP)initWindow, &originalInit);
        replace(NSWindow.class, @selector(setFrame:display:), (IMP)frame, &originalFrame);
        replace(NSWindow.class, @selector(constrainFrameRect:toScreen:), (IMP)constrain, NULL);
        replace(NSWindow.class, @selector(setCollectionBehavior:), (IMP)behavior, &originalBehavior);
        [NSWorkspace.sharedWorkspace.notificationCenter addObserverForName:NSWorkspaceDidActivateApplicationNotification
            object:nil queue:nil usingBlock:^(NSNotification *note) {
                NSRunningApplication *active = note.userInfo[NSWorkspaceApplicationKey];
                if (active.processIdentifier == getpid()) activationCount++;
            }];
        const pid_t parent = getppid();
        watchdog = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0,
            dispatch_get_global_queue(QOS_CLASS_UTILITY, 0));
        dispatch_source_set_timer(watchdog, dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC),
            NSEC_PER_SEC / 4, NSEC_PER_SEC / 20);
        dispatch_source_set_event_handler(watchdog, ^{
            if (getppid() != parent) fail("The capture runner exited; stopping Fluxmail.");
            if (!CGDisplayIsOnline(captureID) || CGMainDisplayID() != originalMain ||
                CGDisplayIsInMirrorSet(captureID)) fail("The capture display is no longer isolated.");
        });
        dispatch_resume(watchdog);
        atexit(finish);
        setenv("FLUXMAIL_CAPTURE_DISPLAY_ID", [[NSString stringWithFormat:@"%u", captureID] UTF8String], 1);
        fprintf(stderr, "capture: virtual display %u, %ux%u at %.0f,%.0f\n",
            captureID, width, height, bounds.origin.x, bounds.origin.y);
    }
}
