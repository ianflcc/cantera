//! What the app remembers between runs, and where Minecraft's jars are.

use cantera_core::{GridParams, ModelParams};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const STORAGE_KEY: &str = "cantera-settings";
/// A jar is usable for textures when it has the game's block assets.
const PROBE: &str = "assets/minecraft/blockstates/stone.json";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Client jars for textures (and for "Generate from my jars…").
    pub jars: Vec<PathBuf>,
    /// Resource packs; later ones win.
    pub packs: Vec<PathBuf>,
    pub colors: Option<PathBuf>,
    pub last_dir: Option<PathBuf>,
    pub model: ModelParams,
    pub grid: GridParams,
    pub first_run_done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JarCandidate {
    pub path: PathBuf,
    pub usable: bool,
}

/// Existing Minecraft folders: Windows (`%APPDATA%`), macOS and Linux.
pub fn minecraft_dirs(appdata: Option<&Path>, home: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let candidates = [
        appdata.map(|a| a.join(".minecraft")),
        home.map(|h| h.join("Library/Application Support/minecraft")),
        home.map(|h| h.join(".minecraft")),
    ];
    for dir in candidates.into_iter().flatten() {
        if dir.is_dir() && !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

/// The current user's Minecraft folders.
pub fn default_minecraft_dirs() -> Vec<PathBuf> {
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    minecraft_dirs(appdata.as_deref(), home.as_deref())
}

fn has_assets(jar: &Path) -> bool {
    let Ok(file) = std::fs::File::open(jar) else {
        return false;
    };
    let Ok(mut zip) = zip::ZipArchive::new(file) else {
        return false;
    };
    let found = zip.by_name(PROBE).is_ok();
    found
}

/// `versions/<v>/<v>.jar` under a Minecraft folder, newest name first.
pub fn find_jars(mc_dir: &Path) -> Vec<JarCandidate> {
    let Ok(entries) = std::fs::read_dir(mc_dir.join("versions")) else {
        return Vec::new();
    };
    let mut out: Vec<JarCandidate> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let jar = e.path().join(format!("{}.jar", name.to_string_lossy()));
            jar.is_file().then(|| JarCandidate {
                usable: has_assets(&jar),
                path: jar,
            })
        })
        .collect();
    out.sort_by(|a, b| b.path.cmp(&a.path));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::fake_jar;
    use std::fs;

    #[test]
    fn detects_existing_minecraft_dirs_only() {
        let appdata = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        assert!(minecraft_dirs(Some(appdata.path()), Some(home.path())).is_empty());
        fs::create_dir(appdata.path().join(".minecraft")).unwrap();
        fs::create_dir(home.path().join(".minecraft")).unwrap();
        assert_eq!(
            minecraft_dirs(Some(appdata.path()), Some(home.path())),
            [
                appdata.path().join(".minecraft"),
                home.path().join(".minecraft")
            ]
        );
        assert_eq!(
            minecraft_dirs(None, Some(home.path())),
            [home.path().join(".minecraft")]
        );
    }

    #[test]
    fn finds_version_jars() {
        let mc = tempfile::tempdir().unwrap();
        let versions = mc.path().join("versions");
        for v in ["1.20.1", "1.21.4"] {
            fs::create_dir_all(versions.join(v)).unwrap();
            let jar = fake_jar(&versions.join(v));
            fs::rename(jar, versions.join(v).join(format!("{v}.jar"))).unwrap();
        }
        fs::create_dir_all(versions.join("broken")).unwrap();
        fs::write(versions.join("stray.txt"), "x").unwrap();
        let found = find_jars(mc.path());
        let paths: Vec<_> = found.iter().map(|c| c.path.clone()).collect();
        assert_eq!(
            paths,
            [
                versions.join("1.21.4").join("1.21.4.jar"),
                versions.join("1.20.1").join("1.20.1.jar")
            ]
        );
        assert!(found.iter().all(|c| c.usable));
        assert!(find_jars(&mc.path().join("missing")).is_empty());
    }

    #[test]
    fn marks_jars_without_assets_unusable() {
        let mc = tempfile::tempdir().unwrap();
        let dir = mc.path().join("versions").join("fabric");
        fs::create_dir_all(&dir).unwrap();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("version.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zip, b"{}").unwrap();
        fs::write(dir.join("fabric.jar"), zip.finish().unwrap().into_inner()).unwrap();
        let found = find_jars(mc.path());
        assert_eq!(found.len(), 1);
        assert!(!found[0].usable);
    }

    #[test]
    fn settings_roundtrip_json() {
        let mut s = Settings {
            jars: vec!["a.jar".into()],
            packs: vec!["p.zip".into()],
            first_run_done: true,
            ..Settings::default()
        };
        s.grid.fill = cantera_core::FillMode::Solid;
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }
}
