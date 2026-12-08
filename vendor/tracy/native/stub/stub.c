/* Empty versions of the functions of Tracy's C API that `tracy::sys` declares, for the
 * browser, iOS and Android, where Tracy does not run. `tracy::ENABLED` is false there, so
 * the package calls none of them; they are here so that a program that uses the package
 * links. */

#include <stddef.h>
#include <stdint.h>

struct ___tracy_source_location_data;

typedef struct {
    uint32_t id;
    int32_t active;
} TracyCZoneCtx;

static TracyCZoneCtx inactive(void) {
    TracyCZoneCtx ctx = {0, 0};
    return ctx;
}

int32_t ___tracy_connected(void) { return 0; }
void ___tracy_set_thread_name(const char *name) { (void)name; }
void ___tracy_emit_message_appinfo(const char *text, size_t size) { (void)text; (void)size; }

uint64_t ___tracy_alloc_srcloc(uint32_t line, const char *source, size_t source_size, const char *function, size_t function_size, uint32_t color) {
    (void)line; (void)source; (void)source_size; (void)function; (void)function_size; (void)color;
    return 0;
}
uint64_t ___tracy_alloc_srcloc_name(uint32_t line, const char *source, size_t source_size, const char *function, size_t function_size, const char *name, size_t name_size, uint32_t color) {
    (void)line; (void)source; (void)source_size; (void)function; (void)function_size; (void)name; (void)name_size; (void)color;
    return 0;
}
TracyCZoneCtx ___tracy_emit_zone_begin(const struct ___tracy_source_location_data *srcloc, int32_t active) {
    (void)srcloc; (void)active;
    return inactive();
}
TracyCZoneCtx ___tracy_emit_zone_begin_callstack(const struct ___tracy_source_location_data *srcloc, int32_t depth, int32_t active) {
    (void)srcloc; (void)depth; (void)active;
    return inactive();
}
TracyCZoneCtx ___tracy_emit_zone_begin_alloc(uint64_t srcloc, int32_t active) {
    (void)srcloc; (void)active;
    return inactive();
}
TracyCZoneCtx ___tracy_emit_zone_begin_alloc_callstack(uint64_t srcloc, int32_t depth, int32_t active) {
    (void)srcloc; (void)depth; (void)active;
    return inactive();
}
void ___tracy_emit_zone_end(TracyCZoneCtx ctx) { (void)ctx; }
void ___tracy_emit_zone_text(TracyCZoneCtx ctx, const char *text, size_t size) { (void)ctx; (void)text; (void)size; }
void ___tracy_emit_zone_name(TracyCZoneCtx ctx, const char *text, size_t size) { (void)ctx; (void)text; (void)size; }
void ___tracy_emit_zone_color(TracyCZoneCtx ctx, uint32_t color) { (void)ctx; (void)color; }
void ___tracy_emit_zone_value(TracyCZoneCtx ctx, uint64_t value) { (void)ctx; (void)value; }

void ___tracy_emit_frame_mark(const char *name) { (void)name; }
void ___tracy_emit_frame_mark_start(const char *name) { (void)name; }
void ___tracy_emit_frame_mark_end(const char *name) { (void)name; }
void ___tracy_emit_frame_image(const void *image, uint16_t w, uint16_t h, uint8_t offset, int32_t flip) {
    (void)image; (void)w; (void)h; (void)offset; (void)flip;
}

void ___tracy_emit_plot(const char *name, double value) { (void)name; (void)value; }
void ___tracy_emit_plot_int(const char *name, int64_t value) { (void)name; (void)value; }
void ___tracy_emit_plot_config(const char *name, int32_t format, int32_t step, int32_t fill, uint32_t color) {
    (void)name; (void)format; (void)step; (void)fill; (void)color;
}

void ___tracy_emit_logString(int8_t severity, int32_t color, int32_t callstack_depth, size_t size, const char *text) {
    (void)severity; (void)color; (void)callstack_depth; (void)size; (void)text;
}

void ___tracy_emit_memory_alloc(const void *ptr, size_t size) { (void)ptr; (void)size; }
void ___tracy_emit_memory_free(const void *ptr) { (void)ptr; }
void ___tracy_emit_memory_alloc_named(const void *ptr, size_t size, const char *name) { (void)ptr; (void)size; (void)name; }
void ___tracy_emit_memory_free_named(const void *ptr, const char *name) { (void)ptr; (void)name; }
void ___tracy_emit_memory_discard(const char *name) { (void)name; }
