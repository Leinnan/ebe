// rlImGui's default font, loaded the way ImGui 1.93 asks for.
//
// rlImGui adds the default font with AddFontDefault(), which picks the bitmap or the vector
// font by the framebuffer scale. rlImGui only sets that scale when its first frame starts, so
// the pick is made on ImGui's guess, and ImGui 1.93 stops the program on its second frame when
// the guess was wrong (on macOS without a Retina window, say). This loads the same font at the
// same size, with the framebuffer scale rlImGui will set, and names the font explicitly.

#include <math.h>

#include "imgui.h"
#include "raylib.h"
#include "rlImGui.h"

static void LoadDefaultFont(void)
{
    ImGuiIO& io = ImGui::GetIO();
    Vector2 dpi = GetWindowScaleDPI();

    ImFontConfig config;
    config.SizePixels = 13;
    config.PixelSnapH = true;
    float framebuffer_scale = dpi.x;
#if !defined(__APPLE__)
    if (!IsWindowState(FLAG_WINDOW_HIGHDPI))
    {
        framebuffer_scale = 1.0f;
        config.SizePixels = ceilf(config.SizePixels * dpi.y);
        config.ExtraSizeScale = dpi.y;
    }
#endif
    // ImGui's own rule, ImFontAtlasHeuristicShouldUseDefaultVectorFont()
    if (13.0f * framebuffer_scale >= 15.0f)
        io.Fonts->AddFontDefaultVector(&config);
    else
        io.Fonts->AddFontDefaultBitmap(&config);
}

extern "C" void ebe_rlimgui_setup(bool dark)
{
    rlImGuiSetLoadFontsCallback(LoadDefaultFont);
    rlImGuiSetup(dark);
}
