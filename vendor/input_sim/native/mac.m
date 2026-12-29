// input_sim on macOS: keyboard events posted with CoreGraphics, media keys as AppKit's
// system-defined events, and the keyboard layout read with Text Input Sources.
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <Carbon/Carbon.h>
#include <IOKit/hidsystem/ev_keymap.h>
#include <pthread.h>
#include <stdio.h>
#include <string.h>

#include "input_sim.h"

static _Thread_local char error_text[512];

static int fail(const char *message) {
    snprintf(error_text, sizeof error_text, "%s", message);
    return -1;
}

const char *ebe_input_sim_error(void) {
    return error_text;
}

int ebe_input_sim_trusted(int prompt) {
    @autoreleasepool {
        NSDictionary *options = @{(__bridge id)kAXTrustedCheckOptionPrompt: @(prompt ? YES : NO)};
        return AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options) ? 1 : 0;
    }
}

static int not_trusted(void) {
    return fail("macOS does not let this program send input: allow the app that runs it in "
                "System Settings > Privacy & Security > Accessibility");
}

// Virtual key codes of a US (ANSI) keyboard, by portable ID; 0xFFFF where a key has none.
static CGKeyCode ansi_code(int id) {
    static const CGKeyCode letters[26] = {
        kVK_ANSI_A, kVK_ANSI_B, kVK_ANSI_C, kVK_ANSI_D, kVK_ANSI_E, kVK_ANSI_F, kVK_ANSI_G,
        kVK_ANSI_H, kVK_ANSI_I, kVK_ANSI_J, kVK_ANSI_K, kVK_ANSI_L, kVK_ANSI_M, kVK_ANSI_N,
        kVK_ANSI_O, kVK_ANSI_P, kVK_ANSI_Q, kVK_ANSI_R, kVK_ANSI_S, kVK_ANSI_T, kVK_ANSI_U,
        kVK_ANSI_V, kVK_ANSI_W, kVK_ANSI_X, kVK_ANSI_Y, kVK_ANSI_Z};
    static const CGKeyCode digits[10] = {
        kVK_ANSI_0, kVK_ANSI_1, kVK_ANSI_2, kVK_ANSI_3, kVK_ANSI_4,
        kVK_ANSI_5, kVK_ANSI_6, kVK_ANSI_7, kVK_ANSI_8, kVK_ANSI_9};
    static const CGKeyCode functions[20] = {
        kVK_F1, kVK_F2, kVK_F3, kVK_F4, kVK_F5, kVK_F6, kVK_F7, kVK_F8, kVK_F9, kVK_F10,
        kVK_F11, kVK_F12, kVK_F13, kVK_F14, kVK_F15, kVK_F16, kVK_F17, kVK_F18, kVK_F19, kVK_F20};
    if (id >= EIS_A && id < EIS_A + 26) return letters[id - EIS_A];
    if (id >= EIS_DIGIT0 && id < EIS_DIGIT0 + 10) return digits[id - EIS_DIGIT0];
    if (id >= EIS_F1 && id < EIS_F1 + 20) return functions[id - EIS_F1];
    switch (id) {
    case EIS_ENTER: return kVK_Return;
    case EIS_ESCAPE: return kVK_Escape;
    case EIS_TAB: return kVK_Tab;
    case EIS_SPACE: return kVK_Space;
    case EIS_BACKSPACE: return kVK_Delete;
    case EIS_DELETE: return kVK_ForwardDelete;
    case EIS_INSERT: return kVK_Help;
    case EIS_HOME: return kVK_Home;
    case EIS_END: return kVK_End;
    case EIS_PAGE_UP: return kVK_PageUp;
    case EIS_PAGE_DOWN: return kVK_PageDown;
    case EIS_LEFT: return kVK_LeftArrow;
    case EIS_RIGHT: return kVK_RightArrow;
    case EIS_UP: return kVK_UpArrow;
    case EIS_DOWN: return kVK_DownArrow;
    case EIS_CAPS_LOCK: return kVK_CapsLock;
    case EIS_SHIFT: return kVK_Shift;
    case EIS_CONTROL: return kVK_Control;
    case EIS_ALT: return kVK_Option;
    case EIS_META: return kVK_Command;
    case EIS_MINUS: return kVK_ANSI_Minus;
    case EIS_EQUAL: return kVK_ANSI_Equal;
    case EIS_LEFT_BRACKET: return kVK_ANSI_LeftBracket;
    case EIS_RIGHT_BRACKET: return kVK_ANSI_RightBracket;
    case EIS_BACKSLASH: return kVK_ANSI_Backslash;
    case EIS_SEMICOLON: return kVK_ANSI_Semicolon;
    case EIS_QUOTE: return kVK_ANSI_Quote;
    case EIS_COMMA: return kVK_ANSI_Comma;
    case EIS_PERIOD: return kVK_ANSI_Period;
    case EIS_SLASH: return kVK_ANSI_Slash;
    case EIS_GRAVE: return kVK_ANSI_Grave;
    default: return 0xFFFF;
    }
}

// The key code that types each ASCII character on the current layout, learned on the main
// thread (Text Input Sources must be called there) and used from any thread.
static pthread_mutex_t layout_lock = PTHREAD_MUTEX_INITIALIZER;
static CGKeyCode layout_codes[128];
static unsigned char layout_known[128];

static void learn_layout(void) {
    if (!pthread_main_np()) {
        return;
    }
    CGKeyCode codes[128];
    unsigned char known[128];
    memset(known, 0, sizeof known);
    TISInputSourceRef source = TISCopyCurrentKeyboardLayoutInputSource();
    if (source == NULL) {
        return;
    }
    CFDataRef data = (CFDataRef)TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
    if (data != NULL) {
        const UCKeyboardLayout *layout = (const UCKeyboardLayout *)CFDataGetBytePtr(data);
        // ascending, so the main keys come before the keypad's
        for (UInt16 code = 0; code < 128; code++) {
            UInt32 dead = 0;
            UniChar chars[4];
            UniCharCount count = 0;
            OSStatus status = UCKeyTranslate(layout, code, kUCKeyActionDisplay, 0, LMGetKbdType(),
                                             kUCKeyTranslateNoDeadKeysBit, &dead, 4, &count, chars);
            if (status == noErr && count == 1 && chars[0] < 128) {
                int c = chars[0];
                if (c >= 'A' && c <= 'Z') c += 'a' - 'A';
                if (!known[c]) {
                    known[c] = 1;
                    codes[c] = code;
                }
            }
        }
    }
    CFRelease(source);
    pthread_mutex_lock(&layout_lock);
    memcpy(layout_codes, codes, sizeof codes);
    memcpy(layout_known, known, sizeof known);
    pthread_mutex_unlock(&layout_lock);
}

static CGKeyCode key_code(int id) {
    int c = eis_key_char(id);
    if (c != 0) {
        learn_layout();
        pthread_mutex_lock(&layout_lock);
        int known = layout_known[c];
        CGKeyCode code = layout_codes[c];
        pthread_mutex_unlock(&layout_lock);
        if (known) return code;
    }
    return ansi_code(id);
}

// The modifiers this program holds down. Posted events carry them as flags, which is what
// applications read for shortcuts.
static pthread_mutex_t flags_lock = PTHREAD_MUTEX_INITIALIZER;
static CGEventFlags held_flags = 0;

static CGEventFlags modifier_flag(int id) {
    switch (id) {
    case EIS_SHIFT: return kCGEventFlagMaskShift;
    case EIS_CONTROL: return kCGEventFlagMaskControl;
    case EIS_ALT: return kCGEventFlagMaskAlternate;
    case EIS_META: return kCGEventFlagMaskCommand;
    default: return 0;
    }
}

static int media_key(int id, int down) {
    int type;
    switch (id) {
    case EIS_VOLUME_UP: type = NX_KEYTYPE_SOUND_UP; break;
    case EIS_VOLUME_DOWN: type = NX_KEYTYPE_SOUND_DOWN; break;
    case EIS_MUTE: type = NX_KEYTYPE_MUTE; break;
    case EIS_PLAY_PAUSE: type = NX_KEYTYPE_PLAY; break;
    case EIS_NEXT_TRACK: type = NX_KEYTYPE_NEXT; break;
    case EIS_PREVIOUS_TRACK: type = NX_KEYTYPE_PREVIOUS; break;
    default: return fail("unknown key");
    }
    @autoreleasepool {
        int state = down ? 0xA : 0xB;
        NSEvent *event = [NSEvent otherEventWithType:NSEventTypeSystemDefined
                                            location:NSZeroPoint
                                       modifierFlags:(NSEventModifierFlags)(state << 8)
                                           timestamp:0
                                        windowNumber:0
                                             context:nil
                                             subtype:8
                                               data1:(type << 16) | (state << 8)
                                               data2:-1];
        CGEventRef cg = [event CGEvent];
        if (cg == NULL) {
            return fail("could not make a media key event");
        }
        CGEventPost(kCGHIDEventTap, cg);
    }
    return 0;
}

int ebe_input_sim_key(int id, int down) {
    if (id < 0 || id >= EIS_COUNT) {
        return fail("unknown key");
    }
    if (!AXIsProcessTrusted()) {
        return not_trusted();
    }
    if (id >= EIS_VOLUME_UP) {
        return media_key(id, down);
    }
    CGKeyCode code = key_code(id);
    if (code == 0xFFFF) {
        return fail("this key has no key code on macOS");
    }
    CGEventSourceRef source = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
    CGEventRef event = CGEventCreateKeyboardEvent(source, code, down ? true : false);
    if (source != NULL) CFRelease(source);
    if (event == NULL) {
        return fail("could not make a keyboard event");
    }
    pthread_mutex_lock(&flags_lock);
    CGEventFlags flag = modifier_flag(id);
    if (flag != 0) {
        held_flags = down ? (held_flags | flag) : (held_flags & ~flag);
    }
    CGEventSetFlags(event, held_flags);
    pthread_mutex_unlock(&flags_lock);
    CGEventPost(kCGHIDEventTap, event);
    CFRelease(event);
    return 0;
}

int ebe_input_sim_text(const char *utf8, size_t length) {
    if (!AXIsProcessTrusted()) {
        return not_trusted();
    }
    @autoreleasepool {
        NSString *text = [[NSString alloc] initWithBytes:utf8 length:length encoding:NSUTF8StringEncoding];
        if (text == nil) {
            return fail("the text is not UTF-8");
        }
        NSUInteger total = [text length];
        unichar units[20];
        NSUInteger at = 0;
        while (at < total) {
            // CoreGraphics takes at most 20 UTF-16 units per event; never split a surrogate pair
            NSUInteger count = total - at < 20 ? total - at : 20;
            if (count == 20 && CFStringIsSurrogateHighCharacter([text characterAtIndex:at + count - 1])) {
                count -= 1;
            }
            [text getCharacters:units range:NSMakeRange(at, count)];
            for (int down = 1; down >= 0; down--) {
                CGEventRef event = CGEventCreateKeyboardEvent(NULL, 0, down ? true : false);
                if (event == NULL) {
                    return fail("could not make a keyboard event");
                }
                CGEventSetFlags(event, 0);
                CGEventKeyboardSetUnicodeString(event, count, units);
                CGEventPost(kCGHIDEventTap, event);
                CFRelease(event);
            }
            at += count;
        }
    }
    return 0;
}
