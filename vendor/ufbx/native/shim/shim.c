// A small C API over ufbx for Ebe: plain numbers, strings as pointer and length, and
// meshes built into triangle lists in C, so Ebe never lays out ufbx's structs.
//
// Transforms come out as 10 doubles: translation xyz, rotation quaternion xyzw, scale xyz.
// Matrices as 16 doubles, column by column.

#include "ufbx.h"

#include <stdlib.h>
#include <string.h>

enum {
    EBE_UFBX_IGNORE_GEOMETRY = 1,
    EBE_UFBX_IGNORE_ANIMATION = 2,
    EBE_UFBX_IGNORE_EMBEDDED = 4,
    // Y up, right-handed, metres, put into the geometry and animation (not a root node)
    EBE_UFBX_CONVERT = 8,
};

static void error_text(const ufbx_error *error, char *out, size_t size) {
    if (size == 0) {
        return;
    }
    ufbx_format_error(out, size, error);
}

ufbx_scene *ebe_ufbx_load(const void *data, size_t size, uint32_t flags, char *error, size_t error_size) {
    ufbx_load_opts opts;
    memset(&opts, 0, sizeof(opts));
    opts.ignore_geometry = (flags & EBE_UFBX_IGNORE_GEOMETRY) != 0;
    opts.ignore_animation = (flags & EBE_UFBX_IGNORE_ANIMATION) != 0;
    opts.ignore_embedded = (flags & EBE_UFBX_IGNORE_EMBEDDED) != 0;
    opts.generate_missing_normals = true;
    opts.clean_skin_weights = true;
    opts.geometry_transform_handling = UFBX_GEOMETRY_TRANSFORM_HANDLING_MODIFY_GEOMETRY;
    if (flags & EBE_UFBX_CONVERT) {
        opts.target_axes = ufbx_axes_right_handed_y_up;
        opts.target_unit_meters = 1.0;
        opts.space_conversion = UFBX_SPACE_CONVERSION_MODIFY_GEOMETRY;
    }
    ufbx_error err;
    ufbx_scene *scene = ufbx_load_memory(data, size, &opts, &err);
    if (!scene) {
        error_text(&err, error, error_size);
    }
    return scene;
}

void ebe_ufbx_free(ufbx_scene *scene) {
    ufbx_free_scene(scene);
}

// up, front and right axes (ufbx_coordinate_axis), metres per unit, frames per second
void ebe_ufbx_settings(const ufbx_scene *scene, double *out) {
    out[0] = (double)scene->settings.axes.up;
    out[1] = (double)scene->settings.axes.front;
    out[2] = (double)scene->settings.axes.right;
    out[3] = scene->settings.unit_meters;
    out[4] = scene->settings.frames_per_second;
}

enum { WHAT_NODES, WHAT_MESHES, WHAT_MATERIALS, WHAT_STACKS, WHAT_TEXTURES };

size_t ebe_ufbx_count(const ufbx_scene *scene, uint32_t what) {
    switch (what) {
    case WHAT_NODES: return scene->nodes.count;
    case WHAT_MESHES: return scene->meshes.count;
    case WHAT_MATERIALS: return scene->materials.count;
    case WHAT_STACKS: return scene->anim_stacks.count;
    case WHAT_TEXTURES: return scene->textures.count;
    }
    return 0;
}

static const ufbx_element *element_of(const ufbx_scene *scene, uint32_t what, size_t index) {
    switch (what) {
    case WHAT_NODES: return index < scene->nodes.count ? &scene->nodes.data[index]->element : NULL;
    case WHAT_MESHES: return index < scene->meshes.count ? &scene->meshes.data[index]->element : NULL;
    case WHAT_MATERIALS: return index < scene->materials.count ? &scene->materials.data[index]->element : NULL;
    case WHAT_STACKS: return index < scene->anim_stacks.count ? &scene->anim_stacks.data[index]->element : NULL;
    case WHAT_TEXTURES: return index < scene->textures.count ? &scene->textures.data[index]->element : NULL;
    }
    return NULL;
}

const char *ebe_ufbx_name(const ufbx_scene *scene, uint32_t what, size_t index, size_t *length) {
    const ufbx_element *element = element_of(scene, what, index);
    if (!element) {
        *length = 0;
        return "";
    }
    *length = element->name.length;
    return element->name.data;
}

static void put_transform(const ufbx_transform *t, double *out) {
    out[0] = t->translation.x;
    out[1] = t->translation.y;
    out[2] = t->translation.z;
    out[3] = t->rotation.x;
    out[4] = t->rotation.y;
    out[5] = t->rotation.z;
    out[6] = t->rotation.w;
    out[7] = t->scale.x;
    out[8] = t->scale.y;
    out[9] = t->scale.z;
}

static void put_matrix(const ufbx_matrix *m, double *out) {
    for (int c = 0; c < 4; c++) {
        out[c * 4 + 0] = m->cols[c].x;
        out[c * 4 + 1] = m->cols[c].y;
        out[c * 4 + 2] = m->cols[c].z;
        out[c * 4 + 3] = c == 3 ? 1.0 : 0.0;
    }
}

// the node's parent, mesh (typed ids, -1 for none) and whether it is a bone
void ebe_ufbx_node(const ufbx_scene *scene, size_t index, int64_t *out) {
    const ufbx_node *node = scene->nodes.data[index];
    out[0] = node->parent ? (int64_t)node->parent->typed_id : -1;
    out[1] = node->mesh ? (int64_t)node->mesh->typed_id : -1;
    out[2] = node->bone ? 1 : 0;
}

void ebe_ufbx_node_local(const ufbx_scene *scene, size_t index, double *out) {
    put_transform(&scene->nodes.data[index]->local_transform, out);
}

void ebe_ufbx_node_world(const ufbx_scene *scene, size_t index, double *out) {
    put_matrix(&scene->nodes.data[index]->node_to_world, out);
}

// the stack's start and end in seconds
void ebe_ufbx_stack_times(const ufbx_scene *scene, size_t stack, double *out) {
    const ufbx_anim_stack *s = scene->anim_stacks.data[stack];
    out[0] = s->time_begin;
    out[1] = s->time_end;
}

void ebe_ufbx_evaluate(const ufbx_scene *scene, size_t stack, size_t node, double time, double *out) {
    ufbx_transform t = ufbx_evaluate_transform(scene->anim_stacks.data[stack]->anim, scene->nodes.data[node], time);
    put_transform(&t, out);
}

// the texture's file (relative to the FBX file when it says, else as written) and its
// embedded bytes (none when the file is beside it)
const char *ebe_ufbx_texture_file(const ufbx_scene *scene, size_t index, size_t *length) {
    const ufbx_texture *t = scene->textures.data[index];
    const ufbx_string *s = t->relative_filename.length > 0 ? &t->relative_filename : &t->filename;
    *length = s->length;
    return s->data;
}

const void *ebe_ufbx_texture_content(const ufbx_scene *scene, size_t index, size_t *size) {
    const ufbx_texture *t = scene->textures.data[index];
    *size = t->content.size;
    return t->content.data;
}

// the map's texture whether or not the file marks it enabled: exporters leave the flag unset
static int64_t texture_of(const ufbx_material_map *map) {
    return map->texture ? (int64_t)map->texture->typed_id : -1;
}

// a material's PBR values: base colour rgba, base factor, roughness, metalness, emission
// rgb, emission factor, opacity; and its textures (typed ids, -1 for none): base colour,
// normal map, emission, opacity, roughness, metalness
void ebe_ufbx_material(const ufbx_scene *scene, size_t index, double *values, int64_t *textures) {
    const ufbx_material *m = scene->materials.data[index];
    const ufbx_material_pbr_maps *p = &m->pbr;
    values[0] = p->base_color.has_value ? p->base_color.value_vec4.x : 1.0;
    values[1] = p->base_color.has_value ? p->base_color.value_vec4.y : 1.0;
    values[2] = p->base_color.has_value ? p->base_color.value_vec4.z : 1.0;
    values[3] = p->base_color.has_value ? p->base_color.value_vec4.w : 1.0;
    values[4] = p->base_factor.has_value ? p->base_factor.value_real : 1.0;
    values[5] = p->roughness.has_value ? p->roughness.value_real : 0.5;
    values[6] = p->metalness.has_value ? p->metalness.value_real : 0.0;
    values[7] = p->emission_color.has_value ? p->emission_color.value_vec3.x : 0.0;
    values[8] = p->emission_color.has_value ? p->emission_color.value_vec3.y : 0.0;
    values[9] = p->emission_color.has_value ? p->emission_color.value_vec3.z : 0.0;
    values[10] = p->emission_factor.has_value ? p->emission_factor.value_real : 1.0;
    values[11] = p->opacity.has_value ? p->opacity.value_real : 1.0;
    textures[0] = texture_of(&p->base_color);
    textures[1] = texture_of(&p->normal_map);
    textures[2] = texture_of(&p->emission_color);
    textures[3] = texture_of(&p->opacity);
    textures[4] = texture_of(&p->roughness);
    textures[5] = texture_of(&p->metalness);
}

// -- meshes built into triangle lists, one part per material

typedef struct ebe_ufbx_part {
    size_t vertices;
    size_t indices;
    int64_t material;
    uint32_t has; // 1 normals, 2 uvs, 4 second uvs, 8 colours, 16 joints and weights
    float *positions, *normals, *uvs, *uvs1, *colors, *weights;
    uint16_t *joints;
    uint32_t *index;
} ebe_ufbx_part;

typedef struct ebe_ufbx_built {
    size_t count;
    ebe_ufbx_part *parts;
} ebe_ufbx_built;

void ebe_ufbx_built_free(ebe_ufbx_built *built) {
    if (!built) {
        return;
    }
    for (size_t i = 0; i < built->count; i++) {
        ebe_ufbx_part *p = &built->parts[i];
        free(p->positions);
        free(p->normals);
        free(p->uvs);
        free(p->uvs1);
        free(p->colors);
        free(p->weights);
        free(p->joints);
        free(p->index);
    }
    free(built->parts);
    free(built);
}

// The triangles of mesh `mesh`, one part for each of its materials that has any: each
// corner's attributes gathered, then the same corners merged (ufbx_generate_indices). UVs
// are flipped to glTF's (v down); a skinned mesh's corners keep their four strongest joints
// (numbered as the skin's clusters) with the weights made to sum to 1.
ebe_ufbx_built *ebe_ufbx_build_mesh(const ufbx_scene *scene, size_t mesh_index, char *error, size_t error_size) {
    const ufbx_mesh *mesh = scene->meshes.data[mesh_index];
    const ufbx_skin_deformer *skin = mesh->skin_deformers.count > 0 ? mesh->skin_deformers.data[0] : NULL;
    const ufbx_vertex_vec2 *uv1 = mesh->uv_sets.count > 1 ? &mesh->uv_sets.data[1].vertex_uv : NULL;
    ebe_ufbx_built *built = (ebe_ufbx_built *)calloc(1, sizeof(ebe_ufbx_built));
    built->parts = (ebe_ufbx_part *)calloc(mesh->material_parts.count + 1, sizeof(ebe_ufbx_part));
    size_t tri_cap = mesh->max_face_triangles * 3;
    uint32_t *tri = (uint32_t *)malloc((tri_cap > 0 ? tri_cap : 3) * sizeof(uint32_t));
    for (size_t pi = 0; pi < mesh->material_parts.count; pi++) {
        const ufbx_mesh_part *part = &mesh->material_parts.data[pi];
        if (part->num_triangles == 0) {
            continue;
        }
        ebe_ufbx_part *out = &built->parts[built->count];
        size_t n = part->num_triangles * 3;
        out->material = part->index < mesh->materials.count ? (int64_t)mesh->materials.data[part->index]->typed_id : -1;
        out->has = (mesh->vertex_normal.exists ? 1 : 0) | (mesh->vertex_uv.exists ? 2 : 0) | (uv1 && uv1->exists ? 4 : 0) | (mesh->vertex_color.exists ? 8 : 0) | (skin ? 16 : 0);
        out->positions = (float *)malloc(n * 3 * sizeof(float));
        out->normals = (float *)malloc(n * 3 * sizeof(float));
        out->uvs = (float *)malloc(n * 2 * sizeof(float));
        out->uvs1 = (float *)malloc(n * 2 * sizeof(float));
        out->colors = (float *)malloc(n * 4 * sizeof(float));
        out->weights = (float *)malloc(n * 4 * sizeof(float));
        out->joints = (uint16_t *)malloc(n * 4 * sizeof(uint16_t));
        out->index = (uint32_t *)malloc(n * sizeof(uint32_t));
        size_t at = 0;
        for (size_t fi = 0; fi < part->face_indices.count; fi++) {
            ufbx_face face = mesh->faces.data[part->face_indices.data[fi]];
            uint32_t count = ufbx_triangulate_face(tri, tri_cap, mesh, face);
            for (uint32_t k = 0; k < count * 3 && at < n; k++, at++) {
                uint32_t ix = tri[k];
                ufbx_vec3 p = ufbx_get_vertex_vec3(&mesh->vertex_position, ix);
                out->positions[at * 3 + 0] = (float)p.x;
                out->positions[at * 3 + 1] = (float)p.y;
                out->positions[at * 3 + 2] = (float)p.z;
                ufbx_vec3 nrm = mesh->vertex_normal.exists ? ufbx_get_vertex_vec3(&mesh->vertex_normal, ix) : (ufbx_vec3){0, 1, 0};
                out->normals[at * 3 + 0] = (float)nrm.x;
                out->normals[at * 3 + 1] = (float)nrm.y;
                out->normals[at * 3 + 2] = (float)nrm.z;
                ufbx_vec2 uv = mesh->vertex_uv.exists ? ufbx_get_vertex_vec2(&mesh->vertex_uv, ix) : (ufbx_vec2){0, 0};
                out->uvs[at * 2 + 0] = (float)uv.x;
                out->uvs[at * 2 + 1] = (float)(1.0 - uv.y);
                ufbx_vec2 uv2 = (uv1 && uv1->exists) ? ufbx_get_vertex_vec2(uv1, ix) : (ufbx_vec2){0, 0};
                out->uvs1[at * 2 + 0] = (float)uv2.x;
                out->uvs1[at * 2 + 1] = (float)(1.0 - uv2.y);
                ufbx_vec4 c = mesh->vertex_color.exists ? ufbx_get_vertex_vec4(&mesh->vertex_color, ix) : (ufbx_vec4){1, 1, 1, 1};
                out->colors[at * 4 + 0] = (float)c.x;
                out->colors[at * 4 + 1] = (float)c.y;
                out->colors[at * 4 + 2] = (float)c.z;
                out->colors[at * 4 + 3] = (float)c.w;
                // a vertex the skin leaves out follows the first joint: glTF wants weights
                // that sum to 1
                float w[4] = {0, 0, 0, 0};
                uint16_t j[4] = {0, 0, 0, 0};
                if (skin) {
                    uint32_t v = mesh->vertex_indices.data[ix];
                    float total = 0;
                    if (v < skin->vertices.count) {
                        ufbx_skin_vertex sv = skin->vertices.data[v];
                        for (uint32_t q = 0; q < sv.num_weights && q < 4; q++) {
                            ufbx_skin_weight sw = skin->weights.data[sv.weight_begin + q];
                            j[q] = (uint16_t)sw.cluster_index;
                            w[q] = (float)sw.weight;
                            total += w[q];
                        }
                    }
                    if (total > 0) {
                        for (int q = 0; q < 4; q++) {
                            w[q] /= total;
                        }
                    } else {
                        w[0] = 1;
                    }
                }
                for (int q = 0; q < 4; q++) {
                    out->weights[at * 4 + q] = w[q];
                    out->joints[at * 4 + q] = j[q];
                }
            }
        }
        ufbx_vertex_stream streams[7] = {
            {out->positions, at, 3 * sizeof(float)},
            {out->normals, at, 3 * sizeof(float)},
            {out->uvs, at, 2 * sizeof(float)},
            {out->uvs1, at, 2 * sizeof(float)},
            {out->colors, at, 4 * sizeof(float)},
            {out->weights, at, 4 * sizeof(float)},
            {out->joints, at, 4 * sizeof(uint16_t)},
        };
        ufbx_error err;
        size_t vertices = ufbx_generate_indices(streams, 7, out->index, at, NULL, &err);
        if (err.type != UFBX_ERROR_NONE) {
            error_text(&err, error, error_size);
            free(tri);
            built->count++;
            ebe_ufbx_built_free(built);
            return NULL;
        }
        out->vertices = vertices;
        out->indices = at;
        built->count++;
    }
    free(tri);
    return built;
}

size_t ebe_ufbx_built_parts(const ebe_ufbx_built *built) {
    return built->count;
}

// a part's vertices, indices, material (typed id, -1 for none) and what it has
void ebe_ufbx_built_part(const ebe_ufbx_built *built, size_t part, int64_t *out) {
    const ebe_ufbx_part *p = &built->parts[part];
    out[0] = (int64_t)p->vertices;
    out[1] = (int64_t)p->indices;
    out[2] = p->material;
    out[3] = (int64_t)p->has;
}

// copies one of a part's streams: 0 positions, 1 normals (3 floats a vertex), 2 uvs, 3
// second uvs (2), 4 colours, 5 weights (4)
void ebe_ufbx_built_floats(const ebe_ufbx_built *built, size_t part, uint32_t which, float *out) {
    const ebe_ufbx_part *p = &built->parts[part];
    const float *from = NULL;
    size_t width = 0;
    switch (which) {
    case 0: from = p->positions; width = 3; break;
    case 1: from = p->normals; width = 3; break;
    case 2: from = p->uvs; width = 2; break;
    case 3: from = p->uvs1; width = 2; break;
    case 4: from = p->colors; width = 4; break;
    case 5: from = p->weights; width = 4; break;
    default: return;
    }
    memcpy(out, from, p->vertices * width * sizeof(float));
}

void ebe_ufbx_built_joints(const ebe_ufbx_built *built, size_t part, uint16_t *out) {
    const ebe_ufbx_part *p = &built->parts[part];
    memcpy(out, p->joints, p->vertices * 4 * sizeof(uint16_t));
}

void ebe_ufbx_built_indices(const ebe_ufbx_built *built, size_t part, uint32_t *out) {
    const ebe_ufbx_part *p = &built->parts[part];
    memcpy(out, p->index, p->indices * sizeof(uint32_t));
}

// -- skins: a mesh's first skin deformer, its clusters the joints

size_t ebe_ufbx_skin_joints(const ufbx_scene *scene, size_t mesh) {
    const ufbx_mesh *m = scene->meshes.data[mesh];
    return m->skin_deformers.count > 0 ? m->skin_deformers.data[0]->clusters.count : 0;
}

// joint `joint`'s node (typed id, -1 for none) and its inverse bind matrix (geometry to bone)
int64_t ebe_ufbx_skin_joint(const ufbx_scene *scene, size_t mesh, size_t joint, double *inverse_bind) {
    const ufbx_skin_cluster *c = scene->meshes.data[mesh]->skin_deformers.data[0]->clusters.data[joint];
    put_matrix(&c->geometry_to_bone, inverse_bind);
    return c->bone_node ? (int64_t)c->bone_node->typed_id : -1;
}

// -- animation baked into keys

ufbx_baked_anim *ebe_ufbx_bake(const ufbx_scene *scene, size_t stack, double rate, char *error, size_t error_size) {
    ufbx_bake_opts opts;
    memset(&opts, 0, sizeof(opts));
    opts.trim_start_time = true;
    opts.resample_rate = rate > 0 ? rate : 30.0;
    opts.key_reduction_enabled = true;
    opts.key_reduction_rotation = true;
    ufbx_error err;
    ufbx_baked_anim *baked = ufbx_bake_anim(scene, scene->anim_stacks.data[stack]->anim, &opts, &err);
    if (!baked) {
        error_text(&err, error, error_size);
    }
    return baked;
}

void ebe_ufbx_baked_free(ufbx_baked_anim *baked) {
    ufbx_free_baked_anim(baked);
}

// the baked animation's length in seconds and how many nodes it moves
void ebe_ufbx_baked_info(const ufbx_baked_anim *baked, double *out) {
    out[0] = baked->playback_duration;
    out[1] = (double)baked->nodes.count;
}

// baked node `index`'s node (typed id) and its translation, rotation and scale key counts
void ebe_ufbx_baked_node(const ufbx_baked_anim *baked, size_t index, int64_t *out) {
    const ufbx_baked_node *n = &baked->nodes.data[index];
    out[0] = n->typed_id;
    out[1] = (int64_t)n->translation_keys.count;
    out[2] = (int64_t)n->rotation_keys.count;
    out[3] = (int64_t)n->scale_keys.count;
}

// the keys of one channel (0 translation, 1 rotation, 2 scale): times, and values of 4
// doubles each (xyz and w, which is 0 for translation and scale)
void ebe_ufbx_baked_keys(const ufbx_baked_anim *baked, size_t index, uint32_t which, double *times, double *values) {
    const ufbx_baked_node *n = &baked->nodes.data[index];
    if (which == 1) {
        for (size_t k = 0; k < n->rotation_keys.count; k++) {
            const ufbx_baked_quat *q = &n->rotation_keys.data[k];
            times[k] = q->time;
            values[k * 4 + 0] = q->value.x;
            values[k * 4 + 1] = q->value.y;
            values[k * 4 + 2] = q->value.z;
            values[k * 4 + 3] = q->value.w;
        }
        return;
    }
    const ufbx_baked_vec3_list *list = which == 0 ? &n->translation_keys : &n->scale_keys;
    for (size_t k = 0; k < list->count; k++) {
        times[k] = list->data[k].time;
        values[k * 4 + 0] = list->data[k].value.x;
        values[k * 4 + 1] = list->data[k].value.y;
        values[k * 4 + 2] = list->data[k].value.z;
        values[k * 4 + 3] = 0.0;
    }
}
