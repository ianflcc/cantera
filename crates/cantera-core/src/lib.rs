//! Converts 3D models (glTF/GLB, OBJ, STL) into Minecraft Java schematics
//! (`.schem` Sponge v2 and `.litematic`). Nothing here prints; progress and
//! warnings go through [`Report`].

mod assets;
pub mod blocks;
pub mod blockstate;
pub mod color;
pub mod colorgen;
pub mod edit;
pub mod error;
pub mod export;
pub mod fill;
pub mod grid;
pub mod import;
pub mod load;
pub mod matching;
pub mod materials;
pub mod mesh;
pub mod pipeline;
pub mod python;
pub mod registry;
pub mod report;
pub mod sample;
pub mod shape;
pub mod slopes;
pub mod textures;
pub mod transform;
pub mod version;

/// Fixture writers shared with the integration tests. Declared once here:
/// a `#[path]` inside an inline test module would have to walk through
/// directories that do not exist, which only Windows tolerates.
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
pub(crate) mod test_common;

pub use blocks::{build_palette, BlockColor, BlockTable, Palette, PaletteSource, PRESETS};
pub use edit::{BlockRef, CellChange, Edit, EditKind, EditStack, EditedGrid};
pub use error::{CanteraError, Result};
pub use export::OutputFormat;
pub use grid::{BlockGrid, FillMode, GridOptions};
pub use pipeline::{match_grid, GridParams, ModelParams, Pipeline, Resolved, Sampled};
pub use report::{format_count, CollectReport, NoReport, Report, Stage, Warning};
pub use textures::{BlockFaces, FaceTexture, TextureLibrary};
pub use transform::{SizeSpec, Up};

use glam::UVec3;
use std::path::PathBuf;

/// Minecraft's build limit; taller models still convert, with a warning.
pub(crate) const WORLD_HEIGHT: u32 = 384;

pub struct ConvertOptions {
    pub input: PathBuf,
    pub output: PathBuf,
    pub size: SizeSpec,
    /// `None` picks the format's usual axis (STL is Z-up).
    pub up: Option<Up>,
    pub fill: FillMode,
    pub interior: Option<String>,
    pub palette: PaletteSource,
    /// Force a single block for the whole model.
    pub block: Option<String>,
    /// `None` targets the newest known version.
    pub mc_version: Option<String>,
    /// Alternative color table; `None` uses the bundled one.
    pub colors: Option<PathBuf>,
    /// Apply 3D ordered dithering in OKLab space when matching colors.
    pub dither: bool,
    /// Slabs and stairs from the model's slopes.
    pub slopes: bool,
    /// Stained glass for the translucent parts of the model.
    pub glass: bool,
}

pub struct ConvertSummary {
    pub size: UVec3,
    pub total_blocks: u64,
    /// Non-air blocks, most used first.
    pub counts: Vec<(String, u64)>,
}

/// Runs the whole pipeline: load, normalize, sample, fill, match, export.
/// The output file is only touched once everything else has succeeded.
pub fn convert(opts: &ConvertOptions, report: &dyn Report) -> Result<ConvertSummary> {
    OutputFormat::from_path(&opts.output)?;
    let params = GridParams {
        fill: opts.fill,
        interior: opts.interior.clone(),
        palette: opts.palette.clone(),
        exclude: Default::default(),
        block: opts.block.clone(),
        mc_version: opts.mc_version.clone(),
        colors: opts.colors.clone(),
        dither: opts.dither,
        slopes: opts.slopes,
        glass: opts.glass,
    };
    // Version, table and palette are checked before the (slow) model load.
    let resolved = params.resolve(report)?;
    let mut pipeline = Pipeline::open(&opts.input, report)?;
    let sampled = pipeline.sample(
        &ModelParams {
            size: opts.size,
            up: opts.up,
        },
        report,
    )?;
    drop(pipeline);
    let grid = match_grid(&sampled, &resolved, report)?;

    report.progress(Stage::Export, 0, 1);
    export::write_file(&grid, resolved.mc, &opts.output)?;
    report.progress(Stage::Export, 1, 1);

    Ok(ConvertSummary {
        size: sampled.dims,
        total_blocks: grid.total_blocks(),
        counts: grid.counts(),
    })
}
