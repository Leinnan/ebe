#include "shellcore.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int assert_eq_i32(int32_t got, int32_t want, const char *label) {
    if (got != want) {
        fprintf(stderr, "FAIL %s: got %d, want %d\n", label, got, want);
        return 1;
    }
    return 0;
}

int main(void) {
    ShellcoreCore *core = shellcore_new(NULL, 0, NULL, NULL);
    if (!core) {
        ShellcoreBuffer err = shellcore_error(NULL);
        fprintf(stderr, "shellcore_new failed: %.*s\n", (int)err.len, (const char *)err.ptr);
        shellcore_buffer_free(err);
        return 1;
    }
    uint64_t schema = shellcore_schema(core);
    if (schema == 0) {
        fprintf(stderr, "FAIL: schema is 0\n");
        return 1;
    }
    /* Launch unit variant as MessagePack fixstr("Launch") */
    const uint8_t launch[] = {0xa6, 'L', 'a', 'u', 'n', 'c', 'h'};
    ShellcoreBuffer reqs = {NULL, 0};
    if (assert_eq_i32(shellcore_update(core, launch, sizeof(launch), &reqs), SHELLCORE_OK, "launch")) return 1;
    shellcore_buffer_free(reqs);

    ShellcoreBuffer view = {NULL, 0};
    if (assert_eq_i32(shellcore_view(core, &view), SHELLCORE_OK, "view")) return 1;
    if (view.len == 0) {
        fprintf(stderr, "FAIL: empty view\n");
        return 1;
    }
    shellcore_buffer_free(view);

    /* TriggerPanic resets core safely */
    const uint8_t boom[] = {0xac, 'T', 'r', 'i', 'g', 'g', 'e', 'r', 'P', 'a', 'n', 'i', 'c'};
    if (assert_eq_i32(shellcore_update(core, boom, sizeof(boom), &reqs), SHELLCORE_RESET, "panic reset")) return 1;
    shellcore_buffer_free(reqs);

    ShellcoreBuffer err = shellcore_error(core);
    printf("c harness ok (schema=%llu, reset_msg=%.*s)\n",
           (unsigned long long)schema, (int)err.len, (const char *)err.ptr);
    shellcore_buffer_free(err);
    shellcore_free(core);
    return 0;
}
