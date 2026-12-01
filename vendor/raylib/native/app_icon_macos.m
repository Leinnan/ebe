// The Dock icon of a program, which macOS shows in place of window icons (GLFW refuses
// those there): for `raylib::set_window_icon_png`.
#import <Cocoa/Cocoa.h>

int ebe_raylib_set_dock_icon(const unsigned char *png, size_t len) {
    @autoreleasepool {
        NSData *data = [NSData dataWithBytes:png length:len];
        NSImage *image = [[NSImage alloc] initWithData:data];
        if (image == nil) {
            return 0;
        }
        [NSApplication sharedApplication];
        [NSApp setApplicationIconImage:image];
        [image release];
        return 1;
    }
}
