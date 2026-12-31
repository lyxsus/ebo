//! Deterministic CPU matrix products and scalar math on typed buffers.
//! Independent of the language evaluator, RDF, neural state and GPU drivers.
mod dense;
mod hands;
pub mod math32;
mod vendor;

pub use dense::{Cell, Matrix, Real, each, product, threads};
pub use vendor::{exact_products, fast_math_enabled, use_fast_math, use_vendor_math};
