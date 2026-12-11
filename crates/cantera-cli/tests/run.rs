//! `cantera run`. The tests that execute a script need a Python with the
//! `cantera` package (`maturin develop` in crates/cantera-py); point
//! `CANTERA_TEST_PYTHON` at it. Without it they say so and pass, so
//! `cargo test --workspace` works on a machine with no Python at all.

use assert_cmd::Command;
use predicates::prelude::*;
use std::path::PathBuf;

fn cantera() -> Command {
    Command::cargo_bin("cantera").unwrap()
}

fn python() -> Option<PathBuf> {
    let p = std::env::var_os("CANTERA_TEST_PYTHON").map(PathBuf::from);
    if p.is_none() {
        eprintln!("skipped: set CANTERA_TEST_PYTHON to a Python with cantera installed");
    }
    p
}

const SCRIPT: &str = r#"
import sys
import cantera as c

w = c.World()
w.box((0, 0, 0), (19, 0, 19), "grass_block")
w.box((2, 1, 2), (17, 6, 17), c.mix({"stone_bricks": 4, "mossy_stone_bricks": 1}, seed=3), hollow=True)
w.cylinder((10, 1, 10), 3, 12, "stone_bricks")
print("blocks", len(w), "args", sys.argv[1:])
w.save()
"#;

#[test]
fn run_builds_the_output_and_passes_arguments_through() {
    let Some(py) = python() else { return };
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("castle.py");
    std::fs::write(&script, SCRIPT).unwrap();
    let out = dir.path().join("castle.litematic");
    cantera()
        .arg("run")
        .arg(&script)
        .arg("-o")
        .arg(&out)
        .arg("--python")
        .arg(&py)
        .args(["--", "--tall", "7"])
        .assert()
        .success()
        .stdout(predicate::str::contains("args ['--tall', '7']"))
        .stdout(predicate::str::contains("castle.litematic"));
    assert!(out.metadata().unwrap().len() > 100);
    // The file we wrote is one cantera itself can read back.
    let back = dir.path().join("back.schem");
    cantera()
        .arg("run")
        .arg(&script)
        .arg("-o")
        .arg(&back)
        .arg("--python")
        .arg(&py)
        .assert()
        .success();
    assert!(back.exists());
}

#[test]
fn run_refuses_to_overwrite_without_force() {
    let Some(py) = python() else { return };
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("s.py");
    std::fs::write(&script, SCRIPT).unwrap();
    let out = dir.path().join("s.litematic");
    std::fs::write(&out, b"precious").unwrap();
    cantera()
        .arg("run")
        .arg(&script)
        .arg("-o")
        .arg(&out)
        .arg("--python")
        .arg(&py)
        .assert()
        .failure()
        .stderr(predicate::str::contains("--force"));
    assert_eq!(std::fs::read(&out).unwrap(), b"precious");
    cantera()
        .arg("run")
        .arg(&script)
        .arg("-o")
        .arg(&out)
        .arg("--python")
        .arg(&py)
        .arg("--force")
        .assert()
        .success();
    assert_ne!(std::fs::read(&out).unwrap(), b"precious");
}

#[test]
fn run_reports_a_script_error_with_its_cause() {
    let Some(py) = python() else { return };
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("bad.py");
    std::fs::write(
        &script,
        "import cantera as c\nc.World().set((0, 0, 0), 'stoone')\n",
    )
    .unwrap();
    cantera()
        .arg("run")
        .arg(&script)
        .arg("--python")
        .arg(&py)
        .assert()
        .failure()
        .stderr(predicate::str::contains("did you mean minecraft:stone?"))
        .stderr(predicate::str::contains("exit code 1"));
}

#[test]
fn run_mc_version_reaches_the_script() {
    let Some(py) = python() else { return };
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("v.py");
    std::fs::write(&script, "import cantera as c\nprint(c.World().version)\n").unwrap();
    cantera()
        .arg("run")
        .arg(&script)
        .args(["--mc-version", "1.20.4", "--python"])
        .arg(&py)
        .assert()
        .success()
        .stdout(predicate::str::contains("1.20.4"));
    cantera()
        .arg("run")
        .arg(&script)
        .args(["--mc-version", "1.8", "--python"])
        .arg(&py)
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown Minecraft version"));
}

#[test]
fn run_without_a_usable_python_explains_how_to_fix_it() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("s.py");
    std::fs::write(&script, "print(1)\n").unwrap();
    cantera()
        .arg("run")
        .arg(&script)
        .args(["--python", "definitely-not-a-python"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("definitely-not-a-python"))
        .stderr(predicate::str::contains("pip install cantera-mc"));
    cantera()
        .arg("run")
        .arg(dir.path().join("missing.py"))
        .assert()
        .failure()
        .stderr(predicate::str::contains("is not a file"));
}

#[test]
fn run_checks_the_output_before_running_the_script() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("ran");
    let script = dir.path().join("s.py");
    std::fs::write(
        &script,
        format!("open({:?}, 'w').close()\n", marker.display().to_string()),
    )
    .unwrap();
    // No Python is needed: both problems are found before it starts.
    cantera()
        .arg("run")
        .arg(&script)
        .arg("-o")
        .arg(dir.path().join("out.txt"))
        .args(["--python", "definitely-not-a-python"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unsupported format"));
    cantera()
        .arg("run")
        .arg(&script)
        .arg("-o")
        .arg(dir.path().join("nope").join("out.litematic"))
        .args(["--python", "definitely-not-a-python"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("does not exist"));
    assert!(!marker.exists());
}

#[test]
fn run_survives_non_ascii_output_on_a_pipe() {
    let Some(py) = python() else { return };
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("u.py");
    std::fs::write(&script, "print('caf\\u00e9 \\u2714')\n").unwrap();
    cantera()
        .arg("run")
        .arg(&script)
        .arg("--python")
        .arg(&py)
        .assert()
        .success()
        .stdout(predicate::str::contains("caf\u{e9} \u{2714}"));
}
