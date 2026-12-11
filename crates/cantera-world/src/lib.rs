//! Huge Minecraft builds stored sparsely in 16³ sections, edited with
//! parallel shape operations and streamed to `.schem` / `.litematic`
//! without ever building the dense block array.

mod block;
mod geom;
mod grid;
#[allow(dead_code)] // used by the exporters (next task)
mod nbt;
mod ops;
#[allow(dead_code)] // used by the exporters (next task)
mod pargz;
mod pattern;
mod section;
mod shape;
mod world;

pub use block::BlockId;
pub use cantera_core::{CanteraError, Result};
pub use geom::IBox;
pub use glam::{DVec3, IVec2, IVec3, UVec3};
pub use pattern::{mix, Pattern};
pub use shape::{Axis, Coverage, Cuboid, Cylinder, Ellipsoid, Prism, Shape};
pub use world::World;
