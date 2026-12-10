use assert_cmd::Command;
use predicates::prelude::*;
use std::path::{Path, PathBuf};

fn cantera() -> Command {
    Command::cargo_bin("cantera").unwrap()
}

/// Unit cube as a plain OBJ (no texture), plus a 3-block wool table.
fn fixtures(dir: &Path) -> (PathBuf, PathBuf) {
    let obj = dir.join("cube.obj");
    std::fs::write(
        &obj,
        "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\n\
         f 1 4 3\nf 1 3 2\nf 5 6 7\nf 5 7 8\nf 1 2 6\nf 1 6 5\n\
         f 4 8 7\nf 4 7 3\nf 1 5 8\nf 1 8 4\nf 2 3 7\nf 2 7 6\n",
    )
    .unwrap();
    let table = dir.join("table.json");
    std::fs::write(
        &table,
        r#"{"format":1,"generated_from":["1.20"],"blocks":[
            {"id":"minecraft:white_wool","rgb":[233,236,236],"added":"1.20"},
            {"id":"minecraft:gray_wool","rgb":[62,68,71],"added":"1.20"},
            {"id":"minecraft:black_wool","rgb":[20,21,25],"added":"1.20"}]}"#,
    )
    .unwrap();
    (obj, table)
}

fn convert(dir: &Path) -> Command {
    let (obj, table) = fixtures(dir);
    let mut cmd = cantera();
    cmd.arg("convert")
        .arg(obj)
        .arg("-o")
        .arg(dir.join("cube.schem"))
        .args(["--size", "8", "--colors"])
        .arg(table);
    cmd
}

#[test]
fn convert_ok_prints_summary() {
    let dir = tempfile::tempdir().unwrap();
    convert(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("blocks"))
        .stdout(predicate::str::contains("cube.schem"))
        .stdout(predicate::str::contains("8x8x8"));
    assert!(dir.path().join("cube.schem").exists());
}

#[test]
fn convert_litematic_and_solid() {
    let dir = tempfile::tempdir().unwrap();
    let (obj, table) = fixtures(dir.path());
    cantera()
        .arg("convert")
        .arg(obj)
        .arg("-o")
        .arg(dir.path().join("cube.litematic"))
        .args(["--height", "6", "--fill", "solid", "--colors"])
        .arg(table)
        .assert()
        .success()
        .stdout(predicate::str::contains("216 blocks"));
}

#[test]
fn size_and_height_conflict() {
    let dir = tempfile::tempdir().unwrap();
    convert(dir.path())
        .args(["--height", "10"])
        .assert()
        .code(2);
}

#[test]
fn unknown_version() {
    let dir = tempfile::tempdir().unwrap();
    convert(dir.path())
        .args(["--mc-version", "1.8"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("1.20"));
}

#[test]
fn refuses_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    convert(dir.path()).assert().success();
    convert(dir.path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("already exists"));
    convert(dir.path()).arg("--force").assert().success();
}

#[test]
fn warnings_go_to_stderr() {
    let dir = tempfile::tempdir().unwrap();
    convert(dir.path())
        .args(["--interior", "minecraft:white_wool"])
        .assert()
        .success()
        .stderr(predicate::str::contains("warning:"));
}

#[test]
fn unknown_palette_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    convert(dir.path())
        .args(["--palette", "no-such-palette"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("no-such-palette"));
}

#[test]
fn missing_input_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    cantera()
        .arg("convert")
        .arg(dir.path().join("nope.obj"))
        .arg("-o")
        .arg(dir.path().join("x.schem"))
        .assert()
        .code(1)
        .stderr(predicate::str::contains("error:"));
}

#[test]
fn palettes_lists_presets() {
    let out = cantera().arg("palettes").assert().success();
    let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    for name in ["all", "survival", "wool", "concrete", "terracotta"] {
        assert!(
            stdout.contains(name),
            "{name} missing from:
{stdout}"
        );
    }
}

#[test]
fn palette_show_wool() {
    let dir = tempfile::tempdir().unwrap();
    let (_, table) = fixtures(dir.path());
    cantera()
        .args(["palette", "show", "wool", "--colors"])
        .arg(table)
        .assert()
        .success()
        .stdout(predicate::str::contains("minecraft:white_wool"));
}

#[test]
fn palette_show_respects_version() {
    let dir = tempfile::tempdir().unwrap();
    let (_, table) = fixtures(dir.path());
    cantera()
        .args(["palette", "show", "all", "--mc-version", "1.8", "--colors"])
        .arg(table)
        .assert()
        .code(1);
}
