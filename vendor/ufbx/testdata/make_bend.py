# Makes bend.fbx: a tube of 8 sides and 4 rings (with UVs), 2 m tall, skinned to two bones ("Root" and
# "Tip", one above the other, in an armature "Rig"), with a red material "Paint" and one
# animation, "Bend", which turns "Tip" 60 degrees about X over frames 1 to 25 at 24 fps.
#
#     /Applications/Blender.app/Contents/MacOS/Blender --background --factory-startup \
#         --python make_bend.py -- bend.fbx
import math
import sys

import bpy

out = sys.argv[sys.argv.index("--") + 1]
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.fps = 24
scene.frame_start = 1
scene.frame_end = 25

# a tube without caps: rings of 8 at heights 0, 2/3, 4/3 and 2, quads between them
mesh = bpy.data.meshes.new("Tube")
rings = 4
verts = []
for r in range(rings):
    z = 2.0 * r / (rings - 1)
    for k in range(8):
        a = 2.0 * math.pi * k / 8
        verts.append((0.25 * math.cos(a), 0.25 * math.sin(a), z))
faces = []
for r in range(rings - 1):
    for k in range(8):
        a, b = r * 8 + k, r * 8 + (k + 1) % 8
        faces.append((a, b, b + 8, a + 8))
mesh.from_pydata(verts, [], faces)
# UVs round the tube and up it
uvs = mesh.uv_layers.new(name="UVMap")
for poly in mesh.polygons:
    for li in poly.loop_indices:
        v = mesh.loops[li].vertex_index
        k, r = v % 8, v // 8
        uvs.data[li].uv = (k / 8.0, r / (rings - 1))
mesh.update()
tube = bpy.data.objects.new("Tube", mesh)
scene.collection.objects.link(tube)
paint = bpy.data.materials.new("Paint")
paint.use_nodes = True
bsdf = next(n for n in paint.node_tree.nodes if n.type == "BSDF_PRINCIPLED")
bsdf.inputs["Base Color"].default_value = (0.8, 0.2, 0.1, 1.0)
bsdf.inputs["Roughness"].default_value = 0.6
tube.data.materials.append(paint)

bpy.ops.object.armature_add(location=(0, 0, 0))
rig = bpy.context.active_object
rig.name = "Rig"
bpy.ops.object.mode_set(mode="EDIT")
bones = rig.data.edit_bones
root = bones[0]
root.name = "Root"
root.head = (0, 0, 0)
root.tail = (0, 0, 1)
tip = bones.new("Tip")
tip.head = (0, 0, 1)
tip.tail = (0, 0, 2)
tip.parent = root
bpy.ops.object.mode_set(mode="OBJECT")

bpy.ops.object.select_all(action="DESELECT")
tube.select_set(True)
rig.select_set(True)
bpy.context.view_layer.objects.active = rig
bpy.ops.object.parent_set(type="ARMATURE_AUTO")

bpy.ops.object.mode_set(mode="POSE")
pose_tip = rig.pose.bones["Tip"]
pose_tip.rotation_mode = "XYZ"
pose_tip.rotation_euler = (0, 0, 0)
pose_tip.keyframe_insert("rotation_euler", frame=1)
pose_tip.rotation_euler = (math.radians(60), 0, 0)
pose_tip.keyframe_insert("rotation_euler", frame=25)
bpy.ops.object.mode_set(mode="OBJECT")
rig.animation_data.action.name = "Bend"

bpy.ops.export_scene.fbx(
    filepath=out,
    use_selection=False,
    object_types={"ARMATURE", "MESH"},
    add_leaf_bones=False,
    bake_anim=True,
    bake_anim_use_all_actions=False,
    bake_anim_use_nla_strips=False,
    bake_anim_force_startend_keying=True,
)
