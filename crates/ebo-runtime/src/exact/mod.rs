//! Exact, pure expressions. The graph evaluator supplies closed values and
//! captures. No solver can load a module, read a graph or mint a rewrite rule.
mod atom;
mod complex;
mod expr;
mod linear;
mod polynomial;
mod proof;
mod reduce;
mod sets;
mod solve;
pub(crate) mod word;

pub use atom::{Atom, Domain, Matrix, Number};
pub(crate) use complex::matrix;
pub use complex::{Complex, ComplexMatrix, inner, inverse, pullback, transpose};
pub use expr::Expr;
pub use linear::{Elimination, LinearFamily, RowOp};
pub use proof::{Claim, Proof, Rule, Verdict};
pub use reduce::{Reduction, Step};
pub use sets::{Fixed, Round, Support};
pub use solve::{Answer, Family, Interval, Solution, Status};

pub(crate) use atom::{integer, parse_number};
pub(crate) use expr::{Op, binary};
use num_bigint::BigInt;
use num_traits::{One, Zero};
pub(crate) use sets::Relation;
pub(crate) use solve::{DEFAULT_BUDGET, MAX_BUDGET};
use std::fmt;

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Invalid,
    Undefined,
    Unsupported,
    Exhausted,
    Obligation,
}

#[derive(Debug, Clone)]
pub struct Error {
    pub failure: Failure,
    pub message: String,
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self.failure {
            Failure::Invalid => "K001",
            Failure::Undefined => "K002",
            Failure::Unsupported => "K003",
            Failure::Exhausted => "K004",
            Failure::Obligation => "K005",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code(), self.message)
    }
}
impl std::error::Error for Error {}

fn invalid(msg: impl Into<String>) -> Error {
    Error {
        failure: Failure::Invalid,
        message: msg.into(),
    }
}
fn unsupported(msg: impl Into<String>) -> Error {
    Error {
        failure: Failure::Unsupported,
        message: msg.into(),
    }
}
fn undefined(msg: impl Into<String>) -> Error {
    Error {
        failure: Failure::Undefined,
        message: msg.into(),
    }
}
fn exhausted(msg: impl Into<String>) -> Error {
    Error {
        failure: Failure::Exhausted,
        message: msg.into(),
    }
}
fn obligation(msg: impl Into<String>) -> Error {
    Error {
        failure: Failure::Obligation,
        message: msg.into(),
    }
}

// Keep repeated squaring, deep terms and large requests from exhausting
// the host. Reaching a limit never constitutes a proof of emptiness.
const MAX_BITS: u64 = 16_384;
pub(crate) fn checked(n: Number) -> Result<Number> {
    if n.numer().bits().max(n.denom().bits()) > MAX_BITS {
        Err(exhausted("exact arithmetic exceeds the 16384-bit limit"))
    } else {
        Ok(n)
    }
}
#[derive(Debug)]
struct Budget {
    left: usize,
}
impl Budget {
    fn spend(&mut self, amount: usize) -> Result<()> {
        self.left = self
            .left
            .checked_sub(amount)
            .ok_or_else(|| exhausted("search budget exhausted"))?;
        Ok(())
    }
}
