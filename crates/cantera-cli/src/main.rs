mod report;
mod run;
mod summary;

use anyhow::{bail, Context, Result};
use cantera_core::{
    build_palette, version, BlockTable, ConvertOptions, FillMode, PaletteSource, SizeSpec, Up,
    PRESETS,
};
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
    /// Output file; the extension picks the format (.schem or .litematic)
    #[arg(short, long)]
    output: PathBuf,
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
    if args.output.exists() && !args.force {
        bail!(
            "{} already exists (use --force to overwrite it)",
            args.output.display()
        );
    }
    let size = match (args.size, args.height, args.scale) {
        (Some(n), _, _) => SizeSpec::Size(n),
        (_, Some(n), _) => SizeSpec::Height(n),
        (_, _, Some(s)) => SizeSpec::Scale(s),
        _ => SizeSpec::Size(64),
    };
    let options = ConvertOptions {
        input: args.input.clone(),
        output: args.output.clone(),
        size,
        up: args.up.map(|u| match u {
            UpArg::Y => Up::Y,
            UpArg::Z => Up::Z,
        }),
        fill: match args.fill {
            FillArg::Hollow => FillMode::Hollow,
            FillArg::Solid => FillMode::Solid,
        },
        interior: args.interior,
        palette: palette_source(&args.palette)?,
        block: args.block,
        mc_version: args.mc_version,
        colors: args.colors,
    };
    let report = CliReport::new();
    let result = cantera_core::convert(&options, &report);
    report.finish();
    let summary = result.with_context(|| format!("could not convert {}", args.input.display()))?;
    summary::print(&args.output, &summary);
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
