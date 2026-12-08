// Keep Flecs descriptors, iterators and callbacks on the C side of the ABI.
#include "flecs.h"
#include <stddef.h>

#if defined(_WIN32)
#include <windows.h>
static SRWLOCK lifecycle = SRWLOCK_INIT;
static void lock_lifecycle(void) { AcquireSRWLockExclusive(&lifecycle); }
static void unlock_lifecycle(void) { ReleaseSRWLockExclusive(&lifecycle); }
#elif defined(__EMSCRIPTEN__)
static void lock_lifecycle(void) {}
static void unlock_lifecycle(void) {}
#else
#include <pthread.h>
static pthread_mutex_t lifecycle = PTHREAD_MUTEX_INITIALIZER;
static void lock_lifecycle(void) { pthread_mutex_lock(&lifecycle); }
static void unlock_lifecycle(void) { pthread_mutex_unlock(&lifecycle); }
#endif

// Flecs updates its process-wide OS API and initialization count here.
ecs_world_t *ebe_flecs_open(void) {
    lock_lifecycle();
    ecs_world_t *world = ecs_init();
    unlock_lifecycle();
    return world;
}

void ebe_flecs_close(ecs_world_t *world) {
    lock_lifecycle();
    ecs_fini(world);
    unlock_lifecycle();
}

int32_t ebe_flecs_max_alignment(void) {
    return _Alignof(max_align_t);
}

ecs_entity_t ebe_flecs_component(ecs_world_t *world, int32_t size, int32_t align) {
    return ecs_component_init(world, &(ecs_component_desc_t){
        .type = { .size = size, .alignment = align }
    });
}

void ebe_flecs_parent(ecs_world_t *world, ecs_entity_t child, ecs_entity_t parent) {
    if (parent) {
        ecs_add_pair(world, child, EcsChildOf, parent);
    } else {
        ecs_remove_pair(world, child, EcsChildOf, EcsWildcard);
    }
}

void ebe_flecs_pair(
    ecs_world_t *world, ecs_entity_t source, ecs_entity_t relation,
    ecs_entity_t target, bool add)
{
    if (add) {
        ecs_add_pair(world, source, relation, target);
    } else {
        ecs_remove_pair(world, source, relation, target);
    }
}

typedef void (*batch_fn)(const ecs_iter_t *, void *);
typedef void (*entity_fn)(ecs_entity_t, void *);

void ebe_flecs_children(
    const ecs_world_t *world, ecs_entity_t parent, entity_fn visit, void *ctx)
{
    ecs_iter_t it = ecs_children(world, parent);
    while (ecs_children_next(&it)) {
        for (int32_t i = 0; i < it.count; i++) {
            visit(it.entities[i], ctx);
        }
    }
}

enum term_mode { READ, WRITE, WITH, WITHOUT };

static void query_terms(
    ecs_query_desc_t *desc, const ecs_id_t *ids, const int32_t *modes, int32_t count)
{
    for (int32_t i = 0; i < count; i++) {
        ecs_term_t *term = &desc->terms[i];
        term->id = ids[i];
        term->src.id = EcsSelf;
        switch (modes[i]) {
        case READ: term->inout = EcsIn; break;
        case WRITE: term->inout = EcsInOut; break;
        case WITH: term->inout = EcsInOutNone; break;
        case WITHOUT:
            term->inout = EcsInOutNone;
            term->oper = EcsNot;
            break;
        }
    }
}

ecs_query_t *ebe_flecs_query(
    ecs_world_t *world, const ecs_id_t *ids, const int32_t *modes, int32_t count,
    bool cached)
{
    ecs_query_desc_t desc = { .cache_kind = cached ? EcsQueryCacheAll : EcsQueryCacheNone };
    query_terms(&desc, ids, modes, count);
    return ecs_query_init(world, &desc);
}

void ebe_flecs_each(
    ecs_world_t *world, ecs_query_t *query, batch_fn visit, void *ctx)
{
    ecs_iter_t it = ecs_query_iter(world, query);
    while (ecs_query_next(&it)) {
        visit(&it, ctx);
    }
}

int32_t ebe_flecs_batch_len(const ecs_iter_t *it) {
    return it->count;
}

const ecs_entity_t *ebe_flecs_batch_entities(const ecs_iter_t *it) {
    return it->entities;
}

int32_t ebe_flecs_batch(const ecs_iter_t *it, const ecs_entity_t **entities, void **columns) {
    *entities = it->entities;
    for (int8_t i = 0; i < it->field_count; i++) {
        // The binding creates one field per term, in descriptor order.
        ecs_inout_kind_t access = it->query->terms[i].inout;
        if (access == EcsIn || access == EcsInOut) {
            columns[i] = ecs_field_w_size(it, ecs_field_size(it, i), i);
        }
    }
    return it->count;
}

// The owner releases the contexts after Flecs has removed the callbacks.
void *ebe_flecs_context(const ecs_iter_t *it) {
    return it->callback_ctx;
}

ecs_entity_t ebe_flecs_system(
    ecs_world_t *world, const ecs_id_t *ids, const int32_t *modes, int32_t count,
    bool parallel, ecs_iter_action_t visit, void *ctx)
{
    ecs_system_desc_t desc = {
        .phase = EcsOnUpdate,
        .callback = visit,
        .callback_ctx = ctx,
        .multi_threaded = parallel
    };
    query_terms(&desc.query, ids, modes, count);
    return ecs_system_init(world, &desc);
}

ecs_entity_t ebe_flecs_observer(
    ecs_world_t *world, ecs_id_t id, int32_t event, ecs_iter_action_t visit, void *ctx)
{
    ecs_observer_desc_t desc = {
        .query.terms = {{ .id = id, .src.id = EcsSelf, .inout = EcsInOutNone }},
        .events = { event == 0 ? EcsOnAdd : event == 1 ? EcsOnSet : EcsOnRemove },
        .callback = visit,
        .callback_ctx = ctx
    };
    return ecs_observer_init(world, &desc);
}
