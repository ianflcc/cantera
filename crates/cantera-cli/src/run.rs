//! `cantera run script.py -o out.litematic`: runs a build script with the
//! user's own Python, which must have the `cantera` package installed.

use anyhow::{bail, Context, Result};
use cantera_core::{version, OutputFormat};
use clap::Args;
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// One way to start Python: a program and the arguments that come before the script's.
struct Interpreter {
    program: PathBuf,
    prefix: Vec<&'static str>,
}

impl Interpreter {
    fn new(program: impl Into<PathBuf>) -> Self {
        Interpreter {
            program: program.into(),
            prefix: Vec::new(),
        }
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.prefix);
        cmd
    }

    fn shown(&self) -> String {
        let mut parts = vec![self.program.display().to_string()];
        parts.extend(self.prefix.iter().map(|s| s.to_string()));
        parts.join(" ")
    }

    /// Why this interpreter cannot run cantera scripts, or `None` when it can.
    fn problem(&self) -> Option<String> {
        let out = self
            .command()
            .args(["-c", "import cantera"])
            .output()
            .map_err(|e| e.to_string());
        match out {
            Err(e) => Some(format!("could not start it ({e})")),
            Ok(o) if o.status.success() => None,
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr);
                Some(
                    err.lines()
                        .last()
                        .unwrap_or("import cantera failed")
                        .to_string(),
                )
            }
        }
    }
}

fn candidates(explicit: Option<PathBuf>) -> (Vec<Interpreter>, bool) {
    if let Some(p) = explicit {
        return (vec![Interpreter::new(p)], true);
    }
    if let Some(p) = std::env::var_os("CANTERA_PYTHON").filter(|p| !p.is_empty()) {
        return (vec![Interpreter::new(PathBuf::from(p))], true);
    }
    let mut list = Vec::new();
    if let Some(venv) = std::env::var_os("VIRTUAL_ENV").map(PathBuf::from) {
        for rel in ["Scripts/python.exe", "bin/python"] {
            if venv.join(rel).is_file() {
                list.push(Interpreter::new(venv.join(rel)));
            }
        }
    }
    list.push(Interpreter::new("python3"));
    list.push(Interpreter::new("python"));
    if cfg!(windows) {
        list.push(Interpreter {
            program: "py".into(),
            prefix: vec!["-3"],
        });
    }
    (list, false)
}

fn find_python(explicit: Option<PathBuf>) -> Result<Interpreter> {
    let (list, fixed) = candidates(explicit);
    let mut tried = Vec::new();
    for interpreter in list {
        match interpreter.problem() {
            None => return Ok(interpreter),
            Some(why) => tried.push(format!("  {}: {why}", interpreter.shown())),
        }
    }
    let hint = if fixed {
        "install the package into it with `pip install cantera-mc`"
    } else {
        "install the package with `pip install cantera-mc`, or point to an interpreter that has it with --python or CANTERA_PYTHON"
    };
    bail!(
        "no Python interpreter can `import cantera`:\n{}\n{hint}",
        tried.join("\n")
    )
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
    let python = find_python(args.python)?;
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
