#include "shellcore.h"

#include <stdlib.h>
#include <string.h>

#if defined(_WIN32)
#include <windows.h>
#define SHELLCORE_THREAD_LOCAL __declspec(thread)
#else
#include <pthread.h>
#define SHELLCORE_THREAD_LOCAL _Thread_local
#endif

#if defined(__ANDROID__)
#include <android/log.h>
#elif defined(__APPLE__)
#include <os/log.h>
#endif

extern void *shellcore_app(void);

typedef struct ShellcoreVTable {
    void (*anchor)(void);
    void (*init_runtime)(void);
    void (*set_log_cb)(void (*cb)(int32_t, const uint8_t *, size_t));
    void *(*core_new)(
        const uint8_t *cfg_ptr,
        size_t cfg_len,
        ShellcoreWakeFn wake,
        void *wake_ctx,
        uint8_t **err_ptr,
        size_t *err_len
    );
    int32_t (*core_start)(void *core, uint8_t **out_ptr, size_t *out_len);
    int32_t (*core_update)(
        void *core,
        const uint8_t *ev_ptr,
        size_t ev_len,
        uint8_t **out_ptr,
        size_t *out_len
    );
    int32_t (*core_resolve)(
        void *core,
        uint64_t id,
        const uint8_t *out_data,
        size_t out_data_len,
        uint8_t **out_ptr,
        size_t *out_len
    );
    int32_t (*core_cancel)(void *core, uint64_t id);
    int32_t (*core_poll)(void *core, uint8_t **out_ptr, size_t *out_len);
    int32_t (*core_view)(void *core, uint8_t **out_ptr, size_t *out_len);
    int32_t (*core_view_delta)(void *core, uint8_t **out_ptr, size_t *out_len);
    int32_t (*core_recording)(void *core, uint8_t **out_ptr, size_t *out_len);
    int32_t (*core_crash_recording)(void *core, uint8_t **out_ptr, size_t *out_len);
    uint64_t (*core_schema)(void *core);
    void (*core_error)(void *core, uint8_t **out_ptr, size_t *out_len);
    void (*core_free)(void *core);
} ShellcoreVTable;

static ShellcoreLogFn g_log_fn = NULL;
static void *g_log_ctx = NULL;
/* Why the last shellcore_new on this thread failed. */
static SHELLCORE_THREAD_LOCAL uint8_t *g_init_err_ptr = NULL;
static SHELLCORE_THREAD_LOCAL size_t g_init_err_len = 0;

static void shellcore_log_trampoline(int32_t level, const uint8_t *ptr, size_t len) {
    ShellcoreLogFn fn = g_log_fn;
    void *ctx = g_log_ctx;
    if (fn != NULL) {
        fn(level, ptr, len, ctx);
        return;
    }
    char stack_buf[512];
    size_t n = len < sizeof(stack_buf) - 1 ? len : sizeof(stack_buf) - 1;
    if (ptr != NULL && n > 0) {
        memcpy(stack_buf, ptr, n);
    }
    stack_buf[n] = '\0';
#if defined(__ANDROID__)
    int prio = level >= 2 ? ANDROID_LOG_FATAL : (level == 1 ? ANDROID_LOG_WARN : ANDROID_LOG_INFO);
    __android_log_write(prio, "shellcore", stack_buf);
#elif defined(__APPLE__)
    os_log_type_t type = level >= 2 ? OS_LOG_TYPE_FAULT : (level == 1 ? OS_LOG_TYPE_ERROR : OS_LOG_TYPE_DEFAULT);
    os_log_with_type(OS_LOG_DEFAULT, type, "%{public}s", stack_buf);
#elif defined(_WIN32)
    OutputDebugStringA(stack_buf);
#else
    (void)stack_buf;
#endif
}

/* shellcore_app() builds a new table on every call, so it is called once and the result kept. */
static const ShellcoreVTable *g_vtable = NULL;

static void load_vtable(void) {
    const ShellcoreVTable *vt = (const ShellcoreVTable *)shellcore_app();
    if (vt != NULL && vt->init_runtime != NULL) {
        vt->init_runtime();
    }
    g_vtable = vt;
}

#if defined(_WIN32)
static INIT_ONCE g_vtable_once = INIT_ONCE_STATIC_INIT;

static BOOL CALLBACK load_vtable_once(PINIT_ONCE once, PVOID parameter, PVOID *context) {
    (void)once;
    (void)parameter;
    (void)context;
    load_vtable();
    return TRUE;
}

static const ShellcoreVTable *vtable(void) {
    InitOnceExecuteOnce(&g_vtable_once, load_vtable_once, NULL, NULL);
    return g_vtable;
}
#else
static pthread_once_t g_vtable_once = PTHREAD_ONCE_INIT;

static const ShellcoreVTable *vtable(void) {
    pthread_once(&g_vtable_once, load_vtable);
    return g_vtable;
}
#endif

#if defined(__ANDROID__)
/* Defined in jni.c. Nothing else refers to that object, so without this reference the linker
 * leaves the Java_* functions out of the shared library. */
extern void shellcore_jni_anchor(void);
#endif

/* Referenced by shellcore::bridge so the linker always retains this object. */
void shellcore_shim_anchor(void) {
#if defined(__ANDROID__)
    shellcore_jni_anchor();
#endif
}

SHELLCORE_API void shellcore_set_logger(ShellcoreLogFn log, void *log_ctx) {
    const ShellcoreVTable *vt = vtable();
    g_log_fn = log;
    g_log_ctx = log_ctx;
    if (vt != NULL && vt->set_log_cb != NULL) {
        vt->set_log_cb(shellcore_log_trampoline);
    }
}

SHELLCORE_API ShellcoreCore *shellcore_new(
    const uint8_t *config_ptr,
    size_t config_len,
    ShellcoreWakeFn wake,
    void *wake_ctx
) {
    const ShellcoreVTable *vt = vtable();
    if (vt == NULL) {
        return NULL;
    }
    if (vt->set_log_cb != NULL) {
        vt->set_log_cb(shellcore_log_trampoline);
    }
    if (g_init_err_ptr != NULL) {
        free(g_init_err_ptr);
        g_init_err_ptr = NULL;
        g_init_err_len = 0;
    }
    uint8_t *err_ptr = NULL;
    size_t err_len = 0;
    void *core = vt->core_new(config_ptr, config_len, wake, wake_ctx, &err_ptr, &err_len);
    if (core == NULL) {
        g_init_err_ptr = err_ptr;
        g_init_err_len = err_len;
    }
    return (ShellcoreCore *)core;
}

SHELLCORE_API int32_t shellcore_start(ShellcoreCore *core, ShellcoreBuffer *out_requests) {
    if (out_requests != NULL) {
        out_requests->ptr = NULL;
        out_requests->len = 0;
    }
    if (core == NULL) {
        return SHELLCORE_ERROR;
    }
    uint8_t *ptr = NULL;
    size_t len = 0;
    int32_t rc = vtable()->core_start(core, &ptr, &len);
    if (out_requests != NULL) {
        out_requests->ptr = ptr;
        out_requests->len = len;
    } else if (ptr != NULL) {
        free(ptr);
    }
    return rc;
}

SHELLCORE_API int32_t shellcore_update(
    ShellcoreCore *core,
    const uint8_t *event_ptr,
    size_t event_len,
    ShellcoreBuffer *out_requests
) {
    if (out_requests != NULL) {
        out_requests->ptr = NULL;
        out_requests->len = 0;
    }
    if (core == NULL) {
        return SHELLCORE_ERROR;
    }
    uint8_t *ptr = NULL;
    size_t len = 0;
    int32_t rc = vtable()->core_update(core, event_ptr, event_len, &ptr, &len);
    if (out_requests != NULL) {
        out_requests->ptr = ptr;
        out_requests->len = len;
    } else if (ptr != NULL) {
        free(ptr);
    }
    return rc;
}

SHELLCORE_API int32_t shellcore_resolve(
    ShellcoreCore *core,
    uint64_t request_id,
    const uint8_t *output_ptr,
    size_t output_len,
    ShellcoreBuffer *out_requests
) {
    if (out_requests != NULL) {
        out_requests->ptr = NULL;
        out_requests->len = 0;
    }
    if (core == NULL) {
        return SHELLCORE_ERROR;
    }
    uint8_t *ptr = NULL;
    size_t len = 0;
    int32_t rc = vtable()->core_resolve(core, request_id, output_ptr, output_len, &ptr, &len);
    if (out_requests != NULL) {
        out_requests->ptr = ptr;
        out_requests->len = len;
    } else if (ptr != NULL) {
        free(ptr);
    }
    return rc;
}

SHELLCORE_API int32_t shellcore_cancel(ShellcoreCore *core, uint64_t request_id) {
    if (core == NULL) {
        return SHELLCORE_ERROR;
    }
    return vtable()->core_cancel(core, request_id);
}

SHELLCORE_API int32_t shellcore_poll(ShellcoreCore *core, ShellcoreBuffer *out_requests) {
    if (out_requests != NULL) {
        out_requests->ptr = NULL;
        out_requests->len = 0;
    }
    if (core == NULL) {
        return SHELLCORE_ERROR;
    }
    uint8_t *ptr = NULL;
    size_t len = 0;
    int32_t rc = vtable()->core_poll(core, &ptr, &len);
    if (out_requests != NULL) {
        out_requests->ptr = ptr;
        out_requests->len = len;
    } else if (ptr != NULL) {
        free(ptr);
    }
    return rc;
}

SHELLCORE_API int32_t shellcore_view(ShellcoreCore *core, ShellcoreBuffer *out_view) {
    if (out_view != NULL) {
        out_view->ptr = NULL;
        out_view->len = 0;
    }
    if (core == NULL) {
        return SHELLCORE_ERROR;
    }
    uint8_t *ptr = NULL;
    size_t len = 0;
    int32_t rc = vtable()->core_view(core, &ptr, &len);
    if (out_view != NULL) {
        out_view->ptr = ptr;
        out_view->len = len;
    } else if (ptr != NULL) {
        free(ptr);
    }
    return rc;
}

SHELLCORE_API int32_t shellcore_view_delta(ShellcoreCore *core, ShellcoreBuffer *out_delta) {
    if (out_delta != NULL) {
        out_delta->ptr = NULL;
        out_delta->len = 0;
    }
    if (core == NULL) {
        return SHELLCORE_ERROR;
    }
    uint8_t *ptr = NULL;
    size_t len = 0;
    int32_t rc = vtable()->core_view_delta(core, &ptr, &len);
    if (out_delta != NULL) {
        out_delta->ptr = ptr;
        out_delta->len = len;
    } else if (ptr != NULL) {
        free(ptr);
    }
    return rc;
}

SHELLCORE_API int32_t shellcore_recording(ShellcoreCore *core, ShellcoreBuffer *out_recording) {
    if (out_recording != NULL) {
        out_recording->ptr = NULL;
        out_recording->len = 0;
    }
    if (core == NULL) {
        return SHELLCORE_ERROR;
    }
    uint8_t *ptr = NULL;
    size_t len = 0;
    int32_t rc = vtable()->core_recording(core, &ptr, &len);
    if (out_recording != NULL) {
        out_recording->ptr = ptr;
        out_recording->len = len;
    } else if (ptr != NULL) {
        free(ptr);
    }
    return rc;
}

SHELLCORE_API int32_t shellcore_crash_recording(ShellcoreCore *core, ShellcoreBuffer *out_recording) {
    if (out_recording != NULL) {
        out_recording->ptr = NULL;
        out_recording->len = 0;
    }
    if (core == NULL) {
        return SHELLCORE_ERROR;
    }
    uint8_t *ptr = NULL;
    size_t len = 0;
    int32_t rc = vtable()->core_crash_recording(core, &ptr, &len);
    if (out_recording != NULL) {
        out_recording->ptr = ptr;
        out_recording->len = len;
    } else if (ptr != NULL) {
        free(ptr);
    }
    return rc;
}

SHELLCORE_API uint64_t shellcore_schema(ShellcoreCore *core) {
    if (core == NULL) {
        return 0;
    }
    return vtable()->core_schema(core);
}

SHELLCORE_API ShellcoreBuffer shellcore_error(ShellcoreCore *core) {
    ShellcoreBuffer buf = {NULL, 0};
    if (core == NULL) {
        if (g_init_err_ptr != NULL && g_init_err_len > 0) {
            uint8_t *copy = (uint8_t *)malloc(g_init_err_len);
            if (copy != NULL) {
                memcpy(copy, g_init_err_ptr, g_init_err_len);
                buf.ptr = copy;
                buf.len = g_init_err_len;
            }
        }
        return buf;
    }
    uint8_t *ptr = NULL;
    size_t len = 0;
    vtable()->core_error(core, &ptr, &len);
    buf.ptr = ptr;
    buf.len = len;
    return buf;
}

SHELLCORE_API void shellcore_buffer_free(ShellcoreBuffer buf) {
    if (buf.ptr != NULL) {
        free((void *)buf.ptr);
    }
}

SHELLCORE_API void shellcore_free(ShellcoreCore *core) {
    if (core != NULL) {
        vtable()->core_free(core);
    }
}
