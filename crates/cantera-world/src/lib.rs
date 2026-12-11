//! Huge Minecraft builds stored sparsely in 16³ sections, edited with
//! parallel shape operations and streamed to `.schem` / `.litematic`
//! without ever building the dense block array.

mod block;
#[allow(dead_code)] // used by World (next task)
mod section;

pub use block::BlockId;
pub use cantera_core::{CanteraError, Result};
