#include <metal_stdlib>
using namespace metal;

struct Entry { uint row; float score; };
struct Params {
    uint rows, width, query, slots, tile_rows, first_tile, tiles, masked;
};
constant uint missing = 0xffffffffu;

inline bool better(Entry a, Entry b) {
    return a.row != missing &&
        (b.row == missing || a.score > b.score ||
         (a.score == b.score && a.row < b.row));
}

inline void insert(device Entry *list, uint slots, Entry entry) {
    if (!better(entry, list[slots - 1])) return;
    uint pos = slots - 1;
    while (pos > 0 && better(entry, list[pos - 1])) {
        list[pos] = list[pos - 1];
        --pos;
    }
    list[pos] = entry;
}

kernel void ebo_vector_tiles(
    device const float *unit [[buffer(0)]],
    device const uint *valid [[buffer(1)]],
    device const uint *eligible [[buffer(2)]],
    device Entry *partial [[buffer(3)]],
    constant Params &p [[buffer(4)]],
    uint3 group_position [[threadgroup_position_in_grid]],
    uint3 thread_position [[thread_position_in_threadgroup]],
    uint3 group_size [[threads_per_threadgroup]]
) {
    uint group = group_position.x;
    uint lane = thread_position.x;
    threadgroup Entry scores[128];
    uint first = (p.first_tile + group) * p.tile_rows;
    for (uint i = lane; i < p.tile_rows; i += group_size.x) {
        uint row = first + i;
        Entry entry = {missing, 0.0f};
        if (row < p.rows && row != p.query && valid[row] && (!p.masked || eligible[row])) {
            float dot = 0.0f;
            for (uint j = 0; j < p.width; ++j) {
                dot = fma(unit[p.query * p.width + j], unit[row * p.width + j], dot);
            }
            entry = {row, clamp(dot, -1.0f, 1.0f)};
        }
        scores[i] = entry;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    if (lane == 0) {
        device Entry *list = partial + group * p.slots;
        for (uint i = 0; i < p.slots; ++i) list[i] = {missing, 0.0f};
        for (uint i = 0; i < p.tile_rows; ++i) insert(list, p.slots, scores[i]);
    }
}

kernel void ebo_vector_merge(
    device const Entry *partial [[buffer(0)]],
    device Entry *best [[buffer(1)]],
    constant Params &p [[buffer(2)]]
) {
    if (p.first_tile == 0) {
        for (uint i = 0; i < p.slots; ++i) best[i] = {missing, 0.0f};
    }
    for (uint tile = 0; tile < p.tiles; ++tile) {
        for (uint i = 0; i < p.slots; ++i) {
            Entry entry = partial[tile * p.slots + i];
            if (entry.row == missing) break;
            insert(best, p.slots, entry);
        }
    }
}
