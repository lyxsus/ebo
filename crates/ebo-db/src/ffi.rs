//! The C interface, declared in `include/ebo_db.h`. A call that returns text
//! gives `{"ok":...}` or `{"error":"..."}`, to be freed with `ebo_db_free_v1`.
use crate::{Answer, Database, Options, Wanted};
use serde_json::{Value, json};
use std::{
    ffi::{CStr, CString, c_char},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
};

/// # Safety
/// A non-null pointer must reference a readable NUL-terminated string.
unsafe fn text<'a>(p: *const c_char) -> Result<&'a str, String> {
    if p.is_null() {
        return Err("null argument".into());
    }
    unsafe { CStr::from_ptr(p) }
        .to_str()
        .map_err(|e| e.to_string())
}
fn owned(text: String) -> *mut c_char {
    // JSON escapes every NUL.
    CString::new(text).map_or(ptr::null_mut(), CString::into_raw)
}
/// Do something, turning a failure or a panic into its words.
fn caught<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err("ebo-db panicked".into()))
}
fn envelope(result: Result<Value, String>) -> *mut c_char {
    owned(
        match result {
            Ok(v) => json!({"ok": v}),
            Err(e) => json!({"error": e}),
        }
        .to_string(),
    )
}

/// Open a database, or make an empty one. Gives null on failure, and then sets
/// `error`, if it is not null, to the reason.
///
/// # Safety
/// `path` must be a NUL-terminated string, and `error` null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ebo_db_open_v1(
    path: *const c_char,
    read_only: i32,
    error: *mut *mut c_char,
) -> *mut Database {
    let opened = caught(|| {
        let options = Options {
            read_only: read_only != 0,
            ..Options::default()
        };
        Database::open_with(unsafe { text(path) }?, options).map_err(|e| e.to_string())
    });
    let (db, reason) = match opened {
        Ok(db) => (Box::into_raw(Box::new(db)), ptr::null_mut()),
        Err(e) => (ptr::null_mut(), owned(e)),
    };
    if !error.is_null() {
        unsafe { *error = reason };
    } else if !reason.is_null() {
        drop(unsafe { CString::from_raw(reason) });
    }
    db
}

/// Run a query. `ok` holds SPARQL 1.1 JSON results for SELECT and ASK, and a
/// string of N-Triples for CONSTRUCT and DESCRIBE.
///
/// # Safety
/// `db` must be null or open, and `sparql` null or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ebo_db_query_v1(
    db: *const Database,
    sparql: *const c_char,
) -> *mut c_char {
    envelope(caught(|| {
        let db = unsafe { db.as_ref() }.ok_or("null argument")?;
        let answer = db
            .query(unsafe { text(sparql) }?)
            .map_err(|e| e.to_string())?;
        let (_, bytes) = answer
            .serialize(Wanted::default())
            .map_err(|e| e.to_string())?;
        match answer {
            Answer::Graph(_) => Ok(Value::String(
                String::from_utf8(bytes).map_err(|e| e.to_string())?,
            )),
            _ => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
        }
    }))
}

/// Run an update. `ok` is null.
///
/// # Safety
/// As for `ebo_db_query_v1`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ebo_db_update_v1(
    db: *const Database,
    sparql: *const c_char,
) -> *mut c_char {
    envelope(caught(|| {
        let db = unsafe { db.as_ref() }.ok_or("null argument")?;
        db.update(unsafe { text(sparql) }?)
            .map_err(|e| e.to_string())?;
        Ok(Value::Null)
    }))
}

/// # Safety
/// Pass null or a text that this interface returned, once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ebo_db_free_v1(text: *mut c_char) {
    if !text.is_null() {
        drop(unsafe { CString::from_raw(text) });
    }
}

/// # Safety
/// Pass null or an open database, once, when no call is using it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ebo_db_close_v1(db: *mut Database) {
    if !db.is_null() {
        drop(unsafe { Box::from_raw(db) });
    }
}
