//! Process memory limits, per-request allowances and cooperative cancellation.
//!
//! Install [`Counted`] as the global allocator to track the Rust heap. Both
//! import paths use the same counters and thread-local allowances. The evaluator
//! reports M009 when a limit is exceeded. The allocator stops the process if
//! the live heap grows more than an eighth beyond the process limit.
pub use ebo_memory::{
    Allowance, CancelRead, Cancelled, Counted, ReadScope, VARIABLE, checkpoint, configure,
    inherited, read_scope, size, within,
};

#[cfg(all(feature = "jit", not(target_family = "wasm")))]
pub(crate) use ebo_memory::settle;
pub(crate) use ebo_memory::{exceeded, lacks, limit};
