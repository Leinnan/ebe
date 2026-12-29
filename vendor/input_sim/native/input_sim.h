// The C side of input_sim. Each system's file (mac.m, windows.c, x11.c) implements these
// functions; src/input_sim.ebe declares them. A key is a portable ID: the numbers below must
// match `Key::id` in src/key.ebe.
#ifndef EBE_INPUT_SIM_H
#define EBE_INPUT_SIM_H

#include <stddef.h>

enum {
    EIS_A = 0,        // A..Z are 0..25
    EIS_DIGIT0 = 26,  // 0..9 are 26..35
    EIS_F1 = 36,      // F1..F20 are 36..55
    EIS_ENTER = 56,
    EIS_ESCAPE,
    EIS_TAB,
    EIS_SPACE,
    EIS_BACKSPACE,
    EIS_DELETE,
    EIS_INSERT,
    EIS_HOME,
    EIS_END,
    EIS_PAGE_UP,
    EIS_PAGE_DOWN,
    EIS_LEFT,
    EIS_RIGHT,
    EIS_UP,
    EIS_DOWN,
    EIS_CAPS_LOCK,
    EIS_SHIFT,         // 72
    EIS_CONTROL,
    EIS_ALT,
    EIS_META,
    EIS_MINUS,         // 76
    EIS_EQUAL,
    EIS_LEFT_BRACKET,
    EIS_RIGHT_BRACKET,
    EIS_BACKSLASH,
    EIS_SEMICOLON,
    EIS_QUOTE,
    EIS_COMMA,
    EIS_PERIOD,
    EIS_SLASH,
    EIS_GRAVE,
    EIS_VOLUME_UP,     // 87
    EIS_VOLUME_DOWN,
    EIS_MUTE,
    EIS_PLAY_PAUSE,
    EIS_NEXT_TRACK,
    EIS_PREVIOUS_TRACK,
    EIS_COUNT          // 93
};

// The character a key types without modifiers on a US layout, or 0. The backends use it to
// find the key that types the same character on the current layout.
static inline int eis_key_char(int id) {
    if (id >= EIS_A && id < EIS_A + 26) return 'a' + id - EIS_A;
    if (id >= EIS_DIGIT0 && id < EIS_DIGIT0 + 10) return '0' + id - EIS_DIGIT0;
    switch (id) {
    case EIS_MINUS: return '-';
    case EIS_EQUAL: return '=';
    case EIS_LEFT_BRACKET: return '[';
    case EIS_RIGHT_BRACKET: return ']';
    case EIS_BACKSLASH: return '\\';
    case EIS_SEMICOLON: return ';';
    case EIS_QUOTE: return '\'';
    case EIS_COMMA: return ',';
    case EIS_PERIOD: return '.';
    case EIS_SLASH: return '/';
    case EIS_GRAVE: return '`';
    default: return 0;
    }
}

// Presses (down = 1) or releases (down = 0) a key. 0 on success, -1 with a message for
// ebe_input_sim_error.
int ebe_input_sim_key(int id, int down);
// Types UTF-8 text whatever the keyboard layout. 0 or -1 as above.
int ebe_input_sim_text(const char *utf8, size_t length);
// 1 when the system lets this program send input. On macOS, prompt = 1 also asks the user
// to allow it in System Settings.
int ebe_input_sim_trusted(int prompt);
// The message of the last failure on this thread.
const char *ebe_input_sim_error(void);

#endif
