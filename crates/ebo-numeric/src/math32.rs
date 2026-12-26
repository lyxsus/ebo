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
    const SHIFT: f64 = 6755399441055744.0;
    const C0: f64 = f64::from_bits(0x3fac6af84b912394) / (32.0 * 32.0 * 32.0);
    const C1: f64 = f64::from_bits(0x3fcebfce50fac4f3) / (32.0 * 32.0);
    const C2: f64 = f64::from_bits(0x3fe62e42ff0c52d6) / 32.0;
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
