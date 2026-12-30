#include <stdint.h>
#include <stdlib.h>

#if defined(_WIN32)
#include <windows.h>

typedef struct EbePanicFrame {
    CONTEXT ctx;
    volatile LONG jumped;
    struct EbePanicFrame *prev;
} EbePanicFrame;

#if defined(_MSC_VER)
static __declspec(thread) EbePanicFrame *ebe_panic_env = NULL;
#define EBE_NOINLINE __declspec(noinline)
#else
static _Thread_local EbePanicFrame *ebe_panic_env = NULL;
#define EBE_NOINLINE __attribute__((noinline))
#endif

EBE_NOINLINE int32_t ebe_panic_guard(void (*body)(void *), void *ctx) {
    EbePanicFrame frame;
    frame.jumped = 0;
    frame.prev = ebe_panic_env;
    ebe_panic_env = &frame;
    RtlCaptureContext(&frame.ctx);
    if (frame.jumped == 0) {
        body(ctx);
        ebe_panic_env = frame.prev;
        return 0;
    }
    ebe_panic_env = frame.prev;
    return 1;
}

void ebe_panic_jump(void) {
    EbePanicFrame *frame = ebe_panic_env;
    if (frame == NULL) {
        abort();
    }
    frame->jumped = 1;
    RtlRestoreContext(&frame->ctx, NULL);
    abort();
}

#elif !defined(__EMSCRIPTEN__)
#include <setjmp.h>

static _Thread_local jmp_buf *ebe_panic_env = NULL;

int32_t ebe_panic_guard(void (*body)(void *), void *ctx) {
    jmp_buf env;
    jmp_buf *volatile prev = ebe_panic_env;
    ebe_panic_env = &env;
    if (_setjmp(env) == 0) {
        body(ctx);
        ebe_panic_env = prev;
        return 0;
    }
    ebe_panic_env = prev;
    return 1;
}

void ebe_panic_jump(void) {
    jmp_buf *env = ebe_panic_env;
    if (env == NULL) {
        abort();
    }
    _longjmp(*env, 1);
}

#else

int32_t ebe_panic_guard(void (*body)(void *), void *ctx) {
    body(ctx);
    return 0;
}

void ebe_panic_jump(void) {
    abort();
}

#endif
