//! Versioned, inert tensor messages. Reading a frame never runs a model,
//! follows a route or asserts a fact. Authority belongs to the receiving host.
pub mod attention;
pub mod device;
mod frame;
mod math;
mod model;
pub use math::Tolerance;
pub use model::{Activation, BIAS, Backward, ChoiceScope, Execution, Forward, Grant, Model};
mod proposal;
mod rdf;
pub use proposal::{Approval, Proposal};
mod rows;
mod session;
mod wire;
pub use rdf::VOCABULARY;
pub use session::{end, serve};

use crate::reason::Fault;
pub use frame::{Dtype, Frame, Header, Role, Route, VERSION};
pub use wire::{Encoding, Packet, Traffic};
pub type Result<T> = std::result::Result<T, Fault>;

fn invalid(message: impl ToString) -> Fault {
    Fault::new("N001", message.to_string())
}
fn mismatch(message: impl ToString) -> Fault {
    Fault::new("N002", message.to_string())
}
fn numeric(message: impl ToString) -> Fault {
    Fault::new("N003", message.to_string())
}
fn denied(message: impl ToString) -> Fault {
    Fault::new("N004", message.to_string())
}
fn transport(message: impl ToString) -> Fault {
    Fault::new("N005", message.to_string())
}
