#include <metal_stdlib>
using namespace metal;

// The host bounds every dimension and the total cell count. One thread
// owns one output, including each parameter reduction. No floating atomics.
kernel void ebo_counts(
    constant uint *shape [[buffer(0)]],
    device const uint *row_start [[buffer(1)]],
    device const uint *papers_by_row [[buffer(2)]],
    device const uint *col_start [[buffer(3)]],
    device const uint *papers_by_col [[buffer(4)]],
    device float *x [[buffer(5)]],
    uint id [[thread_position_in_grid]]) {
    if (id >= shape[0]*shape[1]) return;
    uint i = id / shape[1], j = id % shape[1];
    uint r = row_start[i], c = col_start[j], total = 0;
    while (r < row_start[i+1] && c < col_start[j+1]) {
        uint left = papers_by_row[r], right = papers_by_col[c];
        total += uint(left == right);
        r += uint(left <= right);
        c += uint(right <= left);
    }
    x[id] = float(total);
}

kernel void ebo_forward(
    constant uint *shape [[buffer(0)]],
    device const float *x [[buffer(1)]],
    device const float *params [[buffer(2)]],
    device const float *draw [[buffer(3)]],
    device const uint *enabled [[buffer(4)]],
    device float *y [[buffer(5)]],
    device float *jacobian [[buffer(6)]],
    uint row [[thread_position_in_grid]]) {
    if (row >= shape[0]) return;
    if (!enabled[row]) {
        y[row] = 0.0f;
        jacobian[row] = 0.0f;
        return;
    }
    uint n = shape[1];
    float z = params[n];
    for (uint i = 0; i < n; ++i)
        z = z + x[row*n+i]*params[i];
    float a = shape[2] ? precise::tanh(z) : z;
    y[row] = draw[row]*a;
    jacobian[row] = draw[row]*(shape[2] ? 1.0f-a*a : 1.0f);
}

// In training mode 'incoming' contains targets for half squared error.
// Otherwise the host supplied the keyed upstream cotangent.
kernel void ebo_reverse(
    constant uint *shape [[buffer(0)]],
    device const float *incoming [[buffer(1)]],
    device const float *scores [[buffer(2)]],
    device const float *jacobian [[buffer(3)]],
    device const float *params [[buffer(4)]],
    device const uint *enabled [[buffer(5)]],
    device float *dz [[buffer(6)]],
    device float *dx [[buffer(7)]],
    uint row [[thread_position_in_grid]]) {
    if (row >= shape[0]) return;
    float dy = shape[3] ? scores[row]-incoming[row] : incoming[row];
    float d = enabled[row] ? dy*jacobian[row] : 0.0f;
    dz[row] = d;
    for (uint j = 0; j < shape[1]; ++j)
        dx[row*shape[1]+j] = enabled[row] ? d*params[j] : 0.0f;
}

kernel void ebo_parameters(
    constant uint *shape [[buffer(0)]],
    device const float *x [[buffer(1)]],
    device const float *dz [[buffer(2)]],
    device const uint *enabled [[buffer(3)]],
    device const float *params [[buffer(4)]],
    constant float &rate [[buffer(5)]],
    device float *dw [[buffer(6)]],
    device float *updated [[buffer(7)]],
    uint j [[thread_position_in_grid]]) {
    uint n = shape[1];
    if (j > n) return;
    float grad = 0.0f;
    for (uint i = 0; i < shape[0]; ++i) {
        if (!enabled[i]) continue;
        grad = grad + (j == n ? dz[i] : dz[i]*x[i*n+j]);
    }
    dw[j] = grad;
    updated[j] = params[j]-rate*grad;
}

kernel void ebo_dense(constant uint *s [[buffer(0)]],
 device const float *x [[buffer(1)]], device const float *w [[buffer(2)]],
 device float *y [[buffer(3)]], uint id [[thread_position_in_grid]]) {
    uint m=s[0], k=s[1], n=s[2];
    if (id >= m*n) return;
    uint i=id/n, j=id%n;
    float sum=0;
    for (uint t=0;t<k;t++) sum+=x[i*k+t]*w[s[3]?j*k+t:t*n+j];
    y[id]=sum;
}
// Weights are packed [out, in/8], parameters [out, in/64, 2].
// In the pullback we read the same encoded weight, reversing the contraction.
// No atomics or materialized transpose. Each lane owns one output element.
kernel void ebo_affine4(constant uint *s [[buffer(0)]],
    device const float *x [[buffer(1)]], device const uint *words [[buffer(2)]],
    device const float2 *affine [[buffer(3)]], device float *y [[buffer(4)]],
    uint id [[thread_position_in_grid]]) {
    const uint m=s[0], k=s[1], n=s[2];
    if (id >= m*n) return;
    const uint i=id/n, j=id%n;
    const bool reverse=s[3]!=0;
    float sum=0.0f;
    if (reverse) {
        for (uint t=0; t<k; ++t) {
            const uint q=t*n+j;
            const uint nibble = (words[q/8] >> ((q%8)*4)) & 15u;
            const float2 sb = affine[q/s[4]];
            const float w = float(nibble)*sb.x + sb.y;
            sum += x[i*k+t]*w;
        }
    } else {
        // The input width is a multiple of the group size. Load each pair once per
        // group and each packed word once, retaining the reduction order.
        for (uint g=0; g<k; g+=s[4]) {
            const uint q=j*k+g;
            const float2 sb = affine[q/s[4]];
            for (uint t=0; t<s[4]; t+=8) {
                const uint word=words[(q+t)/8];
                for (uint u=0; u<8; ++u) {
                    const float w=float((word >> (4*u)) & 15u)*sb.x+sb.y;
                    sum += x[i*k+g+t+u]*w;
                }
            }
        }
    }
    y[id]=sum;
}

// Checkpoint weights are read in place from a mapped archive. BFloat16 widens
// exactly to FP32. One lane owns one weight row and up to eight input rows, so
// a prefill block reads each weight once per eight tokens. Sums run over four or
// sixteen partial totals, which rounds differently from the scalar CPU order.
inline float4 widen(device const float *w) { return float4(*(device const packed_float4 *)w); }
inline float4 widen(device const ushort *w) {
    return as_type<float4>(uint4(ushort4(*(device const packed_ushort4 *)w)) << 16);
}
inline float widen1(device const float *w) { return *w; }
inline float widen1(device const ushort *w) { return as_type<float>(uint(*w) << 16); }

// The row count is a compile-time constant so that the inner loops unroll. A
// loop over a runtime count made eight rows five times as slow as one.
template <uint R, typename T>
inline void project_block(device const float *x, device const T *row,
    device float *y, uint k, uint n) {
    float4 acc[R] = {0};
    uint t=0;
    for (; t+4<=k; t+=4) {
        const float4 v=widen(row+t);
        for (uint r=0; r<R; ++r)
            acc[r] += float4(*(device const packed_float4 *)(x+r*k+t))*v;
    }
    for (uint r=0; r<R; ++r) {
        float sum=(acc[r].x+acc[r].y)+(acc[r].z+acc[r].w);
        for (uint u=t; u<k; ++u) sum += x[r*k+u]*widen1(row+u);
        y[ulong(r)*n]=sum;
    }
}
template <typename T>
inline void project_row(device const float *x, device const T *row,
    device float *y, uint k) {
    float4 a=0, b=0, c=0, d=0;
    uint t=0;
    for (; t+16<=k; t+=16) {
        device const packed_float4 *v = (device const packed_float4 *)(x+t);
        a += float4(v[0])*widen(row+t);
        b += float4(v[1])*widen(row+t+4);
        c += float4(v[2])*widen(row+t+8);
        d += float4(v[3])*widen(row+t+12);
    }
    const float4 total=(a+b)+(c+d);
    float sum=(total.x+total.y)+(total.z+total.w);
    for (; t<k; ++t) sum += x[t]*widen1(row+t);
    y[0]=sum;
}

template <typename T>
kernel void ebo_mapped(constant uint *s [[buffer(0)]],
    device const float *x [[buffer(1)]], device const T *w [[buffer(2)]],
    device float *y [[buffer(3)]], uint2 id [[thread_position_in_grid]]) {
    const uint m=s[0], k=s[1], n=s[2], j=id.x, first=id.y*8;
    if (j >= n || first >= m) return;
    const uint rows=min(8u, m-first);
    device const float *input = x + ulong(first)*k;
    device float *out = y + ulong(first)*n + j;
    if (!s[3]) {
        // [in,out] storage as used by GPT-2.
        float sum[8] = {0};
        for (uint t=0; t<k; ++t) {
            const float v=widen1(w + ulong(t)*n + j);
            for (uint r=0; r<rows; ++r) sum[r] += input[r*k+t]*v;
        }
        for (uint r=0; r<rows; ++r) out[ulong(r)*n]=sum[r];
        return;
    }
    device const T *row = w + ulong(j)*k;
    switch (rows) {
        case 1: project_row(input, row, out, k); break;
        case 2: project_block<2>(input, row, out, k, n); break;
        case 3: project_block<3>(input, row, out, k, n); break;
        case 4: project_block<4>(input, row, out, k, n); break;
        case 5: project_block<5>(input, row, out, k, n); break;
        case 6: project_block<6>(input, row, out, k, n); break;
        case 7: project_block<7>(input, row, out, k, n); break;
        default: project_block<8>(input, row, out, k, n);
    }
}
template [[host_name("ebo_mapped_f32")]] kernel void ebo_mapped<float>(constant uint *,
    device const float *, device const float *, device float *, uint2);
template [[host_name("ebo_mapped_bf16")]] kernel void ebo_mapped<ushort>(constant uint *,
    device const float *, device const ushort *, device float *, uint2);
