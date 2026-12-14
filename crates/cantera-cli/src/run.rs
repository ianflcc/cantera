//! `cantera run script.py -o out.litematic`: runs a build script with the
//! user's own Python, which must have the `cantera` package installed.

use anyhow::{bail, Context, Result};
use cantera_core::{python::find_python, version, OutputFormat};
use clap::Args;
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct RunArgs {
    /// Python script that builds something with `import cantera`
    script: PathBuf,
    /// File the script's bare `w.save()` writes (.litematic or .schem),
    /// or folder when using --world / --split
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Make bare `w.save()` write directly into a Minecraft Java 1.18+ world folder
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
    /// Make bare `w.save()` write split .litematic parts of at most N×384×N blocks
    #[arg(long, value_name = "SIZE")]
    split: Option<u32>,
    /// Default Minecraft version for `cantera.World()` in the script
    #[arg(long = "mc-version")]
    mc_version: Option<String>,
    /// Python interpreter to use [default: $CANTERA_PYTHON, the active
    /// virtualenv, then python3 / python / py]
    #[arg(long)]
    python: Option<PathBuf>,
    /// Also write the materials list of what the script saves to a .csv, .md or .txt file
    #[arg(long, value_name = "FILE")]
    materials: Option<PathBuf>,
    /// Overwrite the output file if it exists
    #[arg(long)]
    force: bool,
    /// Arguments passed on to the script (put them after `--`)
    #[arg(last = true)]
    args: Vec<String>,
}

pub fn run(args: RunArgs) -> Result<()> {
    if !args.script.is_file() {
        bail!("{} is not a file", args.script.display());
    }
    let folder_mode = args.world || args.split.is_some();
    if folder_mode && args.output.is_none() {
        bail!("--world and --split require -o/--output <folder>");
    }
    if let Some(out) = &args.output {
        if folder_mode {
            if out.is_file() {
                bail!(
                    "{} is a file; --world and --split expect a folder path",
                    out.display()
                );
            }
        } else {
            // Fail now, not after a script that may run for minutes.
            OutputFormat::from_path(out).map_err(|e| anyhow::anyhow!("{}: {e}", out.display()))?;
            if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
                if !dir.is_dir() {
                    bail!(
                        "{}: the folder {} does not exist",
                        out.display(),
                        dir.display()
                    );
                }
            }
            if out.exists() && !args.force {
                bail!(
                    "{} already exists (use --force to overwrite it)",
                    out.display()
                );
            }
        }
    }
    if let Some(v) = &args.mc_version {
        version::find(v)?;
    }
    if let Some(m) = &args.materials {
        // Fail now, not after a long script.
        cantera_core::materials::MaterialsFormat::from_path(m)?;
    }
    let python = find_python(args.python).map_err(anyhow::Error::msg)?;
    let mut cmd = python.command();
    cmd.args(["-m", "cantera._run"])
        .arg(&args.script)
        .args(&args.args);
    if let Some(out) = &args.output {
        let abs = std::path::absolute(out).unwrap_or_else(|_| out.clone());
        cmd.env("CANTERA_OUTPUT", abs);
    } else {
        cmd.env_remove("CANTERA_OUTPUT");
    }
    if args.world {
        cmd.env("CANTERA_OUTPUT_FORMAT", "world");
        cmd.env("CANTERA_Y_OFFSET", args.y_offset.to_string());
        cmd.env("CANTERA_BIOME", &args.biome);
        if args.no_backup {
            cmd.env("CANTERA_NO_BACKUP", "1");
        } else {
            cmd.env_remove("CANTERA_NO_BACKUP");
        }
        if let Some(n) = &args.level_name {
            cmd.env("CANTERA_LEVEL_NAME", n);
        } else {
            cmd.env_remove("CANTERA_LEVEL_NAME");
        }
    } else if let Some(side) = args.split {
        cmd.env("CANTERA_OUTPUT_FORMAT", "parts");
        cmd.env("CANTERA_SPLIT_SIZE", side.to_string());
    } else {
        cmd.env_remove("CANTERA_OUTPUT_FORMAT");
    }
    if let Some(v) = &args.mc_version {
        cmd.env("CANTERA_MC_VERSION", v);
    }
    if let Some(m) = &args.materials {
        let abs = std::path::absolute(m).unwrap_or_else(|_| m.clone());
        cmd.env("CANTERA_MATERIALS", abs);
    } else {
        cmd.env_remove("CANTERA_MATERIALS");
    }
    cmd.env("PYTHONUNBUFFERED", "1");
    // A script that prints a non-ASCII character must not die on a Windows
    // code page when its output goes to a pipe.
    if std::env::var_os("PYTHONIOENCODING").is_none() {
        cmd.env("PYTHONIOENCODING", "utf-8");
    }
    let status = cmd
        .status()
        .with_context(|| format!("could not start {}", python.shown()))?;
    if !status.success() {
        bail!(
            "{} failed ({})",
            args.script.display(),
            status
                .code()
                .map_or("killed by a signal".to_string(), |c| format!(
                    "exit code {c}"
                ))
        );
    }
    if let Some(out) = &args.output {
        if out.is_dir() {
            println!("✔ {}", out.display());
        } else {
            println!("✔ {} ({})", out.display(), size_of(out));
        }
    }
    Ok(())
}

fn size_of(path: &Path) -> String {
    match std::fs::metadata(path) {
        Ok(m) if m.len() >= 1 << 20 => format!("{:.1} MiB", m.len() as f64 / (1 << 20) as f64),
        Ok(m) => format!("{:.1} KiB", m.len() as f64 / 1024.0),
        Err(_) => "size unknown".into(),
    }
}
