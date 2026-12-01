// In the browser: wait for the page's next frame, so that a `while` loop draws once a
// frame, as with vsync on the desktop, instead of as often as `emscripten_sleep(0)` lets it.
// ASYNCIFY pauses the program for the promise.

#include <emscripten.h>

EM_ASYNC_JS(void, ebe_sdl3_wait_for_animation_frame, (void), {
    await new Promise(requestAnimationFrame);
});

// A C function for Ebe to call: it brings this file, and the JavaScript above, out of the
// package's archive into the program.
void ebe_sdl3_wait_for_frame(void) {
    ebe_sdl3_wait_for_animation_frame();
}
