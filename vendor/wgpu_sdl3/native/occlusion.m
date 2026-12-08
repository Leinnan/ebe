// What SDL's windows say of being covered, as wgpu's Metal surface reads it.
//
// wgpu-hal's Metal surface gives no frame while the window's `occlusionState` lacks
// `NSWindowOcclusionStateVisible` (gfx-rs/wgpu#9141, against a one-second wait in
// `nextDrawable` for a covered window). AppKit leaves that bit clear for a window it has
// not found visible yet, and for a program started from a terminal that can last the whole
// run: the window then stays black while the program runs (gfx-rs/wgpu#9430; wgpu fixed it
// in #10302, after the 29.0.4 this package builds). SDL's own windows therefore say they are
// visible while AppKit has never said so of them, and while one is the key window of the
// active program, which nothing covers. A window that is hidden or in the Dock is covered
// whatever AppKit says.

#import <AppKit/AppKit.h>
#import <objc/runtime.h>

static char ebe_seen_key;
static NSUInteger (*ebe_appkit_occlusion)(id, SEL);

static NSUInteger ebe_occlusion_state(id self, SEL cmd)
{
    NSUInteger state = ebe_appkit_occlusion(self, cmd);
    if (state & NSWindowOcclusionStateVisible) {
        objc_setAssociatedObject(self, &ebe_seen_key, @YES, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
        return state;
    }
    NSWindow *window = (NSWindow *)self;
    if (![window isVisible] || [window isMiniaturized]) {
        return state;
    }
    BOOL seen = objc_getAssociatedObject(self, &ebe_seen_key) != nil;
    if (!seen || ([NSApp isActive] && [window isKeyWindow])) {
        return state | NSWindowOcclusionStateVisible;
    }
    return state;
}

// Gives the class of `nswindow` (SDL's `SDL3Window`) the `occlusionState` above, once.
void ebe_wgpu_sdl3_follow_occlusion(void *nswindow)
{
    if (!nswindow) {
        return;
    }
    Class cls = object_getClass((__bridge id)nswindow);
    SEL sel = @selector(occlusionState);
    Method appkit = class_getInstanceMethod(cls, sel);
    if (!appkit || method_getImplementation(appkit) == (IMP)ebe_occlusion_state) {
        return;
    }
    // added to the subclass only: NSWindow's own, and every other window's, stay AppKit's
    ebe_appkit_occlusion = (NSUInteger (*)(id, SEL))method_getImplementation(appkit);
    class_addMethod(cls, sel, (IMP)ebe_occlusion_state, method_getTypeEncoding(appkit));
}
