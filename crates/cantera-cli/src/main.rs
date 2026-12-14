mod report;
mod run;
mod summary;

use anyhow::{bail, Context, Result};
use cantera_core::{
    build_palette, match_grid, version, BlockTable, ConvertOptions, FillMode, GridParams,
    ModelParams, PaletteSource, Pipeline, SizeSpec, Up, PRESETS,
};
use cantera_world::{IVec3, UVec3, World, WorldOptions};
use clap::{ArgGroup, Args, Parser, Subcommand, ValueEnum};
use report::CliReport;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "cantera",
    version,
    about = "Convert 3D models into Minecraft Java schematics"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Convert a glTF/GLB, OBJ or STL model into a .schem or .litematic file
    Convert(ConvertArgs),
    /// Run a Python build script (needs `pip install cantera-mc`)
    Run(run::RunArgs),
    /// List the built-in palettes
    Palettes,
    /// Inspect a palette
    Palette {
        #[command(subcommand)]
        command: PaletteCommand,
    },
    /// Manage the block color table
    Colors {
        #[command(subcommand)]
        command: ColorsCommand,
    },
    /// Manage the block-state registry used to validate block names
    Blocks {
        #[command(subcommand)]
        command: BlocksCommand,
    },
}

#[derive(Subcommand)]
enum BlocksCommand {
    /// Generate the block-state registry from Minecraft client jars
    Build {
        /// Client jar (`.minecraft/versions/<v>/<v>.jar`); repeat for several versions
        #[arg(long = "jar", required = true)]
        jars: Vec<PathBuf>,
        /// Where to write the JSON registry
        #[arg(short, long)]
        output: PathBuf,
        /// Overwrite the output file if it exists
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum ColorsCommand {
    /// Generate a color table from Minecraft client jars and resource packs
    Build {
        /// Client jar (`.minecraft/versions/<v>/<v>.jar`); repeat for several versions
        #[arg(long = "jar", required = true)]
        jars: Vec<PathBuf>,
        /// Resource pack zip layered on top of the jars; repeat, later ones win
        #[arg(long = "resource-pack")]
        resource_packs: Vec<PathBuf>,
        /// Where to write the JSON table
        #[arg(short, long)]
        output: PathBuf,
        /// Overwrite the output file if it exists
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum PaletteCommand {
    /// Print the blocks a palette would use
    Show {
        /// Preset name or path to a .txt palette
        palette: String,
        /// Color table to use instead of the bundled one
        #[arg(long)]
        colors: Option<PathBuf>,
        /// Target Minecraft version (default: newest known)
        #[arg(long = "mc-version")]
        mc_version: Option<String>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum UpArg {
    Y,
    Z,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum AlphaArg {
    Cutout,
    Glass,
}

#[derive(Clone, Copy, ValueEnum)]
enum FillArg {
    Hollow,
    Solid,
}

#[derive(Args)]
#[command(group(ArgGroup::new("sizing").args(["size", "height", "scale"]).multiple(false)))]
struct ConvertArgs {
    /// Model to convert (.glb, .gltf, .obj, .stl)
    input: PathBuf,
    /// Output file (.schem or .litematic), or folder when using --world / --split
    #[arg(short, long)]
    output: PathBuf,
    /// Write directly into a Minecraft Java 1.18+ world folder instead of a schematic
    #[arg(long, conflicts_with = "split")]
    world: bool,
    /// Vertical offset (blocks) when exporting with --world [default: 0]
    #[arg(long = "y-offset", default_value_t = 0, allow_hyphen_values = true)]
    y_offset: i32,
    /// Biome ID for chunks written with --world [default: minecraft:plains]
    #[arg(long, default_value = "minecraft:plains")]
    biome: String,
    /// Do not back up modified .mca region files when exporting with --world
    #[arg(long = "no-backup")]
    no_backup: bool,
    /// Level name in level.dat when --world creates a new world
    #[arg(long = "level-name")]
    level_name: Option<String>,
    /// Split into multiple .litematic files of at most N×384×N blocks inside --output
    #[arg(long, value_name = "SIZE")]
    split: Option<u32>,
    /// Length of the longest side, in blocks [default: 64]
    #[arg(long)]
    size: Option<u32>,
    /// Height of the model, in blocks
    #[arg(long)]
    height: Option<u32>,
    /// Blocks per model unit
    #[arg(long)]
    scale: Option<f32>,
    /// Which model axis points up [default: y, or z for STL]
    #[arg(long, value_enum)]
    up: Option<UpArg>,
    /// Only the outer shell, or fill the inside too
    #[arg(long, value_enum, default_value = "hollow")]
    fill: FillArg,
    /// Block for the inside with --fill solid [default: most used surface block]
    #[arg(long)]
    interior: Option<String>,
    /// Allowed blocks: a preset name (see `cantera palettes`) or a .txt file
    #[arg(long, default_value = "all")]
    palette: String,
    /// Use this single block everywhere, ignoring colors
    #[arg(long)]
    block: Option<String>,
    /// Target Minecraft version [default: newest known]
    #[arg(long = "mc-version")]
    mc_version: Option<String>,
    /// Color table to use instead of the bundled one
    #[arg(long)]
    colors: Option<PathBuf>,
    /// Apply 3D ordered dithering in OKLab space to smooth color gradients
    #[arg(long)]
    dither: bool,
    /// Use slabs and stairs where the model's surface slopes
    #[arg(long)]
    slopes: bool,
    /// How to treat translucent texture pixels: drop them, or make stained glass
    #[arg(long, value_enum, default_value = "cutout")]
    alpha: AlphaArg,
    /// Also write the materials list (items, stacks, shulker boxes) to a .csv, .md or .txt file
    #[arg(long, value_name = "FILE")]
    materials: Option<PathBuf>,
    /// Overwrite the output file if it exists
    #[arg(long)]
    force: bool,
}

fn palette_source(arg: &str) -> Result<PaletteSource> {
    if PRESETS.contains(&arg) {
        Ok(PaletteSource::Preset(arg.to_string()))
    } else if Path::new(arg).is_file() {
        Ok(PaletteSource::File(PathBuf::from(arg)))
    } else {
        bail!(
            "palette {arg:?} is neither a preset ({}) nor an existing file",
            PRESETS.join(", ")
        )
    }
}

fn convert(args: ConvertArgs) -> Result<()> {
    let size = match (args.size, args.height, args.scale) {
        (Some(n), _, _) => SizeSpec::Size(n),
        (_, Some(n), _) => SizeSpec::Height(n),
        (_, _, Some(s)) => SizeSpec::Scale(s),
        _ => SizeSpec::Size(64),
    };
    let up = args.up.map(|u| match u {
        UpArg::Y => Up::Y,
        UpArg::Z => Up::Z,
    });
    let fill = match args.fill {
        FillArg::Hollow => FillMode::Hollow,
        FillArg::Solid => FillMode::Solid,
    };
    let palette = palette_source(&args.palette)?;

    if args.world || args.split.is_some() {
        if args.output.is_file() {
            bail!(
                "{} is a file; --world and --split expect a folder path",
                args.output.display()
            );
        }
        let params = GridParams {
            fill,
            interior: args.interior,
            palette,
            exclude: Default::default(),
            block: args.block,
            mc_version: args.mc_version,
            colors: args.colors,
            dither: args.dither,
            slopes: args.slopes,
            glass: args.alpha == AlphaArg::Glass,
        };
        let report = CliReport::new();
        let resolved = params.resolve(&report)?;
        let mut pipeline = Pipeline::open(&args.input, &report)
            .with_context(|| format!("could not convert {}", args.input.display()))?;
        let sampled = pipeline.sample(&ModelParams { size, up }, &report)?;
        drop(pipeline);
        let grid = match_grid(&sampled, &resolved, &report)?;
        let world = World::from_grid(&grid, IVec3::ZERO);

        if args.world {
            let level_name = args.level_name.unwrap_or_else(|| {
                args.output
                    .file_name()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("cantera")
                    .to_string()
            });
            let opts = WorldOptions {
                y_offset: args.y_offset,
                biome: args.biome,
                backup: !args.no_backup,
                level_name,
            };
            let res = world.save_world(&args.output, resolved.mc, &opts, &report);
            report.finish();
            let summary = res?;
            let status = if summary.created {
                "new world"
            } else {
                "updated"
            };
            println!(
                "✔ {} ({status}) — {} regions, {} chunks, {} blocks",
                summary.folder.display(),
                summary.regions,
                summary.chunks,
                cantera_core::format_count(summary.blocks),
            );
            if let Some(backup) = summary.backup {
                println!("  backup: {}", backup.display());
            }
        } else if let Some(side) = args.split {
            let stem = args
                .input
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("cantera");
            let res = world.save_parts(
                &args.output,
                stem,
                resolved.mc,
                UVec3::new(side, 384, side),
                None,
                &report,
            );
            report.finish();
            let summary = res?;
            println!(
                "✔ {} — {} .litematic parts, {} blocks",
                summary.dir.display(),
                summary.parts.len(),
                cantera_core::format_count(summary.total_blocks),
            );
        }
        return Ok(());
    }

    if args.output.exists() && !args.force {
        bail!(
            "{} already exists (use --force to overwrite it)",
            args.output.display()
        );
    }
    let options = ConvertOptions {
        input: args.input.clone(),
        output: args.output.clone(),
        size,
        up,
        fill,
        interior: args.interior,
        palette,
        block: args.block,
        mc_version: args.mc_version,
        colors: args.colors,
        dither: args.dither,
        slopes: args.slopes,
        glass: args.alpha == AlphaArg::Glass,
    };
    let report = CliReport::new();
    let result = cantera_core::convert(&options, &report);
    report.finish();
    let summary = result.with_context(|| format!("could not convert {}", args.input.display()))?;
    summary::print(&args.output, &summary);
    if let Some(path) = &args.materials {
        cantera_core::materials::write_file(&summary.counts, path)
            .with_context(|| format!("could not write {}", path.display()))?;
        println!("  materials list: {}", path.display());
    }
    Ok(())
}

fn palettes() {
    let about = [
        ("all", "every block in the color table"),
        ("survival", "all, minus blocks you cannot get in survival"),
        ("wool", "the 16 wool colors"),
        ("concrete", "the 16 concrete colors"),
        ("terracotta", "terracotta and its 16 colored variants"),
    ];
    for (name, text) in about {
        println!("{name:<11} {text}");
    }
}

fn palette_show(palette: &str, colors: Option<PathBuf>, mc_version: Option<String>) -> Result<()> {
    let table = match colors {
        Some(path) => BlockTable::load(&path)?,
        None => BlockTable::bundled()?,
    };
    let mc = match mc_version {
        Some(name) => version::find(&name)?,
        None => version::latest(),
    };
    let report = CliReport::new();
    let result = build_palette(&table, &palette_source(palette)?, mc, &report);
    report.finish();
    for block in result?.blocks {
        let [r, g, b] = block.rgb;
        println!("{:<40} #{r:02x}{g:02x}{b:02x}", block.id);
    }
    Ok(())
}

fn colors_build(
    jars: &[PathBuf],
    resource_packs: &[PathBuf],
    output: &Path,
    force: bool,
) -> Result<()> {
    if output.exists() && !force {
        bail!(
            "{} already exists (use --force to overwrite it)",
            output.display()
        );
    }
    let report = CliReport::new();
    let result = cantera_core::colorgen::build_table(jars, resource_packs, &report);
    report.finish();
    let table = result?;
    std::fs::write(output, table.to_json()?)
        .with_context(|| format!("could not write {}", output.display()))?;
    println!(
        "✔ {} — {} blocks from {}",
        output.display(),
        table.blocks.len(),
        table.generated_from.join(", ")
    );
    Ok(())
}

fn blocks_build(jars: &[PathBuf], output: &Path, force: bool) -> Result<()> {
    if output.exists() && !force {
        bail!(
            "{} already exists (use --force to overwrite it)",
            output.display()
        );
    }
    let report = CliReport::new();
    let result = cantera_core::registry::build_registry(jars, &report);
    report.finish();
    let registry = result?;
    std::fs::write(output, registry.to_json()?)
        .with_context(|| format!("could not write {}", output.display()))?;
    println!(
        "✔ {} — {} blocks from {}",
        output.display(),
        registry.blocks.len(),
        registry.generated_from.join(", ")
    );
    Ok(())
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Convert(args) => convert(args),
        Command::Run(args) => run::run(args),
        Command::Palettes => {
            palettes();
            Ok(())
        }
        Command::Palette {
            command:
                PaletteCommand::Show {
                    palette,
                    colors,
                    mc_version,
                },
        } => palette_show(&palette, colors, mc_version),
        Command::Colors {
            command:
                ColorsCommand::Build {
                    jars,
                    resource_packs,
                    output,
                    force,
                },
        } => colors_build(&jars, &resource_packs, &output, force),
        Command::Blocks {
            command:
                BlocksCommand::Build {
                    jars,
                    output,
                    force,
                },
        } => blocks_build(&jars, &output, force),
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(1)
        }
    }
}
