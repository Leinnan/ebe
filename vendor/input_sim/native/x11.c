// input_sim on Linux: key events sent to the X server with the XTest extension. libX11 and
// libXtst are loaded while the program runs, so building needs neither their headers nor
// their libraries, and a program without an X display gets an error instead of failing to
// start. Under Wayland the events reach only programs that run through XWayland.
#include <dlfcn.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "input_sim.h"

typedef struct Display Display;
typedef unsigned long KeySym;
typedef unsigned char KeyCode;

static Display *(*x_open_display)(const char *);
static KeyCode (*x_keysym_to_keycode)(Display *, KeySym);
static int (*x_sync)(Display *, int);
static int (*x_display_keycodes)(Display *, int *, int *);
static KeySym *(*x_get_keyboard_mapping)(Display *, KeyCode, int, int *);
static int (*x_change_keyboard_mapping)(Display *, int, int, KeySym *, int);
static int (*x_free)(void *);
static int (*xtest_fake_key_event)(Display *, unsigned int, int, unsigned long);

static __thread char error_text[512];
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static Display *display;
static const char *open_failure;

static int fail(const char *message) {
    snprintf(error_text, sizeof error_text, "%s", message);
    return -1;
}

const char *ebe_input_sim_error(void) {
    return error_text;
}

int ebe_input_sim_trusted(int prompt) {
    (void)prompt;
    return 1;
}

#define LOAD(lib, name, var)                                       \
    do {                                                           \
        *(void **)(&var) = dlsym(lib, name);                       \
        if (var == NULL) return open_failure = "missing " name;    \
    } while (0)

// Loads the libraries and opens the display once. Returns NULL or why it failed. Called with
// the lock held.
static const char *open_x(void) {
    if (display != NULL) return NULL;
    if (open_failure != NULL) return open_failure;
    void *x11 = dlopen("libX11.so.6", RTLD_NOW | RTLD_GLOBAL);
    if (x11 == NULL) return open_failure = "libX11.so.6 is not installed";
    void *xtst = dlopen("libXtst.so.6", RTLD_NOW);
    if (xtst == NULL) return open_failure = "libXtst.so.6 (the XTest extension) is not installed";
    LOAD(x11, "XOpenDisplay", x_open_display);
    LOAD(x11, "XKeysymToKeycode", x_keysym_to_keycode);
    LOAD(x11, "XSync", x_sync);
    LOAD(x11, "XDisplayKeycodes", x_display_keycodes);
    LOAD(x11, "XGetKeyboardMapping", x_get_keyboard_mapping);
    LOAD(x11, "XChangeKeyboardMapping", x_change_keyboard_mapping);
    LOAD(x11, "XFree", x_free);
    LOAD(xtst, "XTestFakeKeyEvent", xtest_fake_key_event);
    display = x_open_display(NULL);
    if (display == NULL) {
        // not remembered: DISPLAY may be set later
        return "cannot open the X display (is DISPLAY set? Wayland needs XWayland)";
    }
    return NULL;
}

// The X key symbol of a key.
static KeySym key_symbol(int id) {
    int c = eis_key_char(id);
    if (c != 0) return (KeySym)c;
    if (id >= EIS_F1 && id < EIS_F1 + 20) return 0xFFBE + (KeySym)(id - EIS_F1);
    switch (id) {
    case EIS_ENTER: return 0xFF0D;
    case EIS_ESCAPE: return 0xFF1B;
    case EIS_TAB: return 0xFF09;
    case EIS_SPACE: return 0x20;
    case EIS_BACKSPACE: return 0xFF08;
    case EIS_DELETE: return 0xFFFF;
    case EIS_INSERT: return 0xFF63;
    case EIS_HOME: return 0xFF50;
    case EIS_END: return 0xFF57;
    case EIS_PAGE_UP: return 0xFF55;
    case EIS_PAGE_DOWN: return 0xFF56;
    case EIS_LEFT: return 0xFF51;
    case EIS_RIGHT: return 0xFF53;
    case EIS_UP: return 0xFF52;
    case EIS_DOWN: return 0xFF54;
    case EIS_CAPS_LOCK: return 0xFFE5;
    case EIS_SHIFT: return 0xFFE1;
    case EIS_CONTROL: return 0xFFE3;
    case EIS_ALT: return 0xFFE9;
    case EIS_META: return 0xFFEB;
    case EIS_VOLUME_UP: return 0x1008FF13;
    case EIS_VOLUME_DOWN: return 0x1008FF11;
    case EIS_MUTE: return 0x1008FF12;
    case EIS_PLAY_PAUSE: return 0x1008FF14;
    case EIS_NEXT_TRACK: return 0x1008FF17;
    case EIS_PREVIOUS_TRACK: return 0x1008FF16;
    default: return 0;
    }
}

int ebe_input_sim_key(int id, int down) {
    if (id < 0 || id >= EIS_COUNT) {
        return fail("unknown key");
    }
    pthread_mutex_lock(&lock);
    const char *failure = open_x();
    if (failure != NULL) {
        pthread_mutex_unlock(&lock);
        return fail(failure);
    }
    KeyCode code = x_keysym_to_keycode(display, key_symbol(id));
    if (code == 0) {
        pthread_mutex_unlock(&lock);
        return fail("the keyboard layout has no key for it");
    }
    xtest_fake_key_event(display, code, down ? 1 : 0, 0);
    x_sync(display, 0);
    pthread_mutex_unlock(&lock);
    return 0;
}

// Decodes one UTF-8 character at *at and moves past it, or returns -1 for a malformed one.
static long next_char(const unsigned char *text, size_t length, size_t *at) {
    unsigned char b = text[*at];
    int extra = b < 0x80 ? 0 : (b & 0xE0) == 0xC0 ? 1 : (b & 0xF0) == 0xE0 ? 2 : (b & 0xF8) == 0xF0 ? 3 : -1;
    if (extra < 0 || *at + extra >= length) return -1;
    long c = extra == 0 ? b : b & (0x3F >> extra);
    for (int i = 1; i <= extra; i++) {
        unsigned char next = text[*at + i];
        if ((next & 0xC0) != 0x80) return -1;
        c = (c << 6) | (next & 0x3F);
    }
    *at += extra + 1;
    return c;
}

// The key symbol that types a character: Latin-1 directly, the rest as Unicode key symbols.
static KeySym char_symbol(long c) {
    if (c == '\n' || c == '\r') return 0xFF0D;
    if (c == '\t') return 0xFF09;
    if (c == 0x08) return 0xFF08;
    if ((c >= 0x20 && c < 0x7F) || (c >= 0xA0 && c <= 0xFF)) return (KeySym)c;
    return 0x01000000 | (KeySym)c;
}

// Types text the way xdotool does: each character goes on a key code that the layout leaves
// empty, and that key code is pressed and released, so the character arrives whatever the
// layout and the shift level. Programs translate a key event with the mapping they know when
// they handle it, which may be later. So a spare key code keeps its character: a character
// that is already on one is typed without a change, and a spare is remapped only when all of
// them hold other characters (the least recently used one, after a pause if this call used
// it). The spares are cleared when the program exits.
#define SPARES 16
static int spare_code[SPARES];
static KeySym spare_symbol[SPARES];
static unsigned long spare_used[SPARES];
static int spares = -1;
static unsigned long use_count;

static void clear_spares(void) {
    pthread_mutex_lock(&lock);
    if (display != NULL && spares > 0) {
        KeySym none[2] = {0, 0};
        for (int i = 0; i < spares; i++) {
            if (spare_symbol[i] != 0) x_change_keyboard_mapping(display, spare_code[i], 2, none, 1);
        }
        x_sync(display, 0);
    }
    pthread_mutex_unlock(&lock);
}

// Finds the empty key codes once. Called with the lock held.
static const char *find_spares(void) {
    if (spares >= 0) return spares > 0 ? NULL : "the keyboard mapping has no free key code to type with";
    int min = 0, max = 0, per = 0;
    x_display_keycodes(display, &min, &max);
    KeySym *map = x_get_keyboard_mapping(display, (KeyCode)min, max - min + 1, &per);
    if (map == NULL) return "cannot read the keyboard mapping";
    spares = 0;
    for (int code = max; code >= min && spares < SPARES; code--) {
        int empty = 1;
        for (int i = 0; i < per; i++) {
            if (map[(code - min) * per + i] != 0) empty = 0;
        }
        if (empty) {
            spare_code[spares] = code;
            spare_symbol[spares] = 0;
            spare_used[spares] = 0;
            spares++;
        }
    }
    x_free(map);
    if (spares == 0) return "the keyboard mapping has no free key code to type with";
    atexit(clear_spares);
    return NULL;
}

int ebe_input_sim_text(const char *utf8, size_t length) {
    pthread_mutex_lock(&lock);
    const char *failure = open_x();
    if (failure == NULL) failure = find_spares();
    if (failure != NULL) {
        pthread_mutex_unlock(&lock);
        return fail(failure);
    }
    const unsigned long first_use = use_count + 1;
    const unsigned char *text = (const unsigned char *)utf8;
    size_t at = 0;
    int result = 0;
    while (at < length) {
        long c = next_char(text, length, &at);
        if (c < 0) {
            result = fail("the text is not UTF-8");
            break;
        }
        KeySym symbol = char_symbol(c);
        int pick = -1;
        for (int i = 0; i < spares; i++) {
            if (spare_symbol[i] == symbol) pick = i;
        }
        if (pick < 0) {
            pick = 0;
            for (int i = 1; i < spares; i++) {
                if (spare_used[i] < spare_used[pick]) pick = i;
            }
            if (spare_used[pick] >= first_use) {
                // this call typed with it: let programs catch up before it changes
                x_sync(display, 0);
                usleep(20000);
            }
            KeySym symbols[2] = {symbol, symbol};
            x_change_keyboard_mapping(display, spare_code[pick], 2, symbols, 1);
            spare_symbol[pick] = symbol;
            x_sync(display, 0);
        }
        spare_used[pick] = ++use_count;
        xtest_fake_key_event(display, (unsigned int)spare_code[pick], 1, 0);
        xtest_fake_key_event(display, (unsigned int)spare_code[pick], 0, 0);
    }
    x_sync(display, 0);
    pthread_mutex_unlock(&lock);
    return result;
}
