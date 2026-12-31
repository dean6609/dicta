#import <ApplicationServices/ApplicationServices.h>
#import <Carbon/Carbon.h>
#import <Cocoa/Cocoa.h>
#import <objc/message.h>

#include <dispatch/dispatch.h>
#include <math.h>
#include <signal.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#include "bridge.h"

static DictaMacCallbacks g_callbacks;
static bool g_initialized = false;

static NSStatusItem *g_status_item = nil;
static NSMenu *g_status_menu = nil;
static NSTimer *g_timer = nil;

static EventHandlerRef g_hotkey_handler = NULL;
static EventHotKeyRef g_hotkey_ref = NULL;

static CFMachPortRef g_escape_tap = NULL;
static CFRunLoopSourceRef g_escape_source = NULL;
static bool g_escape_tap_active = false;

static dispatch_source_t g_sigint_source = nil;
static dispatch_source_t g_sigterm_source = nil;

static NSString *ns_string(const char *utf8) {
    if (utf8 == NULL) {
        return @"";
    }
    NSString *str = [NSString stringWithUTF8String:utf8];
    return str != nil ? str : @"";
}

/* -------------------------------------------------------------------------
 * Keycode mapping between Dicta/Windows virtual keys and macOS keycodes
 * ------------------------------------------------------------------------- */

typedef struct {
    uint16_t vk;
    uint16_t mac_code;
} KeyMapEntry;

static const KeyMapEntry kKeyMap[] = {
    {0x20, kVK_Space},
    {0x09, kVK_Tab},
    {0x0D, kVK_Return},
    {0x30, kVK_ANSI_0},
    {0x31, kVK_ANSI_1},
    {0x32, kVK_ANSI_2},
    {0x33, kVK_ANSI_3},
    {0x34, kVK_ANSI_4},
    {0x35, kVK_ANSI_5},
    {0x36, kVK_ANSI_6},
    {0x37, kVK_ANSI_7},
    {0x38, kVK_ANSI_8},
    {0x39, kVK_ANSI_9},
    {0x41, kVK_ANSI_A},
    {0x42, kVK_ANSI_B},
    {0x43, kVK_ANSI_C},
    {0x44, kVK_ANSI_D},
    {0x45, kVK_ANSI_E},
    {0x46, kVK_ANSI_F},
    {0x47, kVK_ANSI_G},
    {0x48, kVK_ANSI_H},
    {0x49, kVK_ANSI_I},
    {0x4A, kVK_ANSI_J},
    {0x4B, kVK_ANSI_K},
    {0x4C, kVK_ANSI_L},
    {0x4D, kVK_ANSI_M},
    {0x4E, kVK_ANSI_N},
    {0x4F, kVK_ANSI_O},
    {0x50, kVK_ANSI_P},
    {0x51, kVK_ANSI_Q},
    {0x52, kVK_ANSI_R},
    {0x53, kVK_ANSI_S},
    {0x54, kVK_ANSI_T},
    {0x55, kVK_ANSI_U},
    {0x56, kVK_ANSI_V},
    {0x57, kVK_ANSI_W},
    {0x58, kVK_ANSI_X},
    {0x59, kVK_ANSI_Y},
    {0x5A, kVK_ANSI_Z},
    {0x70, kVK_F1},
    {0x71, kVK_F2},
    {0x72, kVK_F3},
    {0x73, kVK_F4},
    {0x74, kVK_F5},
    {0x75, kVK_F6},
    {0x76, kVK_F7},
    {0x77, kVK_F8},
    {0x78, kVK_F9},
    {0x79, kVK_F10},
    {0x7A, kVK_F11},
    {0x7B, kVK_F12},
};

static bool vk_to_mac_keycode(uint16_t vk, UInt32 *out_code) {
    size_t count = sizeof(kKeyMap) / sizeof(kKeyMap[0]);
    for (size_t i = 0; i < count; i++) {
        if (kKeyMap[i].vk == vk) {
            *out_code = (UInt32)kKeyMap[i].mac_code;
            return true;
        }
    }
    return false;
}

static uint16_t mac_keycode_to_vk(uint16_t mac_code) {
    size_t count = sizeof(kKeyMap) / sizeof(kKeyMap[0]);
    for (size_t i = 0; i < count; i++) {
        if (kKeyMap[i].mac_code == mac_code) {
            return kKeyMap[i].vk;
        }
    }
    return 0;
}

static UInt32 mods_to_carbon(uint8_t mods) {
    UInt32 carbon = 0;
    if ((mods & 1u) != 0u) {
        carbon |= shiftKey;
    }
    if ((mods & 2u) != 0u) {
        carbon |= controlKey;
    }
    if ((mods & 4u) != 0u) {
        carbon |= optionKey;
    }
    return carbon;
}

/* -------------------------------------------------------------------------
 * Menu delegate & action routing (always dispatched asynchronously on main)
 * ------------------------------------------------------------------------- */

@interface DictaMenuPayload : NSObject
@property(nonatomic, assign) int32_t kind;
@property(nonatomic, assign) int32_t index;
@end

@implementation DictaMenuPayload
@end

@interface DictaMenuHandler : NSObject <NSMenuDelegate>
- (void)onMenuItem:(NSMenuItem *)sender;
@end

@implementation DictaMenuHandler

- (void)menuNeedsUpdate:(NSMenu *)menu {
    @autoreleasepool {
        [menu removeAllItems];
        if (g_callbacks.on_menu_open != NULL) {
            g_callbacks.on_menu_open(g_callbacks.ctx, (__bridge void *)menu);
        }
    }
}

- (void)onMenuItem:(NSMenuItem *)sender {
    @autoreleasepool {
        DictaMenuPayload *payload = sender.representedObject;
        if (payload == nil) {
            return;
        }
        int32_t kind = payload.kind;
        int32_t index = payload.index;
        dispatch_async(dispatch_get_main_queue(), ^{
            @autoreleasepool {
                if (g_callbacks.on_menu_action != NULL) {
                    g_callbacks.on_menu_action(g_callbacks.ctx, kind, index);
                }
            }
        });
    }
}

@end

static DictaMenuHandler *g_menu_handler = nil;

/* -------------------------------------------------------------------------
 * Non-activating floating overlay panel & CoreGraphics view
 * ------------------------------------------------------------------------- */

typedef enum {
    OVERLAY_MODE_HIDDEN = 0,
    OVERLAY_MODE_LISTENING = 1,
    OVERLAY_MODE_PROCESSING = 2,
    OVERLAY_MODE_SUCCESS = 3,
    OVERLAY_MODE_ERROR = 4
} DictaOverlayMode;

@interface DictaOverlayPanel : NSPanel
@end

@implementation DictaOverlayPanel
- (BOOL)canBecomeKeyWindow {
    return NO;
}
- (BOOL)canBecomeMainWindow {
    return NO;
}
@end

@interface DictaOverlayView : NSView
@property(nonatomic, assign) DictaOverlayMode mode;
@property(nonatomic, assign) float phase;
@property(nonatomic, copy) NSString *errorMessage;
@property(nonatomic, assign) BOOL hasText;
@property(nonatomic, copy) NSString *labelForCopy;
@property(nonatomic, copy) NSString *retryLabel;
@property(nonatomic, copy) NSString *dismissLabel;
- (void)setLevels:(const float *)levels;
@end

@implementation DictaOverlayView {
    float _levels[9];
}

- (BOOL)isFlipped {
    return YES;
}

- (BOOL)acceptsFirstMouse:(NSEvent *)event {
    (void)event;
    return YES;
}

- (void)setLevels:(const float *)levels {
    if (levels == NULL) {
        return;
    }
    for (int i = 0; i < 9; i++) {
        _levels[i] = levels[i];
    }
}

- (NSRect)rectForCopyButton {
    return NSMakeRect(24.0, 56.0, 82.0, 24.0);
}

- (NSRect)retryButtonRect {
    return NSMakeRect(114.0, 56.0, 92.0, 24.0);
}

- (NSRect)dismissButtonRect {
    return NSMakeRect(214.0, 56.0, 78.0, 24.0);
}

- (void)drawButton:(NSRect)rect title:(NSString *)title {
    NSBezierPath *bg = [NSBezierPath bezierPathWithRoundedRect:rect xRadius:7.0 yRadius:7.0];
    [[NSColor colorWithSRGBRed:0.20 green:0.22 blue:0.26 alpha:1.0] setFill];
    [bg fill];

    NSMutableParagraphStyle *style = [[NSMutableParagraphStyle alloc] init];
    style.alignment = NSTextAlignmentCenter;
    style.lineBreakMode = NSLineBreakByTruncatingTail;
    NSDictionary *attrs = @{
        NSFontAttributeName : [NSFont systemFontOfSize:11.5 weight:NSFontWeightMedium],
        NSForegroundColorAttributeName :
            [NSColor colorWithSRGBRed:0.93 green:0.95 blue:0.99 alpha:1.0],
        NSParagraphStyleAttributeName : style,
    };
    NSRect textRect = NSMakeRect(rect.origin.x + 4.0, rect.origin.y + 4.0, rect.size.width - 8.0,
                                 rect.size.height - 6.0);
    [title drawInRect:textRect withAttributes:attrs];
}

- (void)drawRect:(NSRect)dirtyRect {
    (void)dirtyRect;
    @autoreleasepool {
        if (self.mode == OVERLAY_MODE_HIDDEN) {
            return;
        }
        NSRect bounds = self.bounds;
        CGFloat pad = 8.0;
        NSRect body = NSInsetRect(bounds, pad, pad);
        CGFloat radius = (self.mode == OVERLAY_MODE_ERROR) ? 16.0 : 17.0;

        /* Soft layered drop shadow */
        for (int i = 4; i >= 1; i--) {
            CGFloat spread = (CGFloat)i;
            NSRect shadowRect = NSMakeRect(body.origin.x - spread, body.origin.y - spread + 1.5,
                                           body.size.width + spread * 2.0,
                                           body.size.height + spread * 2.0);
            NSBezierPath *sp = [NSBezierPath bezierPathWithRoundedRect:shadowRect
                                                               xRadius:radius + spread
                                                               yRadius:radius + spread];
            [[NSColor colorWithSRGBRed:0.0 green:0.0 blue:0.0 alpha:0.05] setFill];
            [sp fill];
        }

        /* Dark native pill body */
        NSBezierPath *pill = [NSBezierPath bezierPathWithRoundedRect:body
                                                             xRadius:radius
                                                             yRadius:radius];
        NSGradient *grad = [[NSGradient alloc]
            initWithStartingColor:[NSColor colorWithSRGBRed:0.13 green:0.14 blue:0.16 alpha:0.97]
                      endingColor:[NSColor colorWithSRGBRed:0.06 green:0.07 blue:0.09 alpha:0.97]];
        [grad drawInBezierPath:pill angle:90.0];

        NSBezierPath *border = [NSBezierPath bezierPathWithRoundedRect:NSInsetRect(body, 0.5, 0.5)
                                                               xRadius:radius - 0.5
                                                               yRadius:radius - 0.5];
        border.lineWidth = 0.8;
        [[NSColor colorWithSRGBRed:0.82 green:0.85 blue:0.93 alpha:0.18] setStroke];
        [border stroke];

        if (self.mode == OVERLAY_MODE_LISTENING) {
            CGFloat cy = NSMidY(body);
            float peak = 0.0f;
            for (int i = 0; i < 9; i++) {
                if (_levels[i] > peak) {
                    peak = _levels[i];
                }
            }
            CGFloat haloAlpha = fmin(0.45, 0.22 + (CGFloat)peak * 0.65);
            NSRect haloRect = NSMakeRect(body.origin.x + 11.0, cy - 9.0, 18.0, 18.0);
            [[NSColor colorWithSRGBRed:0.65 green:0.78 blue:1.0 alpha:haloAlpha] setFill];
            [[NSBezierPath bezierPathWithOvalInRect:haloRect] fill];

            NSRect dotRect = NSMakeRect(body.origin.x + 16.5, cy - 3.5, 7.0, 7.0);
            [[NSColor colorWithSRGBRed:0.94 green:0.97 blue:1.0 alpha:1.0] setFill];
            [[NSBezierPath bezierPathWithOvalInRect:dotRect] fill];

            [[NSColor colorWithSRGBRed:0.84 green:0.88 blue:0.96 alpha:0.92] setFill];
            for (int i = 0; i < 9; i++) {
                float lvl = _levels[i] > 0.0f ? _levels[i] : 0.0f;
                CGFloat barH = 3.0 + 18.0 * (1.0 - (CGFloat)expf(-lvl * 24.0f));
                CGFloat bx = body.origin.x + 38.0 + (CGFloat)i * 7.2;
                NSRect bar = NSMakeRect(bx, cy - barH * 0.5, 3.0, barH);
                [[NSBezierPath bezierPathWithRoundedRect:bar xRadius:1.5 yRadius:1.5] fill];
            }
        } else if (self.mode == OVERLAY_MODE_PROCESSING) {
            CGFloat cx = NSMidX(body);
            CGFloat cy = NSMidY(body);
            for (int i = -1; i <= 1; i++) {
                float wave = 0.5f + 0.5f * sinf(self.phase * 4.2f - (float)(i + 1) * 0.9f);
                CGFloat alpha = 0.35 + 0.65 * (CGFloat)wave;
                CGFloat r = 2.6 + 0.9 * (CGFloat)wave;
                NSRect dot = NSMakeRect(cx + (CGFloat)i * 12.0 - r, cy - r, r * 2.0, r * 2.0);
                [[NSColor colorWithSRGBRed:0.88 green:0.93 blue:1.0 alpha:alpha] setFill];
                [[NSBezierPath bezierPathWithOvalInRect:dot] fill];
            }
        } else if (self.mode == OVERLAY_MODE_SUCCESS) {
            CGFloat cx = NSMidX(body);
            CGFloat cy = NSMidY(body);
            NSBezierPath *check = [NSBezierPath bezierPath];
            check.lineWidth = 2.3;
            check.lineCapStyle = NSLineCapStyleRound;
            check.lineJoinStyle = NSLineJoinStyleRound;
            [check moveToPoint:NSMakePoint(cx - 7.5, cy + 0.5)];
            [check lineToPoint:NSMakePoint(cx - 2.0, cy + 5.5)];
            [check lineToPoint:NSMakePoint(cx + 8.5, cy - 5.5)];
            [[NSColor colorWithSRGBRed:0.56 green:0.95 blue:0.72 alpha:0.98] setStroke];
            [check stroke];
        } else if (self.mode == OVERLAY_MODE_ERROR) {
            NSMutableParagraphStyle *style = [[NSMutableParagraphStyle alloc] init];
            style.lineBreakMode = NSLineBreakByWordWrapping;
            NSDictionary *attrs = @{
                NSFontAttributeName : [NSFont systemFontOfSize:12.0 weight:NSFontWeightRegular],
                NSForegroundColorAttributeName :
                    [NSColor colorWithSRGBRed:0.92 green:0.94 blue:0.98 alpha:1.0],
                NSParagraphStyleAttributeName : style,
            };
            NSRect textRect = NSMakeRect(24.0, 17.0, bounds.size.width - 48.0, 35.0);
            [self.errorMessage drawInRect:textRect withAttributes:attrs];

            if (self.hasText) {
                [self drawButton:[self rectForCopyButton] title:self.labelForCopy];
            }
            [self drawButton:[self retryButtonRect] title:self.retryLabel];
            [self drawButton:[self dismissButtonRect] title:self.dismissLabel];
        }
    }
}

- (void)mouseUp:(NSEvent *)event {
    @autoreleasepool {
        if (self.mode != OVERLAY_MODE_ERROR) {
            return;
        }
        NSPoint pt = [self convertPoint:event.locationInWindow fromView:nil];
        int32_t action = 0;
        if (self.hasText && NSPointInRect(pt, [self rectForCopyButton])) {
            action = DICTA_MAC_OVERLAY_COPY;
        } else if (NSPointInRect(pt, [self retryButtonRect])) {
            action = DICTA_MAC_OVERLAY_RETRY;
        } else if (NSPointInRect(pt, [self dismissButtonRect])) {
            action = DICTA_MAC_OVERLAY_DISMISS;
        }
        if (action != 0) {
            dispatch_async(dispatch_get_main_queue(), ^{
                @autoreleasepool {
                    if (g_callbacks.on_overlay_action != NULL) {
                        g_callbacks.on_overlay_action(g_callbacks.ctx, action);
                    }
                }
            });
        }
    }
}

@end

static DictaOverlayPanel *g_overlay_panel = nil;
static DictaOverlayView *g_overlay_view = nil;

static NSScreen *screen_for_mouse(void) {
    NSPoint mouse = [NSEvent mouseLocation];
    for (NSScreen *screen in [NSScreen screens]) {
        if (NSPointInRect(mouse, screen.frame)) {
            return screen;
        }
    }
    NSScreen *mainScreen = [NSScreen mainScreen];
    if (mainScreen != nil) {
        return mainScreen;
    }
    return [NSScreen screens].firstObject;
}

static void ensure_overlay(CGFloat width, CGFloat height, bool interactive) {
    if (g_overlay_panel == nil) {
        NSRect frame = NSMakeRect(0.0, 0.0, width, height);
        g_overlay_panel = [[DictaOverlayPanel alloc]
            initWithContentRect:frame
                      styleMask:(NSWindowStyleMaskBorderless |
                                 NSWindowStyleMaskNonactivatingPanel)
                        backing:NSBackingStoreBuffered
                          defer:NO];
        g_overlay_panel.level = NSFloatingWindowLevel;
        g_overlay_panel.opaque = NO;
        g_overlay_panel.backgroundColor = [NSColor clearColor];
        g_overlay_panel.hasShadow = NO;
        g_overlay_panel.hidesOnDeactivate = NO;
        g_overlay_panel.releasedWhenClosed = NO;
        g_overlay_panel.collectionBehavior =
            (NSWindowCollectionBehaviorCanJoinAllSpaces |
             NSWindowCollectionBehaviorFullScreenAuxiliary |
             NSWindowCollectionBehaviorStationary);

        g_overlay_view = [[DictaOverlayView alloc] initWithFrame:frame];
        g_overlay_view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        g_overlay_panel.contentView = g_overlay_view;
    }
    NSScreen *screen = screen_for_mouse();
    NSRect visible = screen != nil ? screen.visibleFrame : NSMakeRect(0.0, 0.0, 1280.0, 800.0);
    CGFloat x = floor(visible.origin.x + (visible.size.width - width) * 0.5);
    CGFloat y = floor(visible.origin.y + 18.0);
    [g_overlay_panel setFrame:NSMakeRect(x, y, width, height) display:NO];
    g_overlay_panel.ignoresMouseEvents = interactive ? NO : YES;
}

/* -------------------------------------------------------------------------
 * Shortcut capture modal panel
 * ------------------------------------------------------------------------- */

@interface DictaShortcutPicker : NSObject <NSWindowDelegate>
@property(nonatomic, strong) NSPanel *panel;
@property(nonatomic, strong) id eventMonitor;
- (void)showWithTitle:(NSString *)title prompt:(NSString *)prompt cancelLabel:(NSString *)cancel;
- (void)closePicker;
@end

@implementation DictaShortcutPicker

- (void)removeMonitor {
    if (self.eventMonitor != nil) {
        [NSEvent removeMonitor:self.eventMonitor];
        self.eventMonitor = nil;
    }
}

- (void)closePicker {
    [self removeMonitor];
    if (self.panel != nil) {
        NSPanel *p = self.panel;
        self.panel = nil;
        p.delegate = nil;
        [p orderOut:nil];
    }
}

- (void)onCancel:(id)sender {
    (void)sender;
    [self closePicker];
}

- (void)windowWillClose:(NSNotification *)notification {
    (void)notification;
    [self removeMonitor];
    self.panel = nil;
}

- (void)showWithTitle:(NSString *)title prompt:(NSString *)prompt cancelLabel:(NSString *)cancel {
    [self closePicker];

    NSRect frame = NSMakeRect(0.0, 0.0, 340.0, 126.0);
    NSPanel *panel = [[NSPanel alloc]
        initWithContentRect:frame
                  styleMask:(NSWindowStyleMaskTitled | NSWindowStyleMaskClosable)
                    backing:NSBackingStoreBuffered
                      defer:NO];
    panel.title = title;
    panel.level = NSFloatingWindowLevel;
    panel.releasedWhenClosed = NO;
    panel.delegate = self;

    NSTextField *label = [NSTextField wrappingLabelWithString:prompt];
    label.frame = NSMakeRect(20.0, 56.0, 300.0, 50.0);
    label.alignment = NSTextAlignmentCenter;
    label.font = [NSFont systemFontOfSize:13.0];
    [panel.contentView addSubview:label];

    NSButton *cancelBtn = [NSButton buttonWithTitle:cancel
                                             target:self
                                             action:@selector(onCancel:)];
    cancelBtn.frame = NSMakeRect(120.0, 16.0, 100.0, 28.0);
    [panel.contentView addSubview:cancelBtn];

    [panel center];
    self.panel = panel;

    __weak DictaShortcutPicker *weakSelf = self;
    self.eventMonitor = [NSEvent
        addLocalMonitorForEventsMatchingMask:NSEventMaskKeyDown
                                     handler:^NSEvent *(NSEvent *event) {
                                         DictaShortcutPicker *strongSelf = weakSelf;
                                         if (strongSelf == nil || strongSelf.panel == nil) {
                                             return event;
                                         }
                                         uint16_t keyCode = event.keyCode;
                                         if (keyCode == kVK_Escape) {
                                             [strongSelf closePicker];
                                             return nil;
                                         }
                                         NSEventModifierFlags flags =
                                             event.modifierFlags &
                                             NSEventModifierFlagDeviceIndependentFlagsMask;
                                         if ((flags & NSEventModifierFlagCommand) != 0) {
                                             return nil;
                                         }
                                         uint16_t vk = mac_keycode_to_vk(keyCode);
                                         if (vk == 0) {
                                             return nil;
                                         }
                                         uint8_t mods = 0;
                                         if ((flags & NSEventModifierFlagShift) != 0) {
                                             mods |= 1u;
                                         }
                                         if ((flags & NSEventModifierFlagControl) != 0) {
                                             mods |= 2u;
                                         }
                                         if ((flags & NSEventModifierFlagOption) != 0) {
                                             mods |= 4u;
                                         }
                                         bool valid = ((mods & 6u) != 0u) ||
                                                      (vk >= 0x70u && vk <= 0x7Bu);
                                         if (!valid) {
                                             return nil;
                                         }
                                         [strongSelf closePicker];
                                         dispatch_async(dispatch_get_main_queue(), ^{
                                             @autoreleasepool {
                                                 if (g_callbacks.on_shortcut_captured != NULL) {
                                                     g_callbacks.on_shortcut_captured(
                                                         g_callbacks.ctx, vk, mods);
                                                 }
                                             }
                                         });
                                         return nil;
                                     }];

    if ([NSApp respondsToSelector:@selector(activate)]) {
        ((void (*)(id, SEL))objc_msgSend)(NSApp, @selector(activate));
    } else {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
        [[NSRunningApplication currentApplication]
            activateWithOptions:NSApplicationActivateIgnoringOtherApps];
#pragma clang diagnostic pop
    }
    [panel makeKeyAndOrderFront:nil];
}

@end

static DictaShortcutPicker *g_shortcut_picker = nil;

/* -------------------------------------------------------------------------
 * App delegate & signal handling
 * ------------------------------------------------------------------------- */

@interface DictaAppDelegate : NSObject <NSApplicationDelegate>
@end

@implementation DictaAppDelegate

- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)sender {
    (void)sender;
    if (g_callbacks.on_terminate != NULL) {
        g_callbacks.on_terminate(g_callbacks.ctx);
    }
    dicta_macos_stop();
    return NSTerminateCancel;
}

@end

static DictaAppDelegate *g_app_delegate = nil;

static dispatch_source_t install_signal_source(int sig) {
    signal(sig, SIG_IGN);
    dispatch_source_t src = dispatch_source_create(
        DISPATCH_SOURCE_TYPE_SIGNAL, (uintptr_t)sig, 0, dispatch_get_main_queue());
    if (src != nil) {
        dispatch_source_set_event_handler(src, ^{
            @autoreleasepool {
                if (g_callbacks.on_terminate != NULL) {
                    g_callbacks.on_terminate(g_callbacks.ctx);
                }
                dicta_macos_stop();
            }
        });
        dispatch_resume(src);
    }
    return src;
}

/* -------------------------------------------------------------------------
 * Carbon global hotkey handler & scoped Escape CGEventTap
 * ------------------------------------------------------------------------- */

static OSStatus on_carbon_hotkey(
    EventHandlerCallRef next_handler,
    EventRef event,
    void *user_data
) {
    (void)next_handler;
    (void)user_data;
    EventHotKeyID hk_id;
    OSStatus err = GetEventParameter(
        event, kEventParamDirectObject, typeEventHotKeyID, NULL, sizeof(hk_id), NULL, &hk_id);
    if (err == noErr && hk_id.signature == 0x44494354u && hk_id.id == 1u) {
        dispatch_async(dispatch_get_main_queue(), ^{
            @autoreleasepool {
                if (g_callbacks.on_hotkey != NULL) {
                    g_callbacks.on_hotkey(g_callbacks.ctx);
                }
            }
        });
    }
    return noErr;
}

static CGEventRef on_escape_tap_event(
    CGEventTapProxy proxy,
    CGEventType type,
    CGEventRef event,
    void *user_info
) {
    (void)proxy;
    (void)user_info;
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        if (g_escape_tap != NULL) {
            CGEventTapEnable(g_escape_tap, true);
        }
        return event;
    }
    if (type == kCGEventKeyDown) {
        int64_t keycode = CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode);
        if (keycode == kVK_Escape) {
            dispatch_async(dispatch_get_main_queue(), ^{
                @autoreleasepool {
                    if (g_callbacks.on_escape != NULL) {
                        g_callbacks.on_escape(g_callbacks.ctx);
                    }
                }
            });
            if (g_escape_tap_active) {
                return NULL;
            }
        }
    }
    return event;
}

/* -------------------------------------------------------------------------
 * Public C ABI
 * ------------------------------------------------------------------------- */

bool dicta_macos_has_gui_session(void) {
    @autoreleasepool {
        CFDictionaryRef dict = CGSessionCopyCurrentDictionary();
        if (dict == NULL) {
            return false;
        }
        bool on_console = false;
        CFTypeRef val = CFDictionaryGetValue(dict, kCGSessionOnConsoleKey);
        if (val != NULL && CFGetTypeID(val) == CFBooleanGetTypeID()) {
            on_console = CFBooleanGetValue((CFBooleanRef)val);
        }
        CFRelease(dict);
        return on_console;
    }
}

bool dicta_macos_preferred_spanish(void) {
    @autoreleasepool {
        NSArray<NSString *> *langs = [NSLocale preferredLanguages];
        if (langs.count == 0) {
            return false;
        }
        NSString *first = [langs.firstObject lowercaseString];
        return [first isEqualToString:@"es"] || [first hasPrefix:@"es-"] ||
               [first hasPrefix:@"es_"];
    }
}

bool dicta_macos_init(const DictaMacCallbacks *callbacks) {
    @autoreleasepool {
        if (callbacks == NULL) {
            return false;
        }
        g_callbacks = *callbacks;

        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];

        g_app_delegate = [[DictaAppDelegate alloc] init];
        NSApp.delegate = g_app_delegate;

        g_menu_handler = [[DictaMenuHandler alloc] init];
        g_status_menu = [[NSMenu alloc] initWithTitle:@"Dicta"];
        g_status_menu.autoenablesItems = NO;
        g_status_menu.delegate = g_menu_handler;

        g_status_item =
            [[NSStatusBar systemStatusBar] statusItemWithLength:NSVariableStatusItemLength];
        if (g_status_item == nil) {
            return false;
        }
        g_status_item.menu = g_status_menu;
        dicta_macos_set_status_bar(DICTA_MAC_ICON_IDLE, "Dicta");

        EventTypeSpec spec;
        spec.eventClass = kEventClassKeyboard;
        spec.eventKind = kEventHotKeyPressed;
        InstallApplicationEventHandler(
            on_carbon_hotkey, 1, &spec, NULL, &g_hotkey_handler);

        g_sigint_source = install_signal_source(SIGINT);
        g_sigterm_source = install_signal_source(SIGTERM);
        g_initialized = true;
        return true;
    }
}

void dicta_macos_run(void) {
    @autoreleasepool {
        if (!g_initialized) {
            return;
        }
        [NSApp run];
    }
}

void dicta_macos_stop(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        @autoreleasepool {
            [NSApp stop:nil];
            NSEvent *ev = [NSEvent otherEventWithType:NSEventTypeApplicationDefined
                                             location:NSZeroPoint
                                        modifierFlags:0
                                            timestamp:0.0
                                         windowNumber:0
                                              context:nil
                                              subtype:0
                                                data1:0
                                                data2:0];
            if (ev != nil) {
                [NSApp postEvent:ev atStart:YES];
            }
        }
    });
}

void dicta_macos_shutdown(void) {
    @autoreleasepool {
        dicta_macos_set_timer_active(false);
        dicta_macos_set_escape_tap(false);
        dicta_macos_unregister_hotkey();
        dicta_macos_overlay_hide();

        if (g_shortcut_picker != nil) {
            [g_shortcut_picker closePicker];
            g_shortcut_picker = nil;
        }
        if (g_hotkey_handler != NULL) {
            RemoveEventHandler(g_hotkey_handler);
            g_hotkey_handler = NULL;
        }
        if (g_sigint_source != nil) {
            dispatch_source_cancel(g_sigint_source);
            g_sigint_source = nil;
        }
        if (g_sigterm_source != nil) {
            dispatch_source_cancel(g_sigterm_source);
            g_sigterm_source = nil;
        }
        if (g_status_item != nil) {
            [[NSStatusBar systemStatusBar] removeStatusItem:g_status_item];
            g_status_item = nil;
        }
        g_status_menu = nil;
        g_menu_handler = nil;
        g_overlay_panel = nil;
        g_overlay_view = nil;
        g_app_delegate = nil;
        memset(&g_callbacks, 0, sizeof(g_callbacks));
        g_initialized = false;
    }
}

void dicta_macos_wake_main(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        @autoreleasepool {
            if (g_callbacks.on_wake != NULL) {
                g_callbacks.on_wake(g_callbacks.ctx);
            }
        }
    });
}

void dicta_macos_set_timer_active(bool active) {
    @autoreleasepool {
        if (active) {
            if (g_timer != nil) {
                return;
            }
            g_timer = [NSTimer timerWithTimeInterval:0.033
                                             repeats:YES
                                               block:^(NSTimer *timer) {
                                                   (void)timer;
                                                   @autoreleasepool {
                                                       if (g_callbacks.on_tick != NULL) {
                                                           g_callbacks.on_tick(g_callbacks.ctx);
                                                       }
                                                   }
                                               }];
            [[NSRunLoop mainRunLoop] addTimer:g_timer forMode:NSRunLoopCommonModes];
        } else if (g_timer != nil) {
            [g_timer invalidate];
            g_timer = nil;
        }
    }
}

void dicta_macos_set_status_bar(int32_t state, const char *tooltip) {
    @autoreleasepool {
        if (g_status_item == nil) {
            return;
        }
        NSStatusBarButton *button = g_status_item.button;
        if (button == nil) {
            return;
        }
        NSString *symbol = @"mic";
        switch (state) {
            case DICTA_MAC_ICON_LISTENING:
                symbol = @"mic.fill";
                break;
            case DICTA_MAC_ICON_WORKING:
                symbol = @"ellipsis.circle";
                break;
            case DICTA_MAC_ICON_PAUSED:
                symbol = @"mic.slash";
                break;
            case DICTA_MAC_ICON_WARNING:
                symbol = @"exclamationmark.triangle";
                break;
            default:
                symbol = @"mic";
                break;
        }
        NSImage *img = [NSImage imageWithSystemSymbolName:symbol
                                 accessibilityDescription:@"Dicta"];
        if (img != nil) {
            [img setTemplate:YES];
            button.image = img;
            button.title = @"";
        } else {
            button.image = nil;
            button.title = @"Dicta";
        }
        button.toolTip = ns_string(tooltip);
    }
}

void dicta_macos_open_menu(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        @autoreleasepool {
            if (g_status_item != nil && g_status_item.button != nil) {
                [g_status_item.button performClick:nil];
            }
        }
    });
}

void dicta_macos_menu_add_item(
    void *menu_handle,
    const char *title,
    int32_t kind,
    int32_t index,
    bool checked,
    bool enabled
) {
    @autoreleasepool {
        if (menu_handle == NULL) {
            return;
        }
        NSMenu *menu = (__bridge NSMenu *)menu_handle;
        NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:ns_string(title)
                                                      action:@selector(onMenuItem:)
                                               keyEquivalent:@""];
        item.target = g_menu_handler;
        item.state = checked ? NSControlStateValueOn : NSControlStateValueOff;
        item.enabled = enabled ? YES : NO;

        DictaMenuPayload *payload = [[DictaMenuPayload alloc] init];
        payload.kind = kind;
        payload.index = index;
        item.representedObject = payload;

        [menu addItem:item];
    }
}

void dicta_macos_menu_add_separator(void *menu_handle) {
    @autoreleasepool {
        if (menu_handle == NULL) {
            return;
        }
        NSMenu *menu = (__bridge NSMenu *)menu_handle;
        [menu addItem:[NSMenuItem separatorItem]];
    }
}

void *dicta_macos_menu_add_submenu(void *menu_handle, const char *title) {
    @autoreleasepool {
        if (menu_handle == NULL) {
            return NULL;
        }
        NSMenu *menu = (__bridge NSMenu *)menu_handle;
        NSString *nsTitle = ns_string(title);
        NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:nsTitle
                                                      action:nil
                                               keyEquivalent:@""];
        NSMenu *sub = [[NSMenu alloc] initWithTitle:nsTitle];
        sub.autoenablesItems = NO;
        item.submenu = sub;
        [menu addItem:item];
        return (__bridge void *)sub;
    }
}

bool dicta_macos_register_hotkey(uint16_t vk, uint8_t mods) {
    dicta_macos_unregister_hotkey();
    UInt32 mac_code = 0;
    if (!vk_to_mac_keycode(vk, &mac_code)) {
        return false;
    }
    UInt32 carbon_mods = mods_to_carbon(mods);
    EventHotKeyID hk_id;
    hk_id.signature = 0x44494354u;
    hk_id.id = 1u;
    OSStatus err = RegisterEventHotKey(
        mac_code, carbon_mods, hk_id, GetApplicationEventTarget(), 0, &g_hotkey_ref);
    if (err != noErr) {
        g_hotkey_ref = NULL;
        return false;
    }
    return true;
}

void dicta_macos_unregister_hotkey(void) {
    if (g_hotkey_ref != NULL) {
        UnregisterEventHotKey(g_hotkey_ref);
        g_hotkey_ref = NULL;
    }
}

void dicta_macos_set_escape_tap(bool enabled) {
    if (!enabled) {
        if (g_escape_source != NULL) {
            CFRunLoopRemoveSource(CFRunLoopGetMain(), g_escape_source, kCFRunLoopCommonModes);
            CFRelease(g_escape_source);
            g_escape_source = NULL;
        }
        if (g_escape_tap != NULL) {
            CGEventTapEnable(g_escape_tap, false);
            CFMachPortInvalidate(g_escape_tap);
            CFRelease(g_escape_tap);
            g_escape_tap = NULL;
        }
        g_escape_tap_active = false;
        return;
    }
    if (g_escape_tap != NULL || !AXIsProcessTrusted()) {
        return;
    }
    CGEventMask mask = CGEventMaskBit(kCGEventKeyDown);
    g_escape_tap = CGEventTapCreate(
        kCGSessionEventTap,
        kCGHeadInsertEventTap,
        kCGEventTapOptionDefault,
        mask,
        on_escape_tap_event,
        NULL);
    g_escape_tap_active = (g_escape_tap != NULL);
    if (g_escape_tap == NULL) {
        g_escape_tap = CGEventTapCreate(
            kCGSessionEventTap,
            kCGHeadInsertEventTap,
            kCGEventTapOptionListenOnly,
            mask,
            on_escape_tap_event,
            NULL);
        g_escape_tap_active = false;
    }
    if (g_escape_tap == NULL) {
        return;
    }
    g_escape_source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, g_escape_tap, 0);
    if (g_escape_source == NULL) {
        CFMachPortInvalidate(g_escape_tap);
        CFRelease(g_escape_tap);
        g_escape_tap = NULL;
        g_escape_tap_active = false;
        return;
    }
    CFRunLoopAddSource(CFRunLoopGetMain(), g_escape_source, kCFRunLoopCommonModes);
    CGEventTapEnable(g_escape_tap, true);
}

void dicta_macos_overlay_hide(void) {
    @autoreleasepool {
        if (g_overlay_view != nil) {
            g_overlay_view.mode = OVERLAY_MODE_HIDDEN;
        }
        if (g_overlay_panel != nil) {
            [g_overlay_panel orderOut:nil];
        }
    }
}

void dicta_macos_overlay_listening(const float *levels) {
    @autoreleasepool {
        ensure_overlay(136.0, 50.0, false);
        g_overlay_view.mode = OVERLAY_MODE_LISTENING;
        [g_overlay_view setLevels:levels];
        [g_overlay_view setNeedsDisplay:YES];
        [g_overlay_panel orderFrontRegardless];
    }
}

void dicta_macos_overlay_processing(float phase) {
    @autoreleasepool {
        ensure_overlay(136.0, 50.0, false);
        g_overlay_view.mode = OVERLAY_MODE_PROCESSING;
        g_overlay_view.phase = phase;
        [g_overlay_view setNeedsDisplay:YES];
        [g_overlay_panel orderFrontRegardless];
    }
}

void dicta_macos_overlay_success(void) {
    @autoreleasepool {
        ensure_overlay(136.0, 50.0, false);
        g_overlay_view.mode = OVERLAY_MODE_SUCCESS;
        [g_overlay_view setNeedsDisplay:YES];
        [g_overlay_panel orderFrontRegardless];
    }
}

void dicta_macos_overlay_error(
    const char *message,
    bool has_text,
    const char *copy_label,
    const char *retry_label,
    const char *dismiss_label
) {
    @autoreleasepool {
        ensure_overlay(316.0, 96.0, true);
        g_overlay_view.mode = OVERLAY_MODE_ERROR;
        g_overlay_view.errorMessage = ns_string(message);
        g_overlay_view.hasText = has_text ? YES : NO;
        g_overlay_view.labelForCopy = ns_string(copy_label);
        g_overlay_view.retryLabel = ns_string(retry_label);
        g_overlay_view.dismissLabel = ns_string(dismiss_label);
        [g_overlay_view setNeedsDisplay:YES];
        [g_overlay_panel orderFrontRegardless];
    }
}

int32_t dicta_macos_frontmost_pid(void) {
    @autoreleasepool {
        NSRunningApplication *app = [NSWorkspace sharedWorkspace].frontmostApplication;
        return app != nil ? (int32_t)app.processIdentifier : -1;
    }
}

bool dicta_macos_ax_trusted(bool prompt) {
    @autoreleasepool {
        if (!prompt) {
            return AXIsProcessTrusted();
        }
        const void *keys[1] = {kAXTrustedCheckOptionPrompt};
        const void *values[1] = {kCFBooleanTrue};
        CFDictionaryRef options = CFDictionaryCreate(
            kCFAllocatorDefault,
            keys,
            values,
            1,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks);
        bool trusted = AXIsProcessTrustedWithOptions(options);
        if (options != NULL) {
            CFRelease(options);
        }
        return trusted;
    }
}

bool dicta_macos_modifiers_released(void) {
    CGEventFlags flags = CGEventSourceFlagsState(kCGEventSourceStateHIDSystemState);
    CGEventFlags mask = (kCGEventFlagMaskShift |
                         kCGEventFlagMaskControl |
                         kCGEventFlagMaskAlternate |
                         kCGEventFlagMaskCommand);
    return (flags & mask) == 0;
}

bool dicta_macos_pasteboard_prepare(
    const char *utf8,
    void **out_snapshot,
    int64_t *out_change_count
) {
    @autoreleasepool {
        if (utf8 == NULL || out_snapshot == NULL || out_change_count == NULL) {
            return false;
        }
        NSPasteboard *pb = [NSPasteboard generalPasteboard];
        NSArray<NSPasteboardItem *> *existing = pb.pasteboardItems;
        NSMutableArray<NSDictionary<NSPasteboardType, NSData *> *> *saved =
            [NSMutableArray arrayWithCapacity:existing.count];
        for (NSPasteboardItem *item in existing) {
            NSMutableDictionary<NSPasteboardType, NSData *> *entry =
                [NSMutableDictionary dictionary];
            for (NSPasteboardType type in item.types) {
                NSData *data = [item dataForType:type];
                if (data != nil) {
                    entry[type] = data;
                }
            }
            if (entry.count > 0) {
                [saved addObject:entry];
            }
        }

        NSString *text = ns_string(utf8);
        NSPasteboardItem *pasteItem = [[NSPasteboardItem alloc] init];
        [pasteItem setString:text forType:NSPasteboardTypeString];
        NSData *empty = [NSData data];
        [pasteItem setData:empty forType:@"org.nspasteboard.TransientType"];
        [pasteItem setData:empty forType:@"org.nspasteboard.AutoGeneratedType"];
        [pasteItem setData:empty forType:@"org.nspasteboard.ConcealedType"];

        [pb clearContents];
        if (![pb writeObjects:@[ pasteItem ]]) {
            *out_snapshot = NULL;
            *out_change_count = 0;
            return false;
        }

        *out_change_count = (int64_t)[pb changeCount];
        *out_snapshot = (__bridge_retained void *)saved;
        return true;
    }
}

bool dicta_macos_paste_cmd_v(void) {
    CGEventSourceRef source = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
    if (source == NULL) {
        return false;
    }
    CGEventRef down = CGEventCreateKeyboardEvent(source, (CGKeyCode)kVK_ANSI_V, true);
    CGEventRef up = CGEventCreateKeyboardEvent(source, (CGKeyCode)kVK_ANSI_V, false);
    if (down == NULL || up == NULL) {
        if (down != NULL) {
            CFRelease(down);
        }
        if (up != NULL) {
            CFRelease(up);
        }
        CFRelease(source);
        return false;
    }
    CGEventSetFlags(down, kCGEventFlagMaskCommand);
    CGEventSetFlags(up, kCGEventFlagMaskCommand);
    CGEventSetIntegerValueField(down, kCGEventSourceUserData, 0xD1C7AD00);
    CGEventSetIntegerValueField(up, kCGEventSourceUserData, 0xD1C7AD00);
    CGEventPost(kCGHIDEventTap, down);
    CGEventPost(kCGHIDEventTap, up);
    CFRelease(down);
    CFRelease(up);
    CFRelease(source);
    return true;
}

void dicta_macos_pasteboard_restore_if_unchanged(
    void *snapshot,
    int64_t expected_change_count
) {
    @autoreleasepool {
        if (snapshot == NULL) {
            return;
        }
        NSArray<NSDictionary<NSPasteboardType, NSData *> *> *saved =
            (__bridge_transfer NSArray<NSDictionary<NSPasteboardType, NSData *> *> *)snapshot;
        NSPasteboard *pb = [NSPasteboard generalPasteboard];
        if ((int64_t)[pb changeCount] != expected_change_count) {
            return;
        }
        [pb clearContents];
        if (saved.count == 0) {
            return;
        }
        NSMutableArray<NSPasteboardItem *> *items =
            [NSMutableArray arrayWithCapacity:saved.count];
        for (NSDictionary<NSPasteboardType, NSData *> *entry in saved) {
            NSPasteboardItem *item = [[NSPasteboardItem alloc] init];
            for (NSPasteboardType type in entry) {
                NSData *data = entry[type];
                if (data != nil) {
                    [item setData:data forType:type];
                }
            }
            [items addObject:item];
        }
        [pb writeObjects:items];
    }
}

void dicta_macos_pasteboard_free_snapshot(void *snapshot) {
    @autoreleasepool {
        if (snapshot == NULL) {
            return;
        }
        id released = (__bridge_transfer id)snapshot;
        (void)released;
    }
}

bool dicta_macos_copy_text(const char *utf8) {
    @autoreleasepool {
        if (utf8 == NULL) {
            return false;
        }
        NSPasteboard *pb = [NSPasteboard generalPasteboard];
        [pb clearContents];
        return [pb setString:ns_string(utf8) forType:NSPasteboardTypeString] ? true : false;
    }
}

void dicta_macos_open_url(const char *url) {
    @autoreleasepool {
        if (url == NULL) {
            return;
        }
        NSURL *nsUrl = [NSURL URLWithString:ns_string(url)];
        if (nsUrl != nil) {
            [[NSWorkspace sharedWorkspace] openURL:nsUrl];
        }
    }
}

void dicta_macos_open_shortcut_picker(
    const char *title,
    const char *prompt,
    const char *cancel_label
) {
    @autoreleasepool {
        if (g_shortcut_picker == nil) {
            g_shortcut_picker = [[DictaShortcutPicker alloc] init];
        }
        [g_shortcut_picker showWithTitle:ns_string(title)
                                  prompt:ns_string(prompt)
                             cancelLabel:ns_string(cancel_label)];
    }
}
