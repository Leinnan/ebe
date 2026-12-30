#ifndef SHELLCORE_H
#define SHELLCORE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#ifdef _WIN32
#define SHELLCORE_API __declspec(dllexport)
#else
#define SHELLCORE_API
#endif

/* Owned byte slice returned by the core. Release with shellcore_buffer_free. */
typedef struct ShellcoreBuffer {
    const uint8_t *ptr;
    size_t len;
} ShellcoreBuffer;

/* Called from a background worker thread when core-side work finishes and the shell should call
 * shellcore_poll on its own thread. */
typedef void (*ShellcoreWakeFn)(void *ctx);

/* Called for stdout (level 0), stderr (level 1), and unrecovered panics (level 2). */
typedef void (*ShellcoreLogFn)(int32_t level, const uint8_t *ptr, size_t len, void *ctx);

typedef struct ShellcoreCore ShellcoreCore;

enum {
    SHELLCORE_OK = 0,
    SHELLCORE_ERROR = 1,
    /* The core panicked and started again: drop the view and the open requests, then run the
     * requests this call wrote. */
    SHELLCORE_RESET = 2,
};

/* Creates a core instance. config_ptr/config_len may be empty or a MessagePack CoreConfig. */
SHELLCORE_API ShellcoreCore *shellcore_new(
    const uint8_t *config_ptr,
    size_t config_len,
    ShellcoreWakeFn wake,
    void *wake_ctx
);

/* Installs a host logger callback (NULL restores the default platform logger). */
SHELLCORE_API void shellcore_set_logger(ShellcoreLogFn log, void *log_ctx);

/* Runs the app's start effects and writes them as outgoing requests. Call it once after
 * shellcore_new. */
SHELLCORE_API int32_t shellcore_start(
    ShellcoreCore *core,
    ShellcoreBuffer *out_requests
);

/* Feeds one MessagePack-encoded Event and writes a MessagePack array of outgoing requests, or
 * nothing when there are none. */
SHELLCORE_API int32_t shellcore_update(
    ShellcoreCore *core,
    const uint8_t *event_ptr,
    size_t event_len,
    ShellcoreBuffer *out_requests
);

/* Delivers a MessagePack-encoded response for request_id and writes any new outgoing Requests. */
SHELLCORE_API int32_t shellcore_resolve(
    ShellcoreCore *core,
    uint64_t request_id,
    const uint8_t *output_ptr,
    size_t output_len,
    ShellcoreBuffer *out_requests
);

/* Cancels a pending or streaming request. */
SHELLCORE_API int32_t shellcore_cancel(
    ShellcoreCore *core,
    uint64_t request_id
);

/* Drains completions from core-side effect handlers and writes any new outgoing Requests. */
SHELLCORE_API int32_t shellcore_poll(
    ShellcoreCore *core,
    ShellcoreBuffer *out_requests
);

/* Encodes the full current View as MessagePack. */
SHELLCORE_API int32_t shellcore_view(
    ShellcoreCore *core,
    ShellcoreBuffer *out_view
);

/* Encodes a MessagePack ViewDelta since the last shellcore_view_delta call. The first one, and
 * the first after a reset, holds the whole view. */
SHELLCORE_API int32_t shellcore_view_delta(
    ShellcoreCore *core,
    ShellcoreBuffer *out_delta
);

/* Encodes the recorded session bytes (when recording is enabled) as MessagePack. */
SHELLCORE_API int32_t shellcore_recording(
    ShellcoreCore *core,
    ShellcoreBuffer *out_recording
);

/* Writes the recorded session that ended in the last panic, or nothing. */
SHELLCORE_API int32_t shellcore_crash_recording(
    ShellcoreCore *core,
    ShellcoreBuffer *out_recording
);

/* Returns the 64-bit schema fingerprint of the core. */
SHELLCORE_API uint64_t shellcore_schema(ShellcoreCore *core);

/* Returns the last error or reset message (valid until the next call on core). Free with
 * shellcore_buffer_free. Passing NULL returns the last shellcore_new error. */
SHELLCORE_API ShellcoreBuffer shellcore_error(ShellcoreCore *core);

/* Frees a buffer returned by any shellcore_* call. */
SHELLCORE_API void shellcore_buffer_free(ShellcoreBuffer buf);

/* Frees a core instance created by shellcore_new. */
SHELLCORE_API void shellcore_free(ShellcoreCore *core);

#ifdef __cplusplus
}
#endif

#endif /* SHELLCORE_H */
