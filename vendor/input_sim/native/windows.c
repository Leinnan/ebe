// input_sim on Windows: keyboard input sent with SendInput.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>

#include "input_sim.h"

static __declspec(thread) char error_text[512];

static int fail(const char *message) {
    snprintf(error_text, sizeof error_text, "%s", message);
    return -1;
}

static int fail_system(const char *what) {
    DWORD code = GetLastError();
    WCHAR wide[256];
    char message[512] = "";
    DWORD length = FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, NULL, code, 0,
                                  wide, 256, NULL);
    // the system's message, in UTF-8 and without the line break it ends with
    while (length > 0 && (wide[length - 1] == L'\r' || wide[length - 1] == L'\n' || wide[length - 1] == L' ')) {
        length--;
    }
    int bytes = WideCharToMultiByte(CP_UTF8, 0, wide, (int)length, message, sizeof message - 1, NULL, NULL);
    message[bytes > 0 ? bytes : 0] = 0;
    snprintf(error_text, sizeof error_text, "%s: %s (error %lu)", what, message, (unsigned long)code);
    return -1;
}

const char *ebe_input_sim_error(void) {
    return error_text;
}

int ebe_input_sim_trusted(int prompt) {
    (void)prompt;
    return 1;
}

// The fallback virtual-key codes of the punctuation keys, from a US layout.
static WORD oem_code(int id) {
    switch (id) {
    case EIS_MINUS: return VK_OEM_MINUS;
    case EIS_EQUAL: return VK_OEM_PLUS;
    case EIS_LEFT_BRACKET: return VK_OEM_4;
    case EIS_RIGHT_BRACKET: return VK_OEM_6;
    case EIS_BACKSLASH: return VK_OEM_5;
    case EIS_SEMICOLON: return VK_OEM_1;
    case EIS_QUOTE: return VK_OEM_7;
    case EIS_COMMA: return VK_OEM_COMMA;
    case EIS_PERIOD: return VK_OEM_PERIOD;
    case EIS_SLASH: return VK_OEM_2;
    case EIS_GRAVE: return VK_OEM_3;
    default: return 0;
    }
}

// The virtual-key code of a key, and whether it is an extended key.
static WORD virtual_key(int id, int *extended) {
    *extended = 0;
    // letters and digits have the code of their character on every layout
    if (id >= EIS_A && id < EIS_A + 26) return (WORD)('A' + id - EIS_A);
    if (id >= EIS_DIGIT0 && id < EIS_DIGIT0 + 10) return (WORD)('0' + id - EIS_DIGIT0);
    if (id >= EIS_F1 && id < EIS_F1 + 20) return (WORD)(VK_F1 + id - EIS_F1);
    if (id >= EIS_MINUS && id <= EIS_GRAVE) {
        // the key that types this character on the current layout, without modifiers
        SHORT scan = VkKeyScanW((WCHAR)eis_key_char(id));
        if (scan != -1 && (scan >> 8) == 0) return (WORD)(scan & 0xFF);
        return oem_code(id);
    }
    *extended = 1;
    switch (id) {
    case EIS_INSERT: return VK_INSERT;
    case EIS_DELETE: return VK_DELETE;
    case EIS_HOME: return VK_HOME;
    case EIS_END: return VK_END;
    case EIS_PAGE_UP: return VK_PRIOR;
    case EIS_PAGE_DOWN: return VK_NEXT;
    case EIS_LEFT: return VK_LEFT;
    case EIS_RIGHT: return VK_RIGHT;
    case EIS_UP: return VK_UP;
    case EIS_DOWN: return VK_DOWN;
    case EIS_META: return VK_LWIN;
    case EIS_VOLUME_UP: return VK_VOLUME_UP;
    case EIS_VOLUME_DOWN: return VK_VOLUME_DOWN;
    case EIS_MUTE: return VK_VOLUME_MUTE;
    case EIS_PLAY_PAUSE: return VK_MEDIA_PLAY_PAUSE;
    case EIS_NEXT_TRACK: return VK_MEDIA_NEXT_TRACK;
    case EIS_PREVIOUS_TRACK: return VK_MEDIA_PREV_TRACK;
    default: break;
    }
    *extended = 0;
    switch (id) {
    case EIS_ENTER: return VK_RETURN;
    case EIS_ESCAPE: return VK_ESCAPE;
    case EIS_TAB: return VK_TAB;
    case EIS_SPACE: return VK_SPACE;
    case EIS_BACKSPACE: return VK_BACK;
    case EIS_CAPS_LOCK: return VK_CAPITAL;
    case EIS_SHIFT: return VK_LSHIFT;
    case EIS_CONTROL: return VK_LCONTROL;
    case EIS_ALT: return VK_LMENU;
    default: return 0;
    }
}

static int send_inputs(INPUT *inputs, UINT count) {
    if (SendInput(count, inputs, sizeof(INPUT)) != count) {
        // also when User Interface Privilege Isolation blocks input to an elevated window
        return fail_system("Windows did not accept the input");
    }
    return 0;
}

int ebe_input_sim_key(int id, int down) {
    if (id < 0 || id >= EIS_COUNT) {
        return fail("unknown key");
    }
    int extended;
    WORD vk = virtual_key(id, &extended);
    if (vk == 0) {
        return fail("this key has no virtual-key code on Windows");
    }
    INPUT input;
    ZeroMemory(&input, sizeof input);
    input.type = INPUT_KEYBOARD;
    input.ki.wVk = vk;
    // programs that read scan codes (games, remote desktops) need one as well
    input.ki.wScan = (WORD)MapVirtualKeyW(vk, MAPVK_VK_TO_VSC);
    input.ki.dwFlags = (extended ? KEYEVENTF_EXTENDEDKEY : 0) | (down ? 0 : KEYEVENTF_KEYUP);
    return send_inputs(&input, 1);
}

int ebe_input_sim_text(const char *utf8, size_t length) {
    if (length == 0) {
        return 0;
    }
    int units = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, utf8, (int)length, NULL, 0);
    if (units <= 0) {
        return fail("the text is not UTF-8");
    }
    WCHAR *wide = (WCHAR *)HeapAlloc(GetProcessHeap(), 0, units * sizeof(WCHAR));
    INPUT *inputs = (INPUT *)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, (SIZE_T)units * 2 * sizeof(INPUT));
    if (wide == NULL || inputs == NULL) {
        if (wide) HeapFree(GetProcessHeap(), 0, wide);
        if (inputs) HeapFree(GetProcessHeap(), 0, inputs);
        return fail("out of memory");
    }
    MultiByteToWideChar(CP_UTF8, 0, utf8, (int)length, wide, units);
    for (int i = 0; i < units; i++) {
        for (int up = 0; up < 2; up++) {
            INPUT *input = &inputs[i * 2 + up];
            input->type = INPUT_KEYBOARD;
            input->ki.wScan = wide[i];
            input->ki.dwFlags = KEYEVENTF_UNICODE | (up ? KEYEVENTF_KEYUP : 0);
        }
    }
    int result = send_inputs(inputs, (UINT)units * 2);
    HeapFree(GetProcessHeap(), 0, wide);
    HeapFree(GetProcessHeap(), 0, inputs);
    return result;
}
