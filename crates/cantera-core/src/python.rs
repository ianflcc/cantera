//! Finds a Python interpreter that can `import cantera`, for `cantera run`
//! and the GUI.

use std::path::PathBuf;
use std::process::Command;

/// One way to start Python: a program and the arguments that come before the script's.
pub struct Interpreter {
    pub program: PathBuf,
    pub prefix: Vec<&'static str>,
}

impl Interpreter {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Interpreter {
            program: program.into(),
            prefix: Vec::new(),
        }
    }

    pub fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.prefix);
        cmd
    }

    pub fn shown(&self) -> String {
        let mut parts = vec![self.program.display().to_string()];
        parts.extend(self.prefix.iter().map(|s| s.to_string()));
        parts.join(" ")
    }

    /// Why this interpreter cannot run cantera scripts, or `None` when it can.
    pub fn problem(&self) -> Option<String> {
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

/// The interpreters to try, in order, and whether the user chose them
/// (`explicit` or `CANTERA_PYTHON`) rather than the usual search.
pub fn candidates(explicit: Option<PathBuf>) -> (Vec<Interpreter>, bool) {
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

/// The first candidate that can `import cantera`, or a message listing why
/// each one could not and how to fix it.
pub fn find_python(explicit: Option<PathBuf>) -> Result<Interpreter, String> {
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
    Err(format!(
        "no Python interpreter can `import cantera`:\n{}\n{hint}",
        tried.join("\n")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_missing_interpreter_explains() {
        let err = match find_python(Some("no-existe-python-xyz".into())) {
            Ok(_) => panic!("a missing interpreter was accepted"),
            Err(e) => e,
        };
        assert!(
            err.contains("no Python interpreter can `import cantera`"),
            "{err}"
        );
        assert!(err.contains("pip install cantera-mc"), "{err}");
        assert!(err.contains("no-existe-python-xyz"), "{err}");
    }
}
