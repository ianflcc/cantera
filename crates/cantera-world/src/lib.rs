//! Huge Minecraft builds stored sparsely in 16³ sections, edited with
//! parallel shape operations and streamed to `.schem` / `.litematic`
//! without ever building the dense block array.
//!
//! - [`World`] holds the blocks; shapes ([`Cuboid`], [`Ellipsoid`],
//!   [`Cylinder`], [`Prism`]) are filled with a [`Pattern`] (one block or a
//!   seeded [`mix`]).
//! - [`Template`] copies and pastes parts with turns and mirrors ([`Orient`]),
//!   sharing sections until they are edited.
//! - Terrain: [`NoiseSpec`], `World::terrain`, `scatter`, `smooth`, `erode`.
//! - Looking at a build: `World::check` ([`CheckOptions`] / [`CheckReport`]),
//!   `World::describe` and `World::fingerprint`.
//! - `World::save` streams to `.schem` or `.litematic`.
//! - [`EditedWorld`] keeps hand edits as a layer over a base world, so a
//!   recomputed base keeps them; [`WorldEditStack`] undoes and redoes them.
//!
//! Block ids ([`BlockId`]) are only meaningful inside one process.
//! `docs/architecture/world-engine.md`
//! explains the design.

mod anvil;
mod arch;
mod block;
mod check;
mod connect;
mod curve;
mod delta;
mod edited;
mod edits_file;
mod entities;
mod export;
mod geom;
mod grid;
mod inspect;
mod mcstructure;
mod nbt;
mod noise;
mod ops;
mod orient;
mod pargz;
mod pathfind;
mod pattern;
mod section;
mod shape;
mod template;
mod terrain;
mod weather;
mod world;

pub use anvil::{WorldOptions, WorldSummary, MAX_Y, MIN_Y};
pub use arch::RoofKind;
pub use block::BlockId;
pub use cantera_core::edit::EditKind;
pub use cantera_core::{CanteraError, Result};
pub use check::{check_ring, CheckOptions, CheckReport, Issue, IssueKind};
pub use curve::{spline, CurveKind};
pub use delta::{decode_delta, decode_known, encode_delta, encode_known, Delta, Known, RawSection};
pub use edited::{EditedWorld, WorldChange, WorldEdit, WorldEditStack};
pub use edits_file::{EditEntry, EditsFile, EDITS_FORMAT};
pub use entities::{
    banner, banner_pattern_name, container, from_file as entity_from_file, sign, Nbt,
    BANNER_PATTERNS, CONTAINER_SLOTS, DYES, MAX_PATTERNS, MAX_SIGN_LINE,
};
pub use export::{write_litematic, write_schem, PartInfo, PartsSummary, SaveSummary, NBT_TILE_MAX};
pub use geom::IBox;
pub use glam::{DVec3, IVec2, IVec3, UVec3};
pub use inspect::{SliceAxis, MAX_SLICE_SIDE};
pub use mcstructure::McstructureSummary;
pub use noise::{NoiseKind, NoiseSpec};
pub use orient::Orient;
pub use pathfind::{find_path, PathError, RoadPlan, RoadRules, WaterMode, MAX_CUT};
pub use pattern::{mix, Pattern};
pub use shape::{dome, Axis, Coverage, Cuboid, Cylinder, Ellipsoid, Prism, Shape, Torus};
pub use template::{PasteMode, Template};
pub use terrain::{poisson, skip_set, Columns, Layer, NO_HEIGHT};
pub use weather::{WeatherOpts, MAX_MOSS_RADIUS};
pub use world::{SectionKind, World};
