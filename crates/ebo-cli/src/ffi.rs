use ebo_modules::{Program, Source};
use ebo_runtime::program::{decode, encode, offline_call};
use serde_json::{Value, json};
use std::ffi::{CStr, CString, c_char};

fn evaluate(src: &str, name: &str, args: &str) -> Result<Value, String> {
    let p = Program::link(Source::new("embedded.ebo", src.to_owned()), |_, _| {
        Err("external module unavailable".into())
    })
    .map_err(|e| e.to_string())?;
    let a: Vec<Value> = serde_json::from_str(args).map_err(|e| e.to_string())?;
    encode(
        offline_call(
            &p,
            name,
            a.into_iter().map(decode).collect::<Result<_, _>>()?,
        )
        .map_err(|e| e.to_string())?,
    )
}
/// # Safety
/// Each non-null pointer must reference a readable NUL-terminated string for this call.
/// Release the returned JSON envelope exactly once with ebo_free_v1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ebo_call_v1(
    src: *const c_char,
    name: *const c_char,
    args: *const c_char,
) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        let read = |p: *const c_char| {
            if p.is_null() {
                return Err("null argument".to_string());
            }
            unsafe { CStr::from_ptr(p) }
                .to_str()
                .map_err(|e| e.to_string())
        };
        evaluate(read(src)?, read(name)?, read(args)?)
    });
    let response = match result {
        Ok(Ok(v)) => json!({"ok":v}),
        Ok(Err(e)) => json!({"error":e}),
        Err(_) => json!({"error":"runtime panic"}),
    };
    CString::new(response.to_string()).unwrap().into_raw()
}
/// # Safety
/// Pass null or an unmodified, live result pointer from ebo_call_v1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ebo_free_v1(p: *mut c_char) {
    if !p.is_null() {
        drop(unsafe { CString::from_raw(p) })
    }
}

#[test]
fn handles_bad_inputs() {
    for src in [std::ptr::null(), c"pub f() = 1.".as_ptr()] {
        unsafe {
            let response = ebo_call_v1(src, c"f".as_ptr(), c"bad".as_ptr());
            let json: Value = serde_json::from_slice(CStr::from_ptr(response).to_bytes()).unwrap();
            assert!(json["error"].is_string());
            ebo_free_v1(response)
        }
    }
}
