// The constructors and destructors of ImGui's helper structs, which the C API leaves out:
// a struct made in Ebe would miss the defaults its C++ constructor sets.

#include "imgui.h"

extern "C" {

ImFontConfig* ebe_imgui_font_config_new(void) { return IM_NEW(ImFontConfig)(); }
void ebe_imgui_font_config_free(ImFontConfig* config) { IM_DELETE(config); }

ImGuiListClipper* ebe_imgui_list_clipper_new(void) { return IM_NEW(ImGuiListClipper)(); }
void ebe_imgui_list_clipper_free(ImGuiListClipper* clipper) { IM_DELETE(clipper); }

ImGuiTextFilter* ebe_imgui_text_filter_new(void) { return IM_NEW(ImGuiTextFilter)(); }
void ebe_imgui_text_filter_free(ImGuiTextFilter* filter) { IM_DELETE(filter); }

}
