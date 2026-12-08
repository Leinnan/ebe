# ebegine_dev

Turnkey runtime developer overlay, profiler HUD, live environment/post/audio tweaker, and
interactive 3D `TransformGizmo` for [ebegine](../ebegine) and
[ebegine_world](../ebegine_world) — built on [ebegine_imgui](../ebegine_imgui) and
[world_imgui](../world_imgui).

## Features

- **`DevOverlay`**: toggleable (`F1`) ImGui panels:
  - **Profiler HUD**: FPS, frame-time sparkline, `FrameGraph` GPU pass timings, `Renderer::Stats` & `LampStats`, `Scene2d` batch counters.
  - **Live Scene Editor**: `world_imgui::Inspector`, `TransformGizmo` mode toolbar, RON scene export (`SceneFile::to_ron`), and snapshot undo/redo (`ebegine::kit::History`).
  - **Environment & Post Tweaker**: live sliders for `Lighting`, `PostSettings`, and `SceneSettings`.
  - **Audio Mixer Panel**: live bus gain sliders and peak level meters for `ebegine::audio::Mixer`.
  - **Toast Notifications**: auto-fading messages for asset hot-reloads and save confirmations.
- **`TransformGizmo`**: interactive 3D Translate / Rotate / Scale manipulator drawn onto
  `ebegine::gizmos::Gizmos` with 3D ray picking, axis dragging, and optional grid snapping.
