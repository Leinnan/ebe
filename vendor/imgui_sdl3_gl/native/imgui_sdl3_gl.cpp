// The C entry points of imgui_sdl3_gl: ImGui's context, its SDL3 platform backend and its
// OpenGL 3 renderer backend, set up and driven a frame at a time.

#include <SDL3/SDL.h>

#include "imgui.h"
#include "imgui_impl_opengl3.h"
#include "imgui_impl_sdl3.h"

// ImGui's default font at 13 px, as imgui_raylib loads it: the bitmap font unless the
// framebuffer has twice the window's pixels or so (ImGui's own rule,
// ImFontAtlasHeuristicShouldUseDefaultVectorFont).
static void LoadDefaultFont(SDL_Window *window)
{
    ImGuiIO &io = ImGui::GetIO();
    ImFontConfig config;
    config.SizePixels = 13;
    config.PixelSnapH = true;
    float framebuffer_scale = SDL_GetWindowPixelDensity(window);
    if (framebuffer_scale <= 0.0f)
        framebuffer_scale = 1.0f;
    if (13.0f * framebuffer_scale >= 15.0f)
        io.Fonts->AddFontDefaultVector(&config);
    else
        io.Fonts->AddFontDefaultBitmap(&config);
}

extern "C" bool ebe_imgui_sdl3_gl_setup(SDL_Window *window, void *gl_context, bool dark)
{
    IMGUI_CHECKVERSION();
    ImGui::CreateContext();
    if (dark)
        ImGui::StyleColorsDark();
    else
        ImGui::StyleColorsLight();
    LoadDefaultFont(window);
    if (!ImGui_ImplSDL3_InitForOpenGL(window, gl_context))
        return false;
    // the backend picks "#version 300 es" under Emscripten, "#version 150" otherwise
    return ImGui_ImplOpenGL3_Init(nullptr);
}

extern "C" bool ebe_imgui_sdl3_gl_process_event(const SDL_Event *event)
{
    return ImGui_ImplSDL3_ProcessEvent(event);
}

extern "C" void ebe_imgui_sdl3_gl_begin(void)
{
    ImGui_ImplOpenGL3_NewFrame();
    ImGui_ImplSDL3_NewFrame();
    ImGui::NewFrame();
}

extern "C" void ebe_imgui_sdl3_gl_end(void)
{
    ImGui::Render();
    ImGui_ImplOpenGL3_RenderDrawData(ImGui::GetDrawData());
}

extern "C" void ebe_imgui_sdl3_gl_shutdown(void)
{
    ImGui_ImplOpenGL3_Shutdown();
    ImGui_ImplSDL3_Shutdown();
    ImGui::DestroyContext();
}
