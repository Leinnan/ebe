// Where an iOS program that uses this package starts (`-e _ebe_ios_entry`).
//
// An iOS app does not own its main loop: UIKit does, and calls the app. SDL turns that
// round for programs written as a loop of their own: `SDL_RunApp` starts UIKit, which calls
// the program's `main` once the app has launched, and SDL lets UIKit do its work each time
// the program asks for events. UIKit never returns, so the program ends when `main` does.
//
// A program that is not in an app (a test, or a tool started with `simctl spawn`) has no
// screen to ask for and starts at `main` as on any system.

#import <AVFoundation/AVFoundation.h>
#import <Foundation/Foundation.h>
#import <UIKit/UIKit.h>
#include <stdlib.h>
#include <string.h>

#define SDL_MAIN_HANDLED
#include <SDL3/SDL.h>
#include <SDL3/SDL_main.h>

extern int main(int argc, char **argv);

static int run_main(int argc, char **argv) {
    exit(main(argc, argv));
}

int ebe_ios_entry(int argc, char **argv) {
    @autoreleasepool {
        if ([[NSBundle mainBundle] bundleIdentifier] == nil) {
            return main(argc, argv);
        }
    }
    return SDL_RunApp(argc, argv, run_main, NULL);
}

// What follows asks UIKit for what SDL does not tell: all of it on the main thread, which
// is the one an app's `main` runs on.
static void on_main(void (^block)(void)) {
    if ([NSThread isMainThread]) {
        block();
    } else {
        dispatch_sync(dispatch_get_main_queue(), block);
    }
}

// A tap of the motor: 0 light, 1 medium, 2 heavy.
void ebe_sdl3_haptic(int strength) {
    on_main(^{
        static UIImpactFeedbackGenerator *made[3];
        int which = strength < 0 ? 0 : strength > 2 ? 2 : strength;
        if (made[which] == nil) {
            UIImpactFeedbackStyle style = which == 0 ? UIImpactFeedbackStyleLight : which == 1 ? UIImpactFeedbackStyleMedium : UIImpactFeedbackStyleHeavy;
            made[which] = [[UIImpactFeedbackGenerator alloc] initWithStyle:style];
        }
        [made[which] impactOccurred];
        [made[which] prepare];
    });
}

// The system's accessibility settings: bit 1 Reduce Motion, 2 Increase Contrast, 4 Bold
// Text, 8 VoiceOver running. -1 where there is no app to ask.
int ebe_sdl3_accessibility(void) {
    __block int flags = 0;
    if ([[NSBundle mainBundle] bundleIdentifier] == nil) {
        return -1;
    }
    on_main(^{
        if (UIAccessibilityIsReduceMotionEnabled()) {
            flags |= 1;
        }
        if (UIAccessibilityDarkerSystemColorsEnabled()) {
            flags |= 2;
        }
        if (UIAccessibilityIsBoldTextEnabled()) {
            flags |= 4;
        }
        if (UIAccessibilityIsVoiceOverRunning()) {
            flags |= 8;
        }
    });
    return flags;
}

// The size of text the user asked the system for, as UIKit names it
// ("UICTContentSizeCategoryL"); kept until the next call.
const char *ebe_sdl3_text_size(void) {
    static char name[64];
    name[0] = 0;
    if ([[NSBundle mainBundle] bundleIdentifier] == nil) {
        return name;
    }
    on_main(^{
        NSString *category = [UIApplication sharedApplication].preferredContentSizeCategory;
        if (category != nil) {
            strlcpy(name, category.UTF8String, sizeof name);
        }
    });
    return name;
}

// What UIKit says of the window's edges: the safe area's insets in points (top, bottom,
// left, right), the edges whose system gestures the app puts off (a UIRectEdge) and
// whether the home indicator hides itself. False without a window of UIKit's.
bool ebe_sdl3_screen_edges(SDL_Window *window, float *insets, unsigned *deferred, bool *indicator_hidden) {
    __block bool known = false;
    on_main(^{
        UIWindow *uikit = (__bridge UIWindow *)SDL_GetPointerProperty(SDL_GetWindowProperties(window), SDL_PROP_WINDOW_UIKIT_WINDOW_POINTER, NULL);
        if (uikit == nil) {
            return;
        }
        UIView *view = uikit.rootViewController.view ?: uikit;
        UIEdgeInsets safe = view.safeAreaInsets;
        insets[0] = (float)safe.top;
        insets[1] = (float)safe.bottom;
        insets[2] = (float)safe.left;
        insets[3] = (float)safe.right;
        UIViewController *controller = uikit.rootViewController;
        *deferred = controller ? (unsigned)controller.preferredScreenEdgesDeferringSystemGestures : 0;
        *indicator_hidden = controller ? controller.prefersHomeIndicatorAutoHidden : false;
        known = true;
    });
    return known;
}

// How the app's sound sits among other apps': whether the Ring/Silent switch mutes it,
// whether other apps' sound goes on under it, and whether that is made quieter meanwhile.
// SDL sets a session of its own whenever a sound device opens or closes, so this is called
// after the device is open.
bool ebe_sdl3_audio_session(bool silent_switch, bool mix, bool duck) {
    AVAudioSession *session = [AVAudioSession sharedInstance];
    NSString *category = silent_switch ? (mix ? AVAudioSessionCategoryAmbient : AVAudioSessionCategorySoloAmbient) : AVAudioSessionCategoryPlayback;
    AVAudioSessionCategoryOptions options = 0;
    if (mix && !silent_switch) {
        options |= AVAudioSessionCategoryOptionMixWithOthers;
    }
    if (mix && duck) {
        options |= AVAudioSessionCategoryOptionMixWithOthers | AVAudioSessionCategoryOptionDuckOthers;
    }
    NSError *error = nil;
    if (![session setCategory:category mode:AVAudioSessionModeDefault options:options error:&error]) {
        return false;
    }
    return [session setActive:YES error:&error];
}
