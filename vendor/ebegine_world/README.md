# ebegine_world

Official scene-graph, ECS component, and RON/MessagePack prefab bridge between
[`vendor/world`](../world) and [`vendor/ebegine`](../ebegine).

- **Standard `#[reflect]` components**: `Transform3d`, `GlobalTransform3d`, `Transform2d`,
  `GlobalTransform2d`, `Visible`, `Camera3d`, `Camera2dComp`, `MeshRef`, `SpriteComp`,
  `PointLightComp`, `DirectionalLightComp`, `PointLight2dComp`, `AudioListenerComp`.
- **Ready-to-run systems**: `propagate_transforms_3d`, `propagate_transforms_2d`,
  `active_camera_3d`, `active_view_2d`, `extract_3d`, `extract_2d`, `sync_audio_listener`.
- **Prefabs & human-readable scenes**: binary `Prefab::capture`/`instantiate` via
  `world::save`/`load` plus human-diffable RON (`SceneFile::to_ron`/`spawn_ron`) preserving
  parent-child hierarchies. Scene loads validate parent links before applying the hierarchy.
