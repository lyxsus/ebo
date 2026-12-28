#include <metal_stdlib>
using namespace metal;

#pragma clang fp contract(off)

kernel void ebo_sparse_propagate(
    constant uint *shape [[buffer(0)]],
    device const uint *offsets [[buffer(1)]],
    device const uint *destinations [[buffer(2)]],
    device const float *weights [[buffer(3)]],
    device const float *input [[buffer(4)]],
    device const uint *present [[buffer(5)]],
    device float *output [[buffer(6)]],
    device uint *output_present [[buffer(7)]],
    device atomic_uint *error [[buffer(8)]],
    uint cell [[thread_position_in_grid]]
) {
    if (cell >= shape[0]) return;
    uint width = shape[1];
    uint row = cell / width;
    uint feature = cell % width;
    bool mean = shape[2] != 0;
    float sum = 0.0f;
    float divisor = 0.0f;
    bool any = false;
    for (uint edge = offsets[row]; edge < offsets[row + 1]; ++edge) {
        float weight = weights[edge];
        uint index = destinations[edge] * width + feature;
        if (weight == 0.0f || present[index] == 0) continue;
        sum = sum + weight * input[index];
        if (mean) divisor = divisor + weight;
        any = true;
    }
    if (!isfinite(sum) || !isfinite(divisor)) {
        atomic_store_explicit(error, 1u, memory_order_relaxed);
        return;
    }
    if (mean && any) sum = sum / divisor;
    if (!isfinite(sum)) {
        atomic_store_explicit(error, 1u, memory_order_relaxed);
        return;
    }
    output[cell] = sum;
    output_present[cell] = uint(any);
}
