//! The graph is serialized once. Token and output buffers are borrowed only for
//! a synchronous call, and the session stays on its creating thread.
use super::{Json, Path, Result, err};
use std::{
    ffi::{CString, c_char, c_void},
    ptr::NonNull,
};

unsafe extern "C" {
    fn ebo_mlx_open(
        root: *const c_char,
        plan: *const c_char,
        out: *mut *mut c_void,
        error: *mut c_char,
        capacity: usize,
    ) -> bool;
    fn ebo_mlx_pass(
        session: *mut c_void,
        position: i32,
        ids: *const i32,
        n: i32,
        vocab: i32,
        prefill: bool,
        save: bool,
        sample: bool,
        data: *mut u8,
        bytes: usize,
        next: *mut i32,
        error: *mut c_char,
        capacity: usize,
    ) -> bool;
    fn ebo_mlx_truncate(
        session: *mut c_void,
        kept: i32,
        error: *mut c_char,
        capacity: usize,
    ) -> bool;
    fn ebo_mlx_close(session: *mut c_void);
}

fn check(call: impl FnOnce(*mut c_char, usize) -> bool) -> Result<()> {
    let mut message = [0u8; 1024];
    if call(message.as_mut_ptr().cast(), message.len()) {
        return Ok(());
    }
    let len = message
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(message.len());
    Err(format!("MLX: {}", String::from_utf8_lossy(&message[..len])))
}

pub(super) struct Graph(NonNull<c_void>);

impl Graph {
    pub(super) fn open(root: &Path, plan: &Json) -> Result<Self> {
        let root = CString::new(root.as_os_str().as_encoded_bytes()).map_err(err)?;
        let plan = CString::new(plan.to_string()).map_err(err)?;
        let mut handle = std::ptr::null_mut();
        // SAFETY: both strings live through the call. On success C++ transfers
        // a single owned session, released by Drop.
        check(|e, len| unsafe { ebo_mlx_open(root.as_ptr(), plan.as_ptr(), &mut handle, e, len) })?;
        NonNull::new(handle)
            .map(Self)
            .ok_or_else(|| "missing MLX session".into())
    }

    pub(super) fn truncate(&mut self, kept: usize) -> Result<()> {
        let kept = i32::try_from(kept).map_err(err)?;
        // SAFETY: the handle is live and exclusively borrowed.
        check(|e, len| unsafe { ebo_mlx_truncate(self.0.as_ptr(), kept, e, len) })
    }

    pub(super) fn pass(
        &mut self,
        position: usize,
        ids: &[i32],
        vocab: usize,
        mode: super::Mode,
        data: &mut [u8],
    ) -> Result<Option<usize>> {
        let position = i32::try_from(position).map_err(err)?;
        let n = i32::try_from(ids.len()).map_err(err)?;
        let vocab = i32::try_from(vocab).map_err(err)?;
        let mut next = -1;
        // SAFETY: slices and their exact lengths are paired. C++ copies IDs
        // into MLX storage and checks result.nbytes() before copying output.
        check(|e, len| unsafe {
            ebo_mlx_pass(
                self.0.as_ptr(),
                position,
                ids.as_ptr(),
                n,
                vocab,
                mode.prefill,
                mode.output,
                mode.sample,
                data.as_mut_ptr(),
                data.len(),
                &mut next,
                e,
                len,
            )
        })?;
        match next {
            -1 if mode.prefill || mode.sample => Ok(None),
            id if (0..vocab).contains(&id) && !mode.prefill && !mode.sample => {
                Ok(Some(id as usize))
            }
            _ => Err("invalid MLX prediction".into()),
        }
    }
}

impl Drop for Graph {
    fn drop(&mut self) {
        // SAFETY: Graph is not Clone and owns exactly one session.
        unsafe { ebo_mlx_close(self.0.as_ptr()) }
    }
}
