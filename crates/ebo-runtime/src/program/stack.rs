//! Room for deep recursion. When little of the current stack is left, the
//! evaluator continues on a new segment and frees it on the way back.
pub(super) const TOO_DEEP: &str =
    "recursion is too deep. Make the recursive call the last step, or use iterate";

/// Space that one step may need before the next check.
#[cfg(not(target_family = "wasm"))]
const SPARE: usize = 512 << 10;
#[cfg(not(target_family = "wasm"))]
const SEGMENT: usize = 16 << 20;
/// All segments of one engine together.
#[cfg(not(target_family = "wasm"))]
const LIMIT: usize = 1 << 30;
/// Nesting where the stack cannot be measured or extended.
pub(super) const FIXED: usize = 80;
/// The same bound for a program that ships with Ebo. Its recursion follows the
/// nesting of shapes, which is checked before it runs. Such a build links a
/// larger stack.
pub(super) const TRUSTED: usize = 4000;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Room {
    Enough,
    #[cfg(not(target_family = "wasm"))]
    Extend,
}

impl Room {
    /// Decide where the next step runs, and count any new segment in `used`.
    /// `None` when the recursion has reached its limit.
    #[cfg(not(target_family = "wasm"))]
    pub(super) fn check(depth: usize, used: &mut usize, fixed: usize) -> Option<Self> {
        match stacker::remaining_stack() {
            Some(left) if left >= SPARE => Some(Self::Enough),
            Some(_) if *used + SEGMENT <= LIMIT.min(crate::memory::limit() / 2) => {
                *used += SEGMENT;
                Some(Self::Extend)
            }
            Some(_) => None,
            None => (depth < fixed).then_some(Self::Enough),
        }
    }
    #[cfg(target_family = "wasm")]
    pub(super) fn check(depth: usize, _: &mut usize, fixed: usize) -> Option<Self> {
        (depth < fixed).then_some(Self::Enough)
    }
    pub(super) fn bytes(self) -> usize {
        match self {
            Self::Enough => 0,
            #[cfg(not(target_family = "wasm"))]
            Self::Extend => SEGMENT,
        }
    }
    pub(super) fn run<T>(self, step: impl FnOnce() -> T) -> T {
        match self {
            Self::Enough => step(),
            #[cfg(not(target_family = "wasm"))]
            Self::Extend => stacker::grow(SEGMENT, step),
        }
    }
}

/// Run a small recursive step over a nested value, on a new segment when
/// little stack is left.
#[inline]
pub(super) fn roomy<T>(step: impl FnOnce() -> T) -> T {
    #[cfg(not(target_family = "wasm"))]
    if stacker::remaining_stack().is_some_and(|left| left < SPARE / 4) {
        return stacker::grow(SEGMENT, step);
    }
    step()
}
