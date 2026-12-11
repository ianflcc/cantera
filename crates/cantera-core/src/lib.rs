//! Converts 3D models (glTF/GLB, OBJ, STL) into Minecraft Java schematics
//! (`.schem` Sponge v2 and `.litematic`). Nothing here prints; progress and
//! warnings go through [`Report`].

pub mod blocks;
pub mod color;
pub mod colorgen;
pub mod error;
pub mod export;
pub mod fill;
pub mod grid;
pub mod load;
pub mod matching;
pub mod mesh;
pub mod report;
pub mod sample;
pub mod transform;
pub mod version;

pub use blocks::{build_palette, BlockColor, BlockTable, Palette, PaletteSource, PRESETS};
pub use error::{CanteraError, Result};
pub use export::OutputFormat;
pub use grid::{BlockGrid, FillMode, GridOptions};
pub use report::{format_count, CollectReport, NoReport, Report, Stage, Warning};
pub use transform::{SizeSpec, Up};

use glam::UVec3;
use std::path::PathBuf;

/// Minecraft's build limit; taller models still convert, with a warning.
const WORLD_HEIGHT: u32 = 384;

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
    let format = OutputFormat::from_path(&opts.output)?;
    let mc = match &opts.mc_version {
        Some(name) => version::find(name)?,
        None => version::latest(),
    };
    let table = match &opts.colors {
        Some(path) => BlockTable::load(path)?,
        None => BlockTable::bundled()?,
    };
    let palette = match opts.block {
        Some(_) => Palette { blocks: Vec::new() },
        None => build_palette(&table, &opts.palette, mc, report)?,
    };

    report.progress(Stage::Load, 0, 1);
    let mut mesh = load::load(&opts.input, report)?;
    report.progress(Stage::Load, 1, 1);

    let up = opts
        .up
        .unwrap_or_else(|| transform::default_up(&opts.input));
    let dims = transform::normalize(&mut mesh, up, opts.size)?;
    grid::check_size(dims)?;
    if dims.y > WORLD_HEIGHT {
        report.warn(Warning::ExceedsWorldHeight { height: dims.y });
    }

    report.progress(Stage::Sample, 0, 1);
    let surface = sample::sample_surface(&mesh, dims);
    drop(mesh);
    report.progress(Stage::Sample, 1, 1);

    let grid = grid::build_grid(
        dims,
        &surface,
        &palette,
        &table,
        &GridOptions {
            fill: opts.fill,
            force_block: opts.block.as_deref(),
            interior: opts.interior.as_deref(),
        },
        report,
    )?;

    report.progress(Stage::Export, 0, 1);
    let mut bytes = Vec::new();
    match format {
        OutputFormat::Schem => export::write_schem(&grid, mc.data_version, &mut bytes)?,
        OutputFormat::Litematic => {
            let name = opts
                .output
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("cantera");
            export::write_litematic(&grid, mc, name, &mut bytes)?
        }
    }
    std::fs::write(&opts.output, bytes)?;
    report.progress(Stage::Export, 1, 1);

    Ok(ConvertSummary {
        size: dims,
        total_blocks: grid.total_blocks(),
        counts: grid.counts(),
    })
}
