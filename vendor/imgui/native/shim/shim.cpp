// The constructors and destructors of ImGui's helper structs, which the C API leaves out:
// a struct made in Ebe would miss the defaults its C++ constructor sets.

#include "imgui.h"
#include "imgui_internal.h"

extern "C" {

ImFontConfig* ebe_imgui_font_config_new(void) { return IM_NEW(ImFontConfig)(); }
void ebe_imgui_font_config_free(ImFontConfig* config) { IM_DELETE(config); }

ImGuiListClipper* ebe_imgui_list_clipper_new(void) { return IM_NEW(ImGuiListClipper)(); }
void ebe_imgui_list_clipper_free(ImGuiListClipper* clipper) { IM_DELETE(clipper); }

ImGuiTextFilter* ebe_imgui_text_filter_new(void) { return IM_NEW(ImGuiTextFilter)(); }
void ebe_imgui_text_filter_free(ImGuiTextFilter* filter) { IM_DELETE(filter); }

// The dock builder, from imgui_internal.h, which the C API leaves out: dock spaces laid out
// by the program, as their first arrangement or a reset.

// Empties dock space `id` and makes it one node of `width` by `height` at (`x`, `y`).
void ebe_imgui_dock_builder_reset(ImGuiID id, float x, float y, float width, float height, int flags) {
    ImGui::DockBuilderRemoveNode(id);
    ImGui::DockBuilderAddNode(id, flags | ImGuiDockNodeFlags_DockSpace);
    ImGui::DockBuilderSetNodePos(id, ImVec2(x, y));
    ImGui::DockBuilderSetNodeSize(id, ImVec2(width, height));
}

// Splits `node` in two: the part towards `dir` takes `ratio` of it. Returns that part's id,
// the other's in `*rest`, which keeps the dock space's central node.
ImGuiID ebe_imgui_dock_builder_split(ImGuiID node, int dir, float ratio, ImGuiID* rest) {
    ImGuiID at = 0;
    ImGui::DockBuilderSplitNode(node, (ImGuiDir)dir, ratio, &at, rest);
    return at;
}

void ebe_imgui_dock_builder_dock_window(const char* name, ImGuiID node) { ImGui::DockBuilderDockWindow(name, node); }
void ebe_imgui_dock_builder_finish(ImGuiID id) { ImGui::DockBuilderFinish(id); }

bool ebe_imgui_dock_node_exists(ImGuiID id) { return ImGui::DockBuilderGetNode(id) != NULL; }

// Where the central node of dock space `id` is: x, y, width, height in `out`.
bool ebe_imgui_dock_central_rect(ImGuiID id, float* out) {
    ImGuiDockNode* node = ImGui::DockBuilderGetCentralNode(id);
    if (node == NULL)
        return false;
    out[0] = node->Pos.x;
    out[1] = node->Pos.y;
    out[2] = node->Size.x;
    out[3] = node->Size.y;
    return true;
}

}
