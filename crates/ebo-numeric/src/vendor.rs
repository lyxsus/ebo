//! Matrix products from the machine's own math library: Accelerate on macOS
//! and oneDNN on Linux. A host asks for them, because their results can differ
//! from the kernels in [`super::dense`] in the last bits. The library is
//! loaded when asked for, so that no build depends on it.
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

type Gemm<T> = fn(&Library, &[T], &[T], usize, bool, &mut [T]) -> bool;

struct Library {
    #[cfg(target_os = "macos")]
    single: Cblas<f32>,
    #[cfg(target_os = "macos")]
    double: Cblas<f64>,
    #[cfg(all(unix, not(target_os = "macos")))]
    single: Dnnl,
}

static LIBRARY: OnceLock<Library> = OnceLock::new();
static FAST: AtomicBool = AtomicBool::new(false);

/// Whether dense CPU products still use the reference accumulation order.
pub fn exact_products() -> bool {
    !fast_math_enabled() && LIBRARY.get().is_none()
}

/// Whether the host accepts results that differ in the last bits.
#[inline]
pub fn fast_math_enabled() -> bool {
    FAST.load(Ordering::Relaxed)
}

/// From now on in this process, let matrix products and sums round and order
/// their terms as is fastest: with the vendor library where one loads, and
/// otherwise with fused multiply-adds in Ebo's kernels.
pub fn use_fast_math() {
    FAST.store(true, Ordering::Relaxed);
    // Without the library, Ebo's own kernels are still faster than exact ones.
    let _ = use_vendor_math();
}

/// Use the vendor library for every later FP32 matrix product of this process,
/// and with Accelerate for FP64 too.
pub fn use_vendor_math() -> Result<(), String> {
    if LIBRARY.get().is_none() {
        let library = load()?;
        LIBRARY.get_or_init(|| library);
    }
    Ok(())
}

/// z = x @ w as in [`super::dense::product`]. False leaves z to Ebo's kernels.
pub(super) fn single(x: &[f32], w: &[f32], k: usize, transposed: bool, z: &mut [f32]) -> bool {
    multiply(Library::single, x, w, k, transposed, z)
}

pub(super) fn double(x: &[f64], w: &[f64], k: usize, transposed: bool, z: &mut [f64]) -> bool {
    multiply(Library::double, x, w, k, transposed, z)
}

fn multiply<T>(f: Gemm<T>, x: &[T], w: &[T], k: usize, transposed: bool, z: &mut [T]) -> bool {
    // This safe entrypoint can also be reached through generic numeric
    // trait bounds. Do not rely on the evaluator to check native strides.
    if k == 0
        || x.len() % k != 0
        || w.len() % k != 0
        || (x.len() / k).checked_mul(w.len() / k) != Some(z.len())
        || x.is_empty()
        || w.is_empty()
        || z.is_empty()
    {
        return false;
    }
    LIBRARY
        .get()
        .is_some_and(|library| f(library, x, w, k, transposed, z))
}

#[cfg(target_os = "macos")]
type Cblas<T> = unsafe extern "C" fn(
    i32,
    i32,
    i32,
    i32,
    i32,
    i32,
    T,
    *const T,
    i32,
    *const T,
    i32,
    T,
    *mut T,
    i32,
);

#[cfg(target_os = "macos")]
macro_rules! cblas {
    ($name:ident, $field:ident, $t:ty) => {
        impl Library {
            fn $name(&self, x: &[$t], w: &[$t], k: usize, transposed: bool, z: &mut [$t]) -> bool {
                const ROW_MAJOR: i32 = 101;
                const AS_IS: i32 = 111;
                const TRANSPOSED: i32 = 112;
                let (m, n) = (x.len() / k, w.len() / k);
                let (Ok(m32), Ok(n32), Ok(k32)) =
                    (i32::try_from(m), i32::try_from(n), i32::try_from(k))
                else {
                    return false;
                };
                let (op, stride) = if transposed {
                    (TRANSPOSED, k32)
                } else {
                    (AS_IS, n32)
                };
                // SAFETY: x holds m*k, w holds k*n and z holds m*n elements,
                // which the caller has checked and the strides describe.
                unsafe {
                    (self.$field)(
                        ROW_MAJOR,
                        AS_IS,
                        op,
                        m32,
                        n32,
                        k32,
                        1.,
                        x.as_ptr(),
                        k32,
                        w.as_ptr(),
                        stride,
                        0.,
                        z.as_mut_ptr(),
                        n32,
                    )
                }
                true
            }
        }
    };
}
#[cfg(target_os = "macos")]
cblas!(single, single, f32);
#[cfg(target_os = "macos")]
cblas!(double, double, f64);

#[cfg(target_os = "macos")]
fn load() -> Result<Library, String> {
    let path = c"/System/Library/Frameworks/Accelerate.framework/Accelerate";
    // SAFETY: the symbols have the CBLAS signatures of this system framework.
    unsafe {
        let handle = open(path).ok_or("Accelerate is not available")?;
        let find = |name: &std::ffi::CStr| {
            let p = libc::dlsym(handle, name.as_ptr());
            (!p.is_null()).then_some(p)
        };
        let (single, double) = find(c"cblas_sgemm")
            .zip(find(c"cblas_dgemm"))
            .ok_or("Accelerate has no matrix products")?;
        Ok(Library {
            single: std::mem::transmute::<*mut libc::c_void, Cblas<f32>>(single),
            double: std::mem::transmute::<*mut libc::c_void, Cblas<f64>>(double),
        })
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
type Dnnl = unsafe extern "C" fn(
    std::ffi::c_char,
    std::ffi::c_char,
    i64,
    i64,
    i64,
    f32,
    *const f32,
    i64,
    *const f32,
    i64,
    f32,
    *mut f32,
    i64,
) -> i32;

#[cfg(all(unix, not(target_os = "macos")))]
impl Library {
    fn single(&self, x: &[f32], w: &[f32], k: usize, transposed: bool, z: &mut [f32]) -> bool {
        let (m, n) = (x.len() / k, w.len() / k);
        let (op, stride) = if transposed { (b'T', k) } else { (b'N', n) };
        // SAFETY: x holds m*k, w holds k*n and z holds m*n elements, which
        // the caller has checked and the strides describe.
        let status = unsafe {
            (self.single)(
                b'N' as _,
                op as _,
                m as i64,
                n as i64,
                k as i64,
                1.,
                x.as_ptr(),
                k as i64,
                w.as_ptr(),
                stride as i64,
                0.,
                z.as_mut_ptr(),
                n as i64,
            )
        };
        status == 0
    }
    /// oneDNN has no FP64 product.
    fn double(&self, _: &[f64], _: &[f64], _: usize, _: bool, _: &mut [f64]) -> bool {
        false
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn load() -> Result<Library, String> {
    let missing = "oneDNN is not installed. On Debian and Ubuntu, install the package libdnnl3";
    // SAFETY: dnnl_sgemm has this signature in every release of oneDNN.
    unsafe {
        let handle = open(c"libdnnl.so.3")
            .or_else(|| open(c"libdnnl.so"))
            .ok_or(missing)?;
        let single = libc::dlsym(handle, c"dnnl_sgemm".as_ptr());
        if single.is_null() {
            return Err(missing.into());
        }
        Ok(Library {
            single: std::mem::transmute::<*mut libc::c_void, Dnnl>(single),
        })
    }
}

/// The handle stays open for the life of the process.
#[cfg(unix)]
unsafe fn open(name: &std::ffi::CStr) -> Option<*mut libc::c_void> {
    // SAFETY: the name is a terminated string, and loading a system math
    // library runs no code of ours.
    let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    (!handle.is_null()).then_some(handle)
}

#[cfg(not(unix))]
impl Library {
    fn single(&self, _: &[f32], _: &[f32], _: usize, _: bool, _: &mut [f32]) -> bool {
        false
    }
    fn double(&self, _: &[f64], _: &[f64], _: usize, _: bool, _: &mut [f64]) -> bool {
        false
    }
}

#[cfg(not(unix))]
fn load() -> Result<Library, String> {
    Err("no vendor math library is supported on this system".into())
}

#[cfg(test)]
mod tests {
    use super::load;

    // Calls the library directly, so that the process-wide switch stays off
    // for the tests that compare bits.
    #[test]
    fn the_library_agrees_with_plain_loops_in_both_layouts() {
        let Ok(library) = load() else {
            return eprintln!("skipped: no vendor math library");
        };
        let (m, k, n) = (3, 5, 4);
        // Whole numbers this small have exact products in every order.
        let x: Vec<f32> = (0..m * k).map(|i| (i % 7) as f32 - 3.).collect();
        let w: Vec<f32> = (0..k * n).map(|i| (i % 11) as f32 - 5.).collect();
        for transposed in [false, true] {
            let at = |h: usize, j: usize| w[if transposed { j * k + h } else { h * n + j }];
            let wanted: Vec<f32> = (0..m * n)
                .map(|i| (0..k).map(|h| x[i / n * k + h] * at(h, i % n)).sum())
                .collect();
            let mut z = vec![f32::NAN; m * n];
            assert!(library.single(&x, &w, k, transposed, &mut z));
            assert_eq!(z, wanted, "transposed: {transposed}");
        }
    }
}
