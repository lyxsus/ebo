//! The Float32 functions of the dense operations. Every machine computes them
//! the same way, so a model gives the same bits everywhere and the Lean files can
//! define them. A machine's own math library differs in last digits.

/// `2^(i/32)` as the bits of a double, less `i << 47`.
const POWERS: [u64; 32] = [
    0x3ff0000000000000,
    0x3fefd9b0d3158574,
    0x3fefb5586cf9890f,
    0x3fef9301d0125b51,
    0x3fef72b83c7d517b,
    0x3fef54873168b9aa,
    0x3fef387a6e756238,
    0x3fef1e9df51fdee1,
    0x3fef06fe0a31b715,
    0x3feef1a7373aa9cb,
    0x3feedea64c123422,
    0x3feece086061892d,
    0x3feebfdad5362a27,
    0x3feeb42b569d4f82,
    0x3feeab07dd485429,
    0x3feea47eb03a5585,
    0x3feea09e667f3bcd,
    0x3fee9f75e8ec5f74,
    0x3feea11473eb0187,
    0x3feea589994cce13,
    0x3feeace5422aa0db,
    0x3feeb737b0cdc5e5,
    0x3feec49182a3f090,
    0x3feed503b23e255d,
    0x3feee89f995ad3ad,
    0x3feeff76f2fb5e47,
    0x3fef199bdd85529c,
    0x3fef3720dcef9069,
    0x3fef5818dcfba487,
    0x3fef7c97337b9b5f,
    0x3fefa4afa2a490da,
    0x3fefd0765b6e4540,
];

const SHIFT: f64 = 6755399441055744.0;
const C0: f64 = f64::from_bits(0x3fac6af84b912394) / (32.0 * 32.0 * 32.0);
const C1: f64 = f64::from_bits(0x3fcebfce50fac4f3) / (32.0 * 32.0);
const C2: f64 = f64::from_bits(0x3fe62e42ff0c52d6) / 32.0;

/// `e^x`, by the method of Arm's optimized routines, which Linux also uses. It is
/// computed in Float64 and rounded once to Float32.
#[inline]
pub fn exp(x: f32) -> f32 {
    if x.is_nan() {
        return x;
    }
    if x >= 88.72284 {
        return f32::INFINITY;
    }
    if x <= -103.972 {
        return 0.0;
    }
    let z = f64::from_bits(0x3ff71547652b82fe) * 32.0 * f64::from(x);
    // Adding the shift rounds to a whole number and leaves it in the low bits.
    let shifted = z + SHIFT;
    let whole = shifted.to_bits();
    let r = z - (shifted - SHIFT);
    let power = f64::from_bits(POWERS[(whole % 32) as usize].wrapping_add(whole << 47));
    let high = C0 * r + C1;
    let low = C2 * r + 1.0;
    ((high * (r * r) + low) * power) as f32
}

pub use libm::{cosf as cos, sinf as sin, tanhf as tanh};

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx2")]
#[inline]
unsafe fn exp8(xs: &mut [f32], max: f32) {
    use std::arch::x86_64::*;
    // Only complete groups of eight. Gather indices are in 0..32.
    let (groups, tail) = xs.as_chunks_mut::<8>();
    for group in groups {
        unsafe {
            let x = _mm256_sub_ps(_mm256_loadu_ps(group.as_ptr()), _mm256_set1_ps(max));
            let small = _mm256_cmp_ps::<_CMP_LE_OQ>(x, _mm256_set1_ps(-103.972));
            let x = _mm256_andnot_ps(small, x);
            let splat = _mm512_set1_pd;
            let z = _mm512_mul_pd(
                _mm512_cvtps_pd(x),
                splat(f64::from_bits(0x3ff71547652b82fe) * 32.),
            );
            let shifted = _mm512_add_pd(z, splat(SHIFT));
            let i = _mm512_castpd_si512(shifted);
            let r = _mm512_sub_pd(z, _mm512_sub_pd(shifted, splat(SHIFT)));
            let idx = _mm512_and_si512(i, _mm512_set1_epi64(31));
            let base = _mm512_i64gather_epi64::<8>(idx, POWERS.as_ptr().cast());
            let pow = _mm512_castsi512_pd(_mm512_add_epi64(base, _mm512_slli_epi64::<47>(i)));
            let high = _mm512_add_pd(_mm512_mul_pd(splat(C0), r), splat(C1));
            let low = _mm512_add_pd(_mm512_mul_pd(splat(C2), r), splat(1.));
            let y = _mm512_mul_pd(
                _mm512_add_pd(_mm512_mul_pd(high, _mm512_mul_pd(r, r)), low),
                pow,
            );
            _mm256_storeu_ps(
                group.as_mut_ptr(),
                _mm256_andnot_ps(small, _mm512_cvtpd_ps(y)),
            );
        }
    }
    for x in tail {
        *x = exp(*x - max)
    }
}
/// Apply exp(x - max) in place, retaining scalar rounding and underflow.
#[inline(always)]
pub fn exp_shifted(xs: &mut [f32], max: f32) {
    #[cfg(target_arch = "x86_64")]
    if max.is_finite()
        && xs.iter().all(|x| *x <= max)
        && is_x86_feature_detected!("avx512f")
        && is_x86_feature_detected!("avx2")
    {
        // SAFETY: both features are detected, and the shifts are nonpositive.
        unsafe { exp8(xs, max) };
        return;
    }
    for x in xs {
        *x = exp(*x - max)
    }
}

#[test]
fn shifted_matches_each_scalar() {
    for scale in [0.001, 0.02, 1.0, 1000.0] {
        let mut v: Vec<f32> = (0..65539).map(|n| -(n as f32) * scale).collect();
        v[2] = f32::NEG_INFINITY;
        let expected: Vec<_> = v.iter().map(|x| exp(*x - 0.25).to_bits()).collect();
        exp_shifted(&mut v, 0.25);
        assert!(v.iter().zip(expected).all(|(x, y)| x.to_bits() == y));
    }
}
