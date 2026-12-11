//! Huge Minecraft builds stored sparsely in 16³ sections, edited with
//! parallel shape operations and streamed to `.schem` / `.litematic`
//! without ever building the dense block array.

mod block;
mod check;
mod export;
mod geom;
mod grid;
mod inspect;
mod nbt;
mod noise;
mod ops;
mod orient;
mod pargz;
mod pattern;
mod section;
mod shape;
mod template;
mod terrain;
mod world;

pub use block::BlockId;
pub use cantera_core::{CanteraError, Result};
pub use check::{CheckOptions, CheckReport, Issue, IssueKind};
pub use export::{write_litematic, write_schem, SaveSummary};
pub use geom::IBox;
pub use glam::{DVec3, IVec2, IVec3, UVec3};
pub use noise::{NoiseKind, NoiseSpec};
pub use orient::Orient;
pub use pattern::{mix, Pattern};
pub use shape::{Axis, Coverage, Cuboid, Cylinder, Ellipsoid, Prism, Shape};
pub use template::{PasteMode, Template};
pub use terrain::{poisson, skip_set, Columns, Layer, NO_HEIGHT};
pub use world::{SectionKind, World};
