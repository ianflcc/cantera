//! Huge Minecraft builds stored sparsely in 16³ sections, edited with
//! parallel shape operations and streamed to `.schem` / `.litematic`
//! without ever building the dense block array.

mod block;
mod geom;
mod section;
mod world;

pub use block::BlockId;
pub use cantera_core::{CanteraError, Result};
pub use geom::IBox;
pub use world::World;
