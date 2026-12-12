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
    /// File the script's bare `w.save()` writes (.litematic or .schem)
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Default Minecraft version for `cantera.World()` in the script
    #[arg(long = "mc-version")]
    mc_version: Option<String>,
    /// Python interpreter to use [default: $CANTERA_PYTHON, the active
    /// virtualenv, then python3 / python / py]
    #[arg(long)]
    python: Option<PathBuf>,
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
    if let Some(out) = &args.output {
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
    if let Some(v) = &args.mc_version {
        version::find(v)?;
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
    if let Some(v) = &args.mc_version {
        cmd.env("CANTERA_MC_VERSION", v);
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
        println!("✔ {} ({})", out.display(), size_of(out));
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
