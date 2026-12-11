//! Huge Minecraft builds stored sparsely in 16³ sections, edited with
//! parallel shape operations and streamed to `.schem` / `.litematic`
//! without ever building the dense block array.

mod block;
mod export;
mod geom;
mod grid;
mod nbt;
mod ops;
mod pargz;
mod pattern;
mod section;
mod shape;
mod world;

pub use block::BlockId;
pub use cantera_core::{CanteraError, Result};
pub use export::{write_litematic, write_schem, SaveSummary};
pub use geom::IBox;
pub use glam::{DVec3, IVec2, IVec3, UVec3};
pub use pattern::{mix, Pattern};
pub use shape::{Axis, Coverage, Cuboid, Cylinder, Ellipsoid, Prism, Shape};
pub use world::{SectionKind, World};
