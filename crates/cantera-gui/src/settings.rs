//! What the app remembers between runs, and where Minecraft's jars are.

use crate::i18n::Locale;
use cantera_core::textures::jar_version;
use cantera_core::version::{self, McVersion};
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
    /// Optional explicit Python interpreter for running cantera scripts.
    pub python: Option<PathBuf>,
    /// UI language (`En` or `Es`).
    pub locale: Locale,
}

/// Remembers what was last written, so settings are saved as soon as they
/// change (not only on a clean exit).
#[derive(Default)]
pub struct Autosave {
    last: Option<Settings>,
}

impl Autosave {
    /// `true` when `now` differs from what was last saved; it then counts as
    /// saved.
    pub fn changed(&mut self, now: &Settings) -> bool {
        if self.last.as_ref() == Some(now) {
            return false;
        }
        self.last = Some(now.clone());
        true
    }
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

/// The version folder of the launcher profile used most recently, from
/// `launcher_profiles.json` (`lastVersionId` of the newest `lastUsed`).
pub fn last_played(mc_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(mc_dir.join("launcher_profiles.json")).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    json.get("profiles")?
        .as_object()?
        .values()
        .filter_map(|p| {
            // Timestamps come in several ISO forms; the first 19 characters
            // (date and time) compare correctly as text.
            let used = p.get("lastUsed")?.as_str()?;
            let id = p.get("lastVersionId")?.as_str()?;
            let used: String = used.chars().take(19).collect();
            mc_dir
                .join("versions")
                .join(id)
                .is_dir()
                .then(|| (used, id.to_string()))
        })
        .max()
        .map(|(_, id)| id)
}

/// Jars of `mc_dir` with the last played version first (then newest name
/// first, as [`find_jars`]).
pub fn find_jars_last_played_first(mc_dir: &Path) -> Vec<JarCandidate> {
    let mut jars = find_jars(mc_dir);
    if let Some(id) = last_played(mc_dir) {
        let jar = mc_dir.join("versions").join(&id).join(format!("{id}.jar"));
        if let Some(i) = jars.iter().position(|c| c.path == jar) {
            let c = jars.remove(i);
            jars.insert(0, c);
        }
    }
    jars
}

/// The version to export for by default: the first configured jar's game
/// version (see [`version::for_data_version`]). `None` without a readable
/// jar, or for a game older than every known version.
pub fn game_version(jars: &[PathBuf]) -> Option<&'static McVersion> {
    let (_, world) = jar_version(jars.first()?).ok()?;
    version::for_data_version(world)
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
    fn last_played_profile_jar_comes_first() {
        let mc = tempfile::tempdir().unwrap();
        let versions = mc.path().join("versions");
        for v in ["1.20.1", "1.21.4", "fabric-1.21.11"] {
            fs::create_dir_all(versions.join(v)).unwrap();
            let jar = fake_jar(&versions.join(v));
            fs::rename(jar, versions.join(v).join(format!("{v}.jar"))).unwrap();
        }
        assert_eq!(last_played(mc.path()), None, "no profiles file");
        fs::write(
            mc.path().join("launcher_profiles.json"),
            r#"{"profiles":{
                "a":{"lastUsed":"2026-11-27T12:53:51-0600","lastVersionId":"1.21.4"},
                "b":{"lastUsed":"2026-12-11T03:38:12.165Z","lastVersionId":"1.20.1"},
                "c":{"lastUsed":"2027-01-01T00:00:00.000Z","lastVersionId":"gone"},
                "d":{"lastUsed":"1970-01-02T00:00:00.000Z","lastVersionId":"latest-release"}}}"#,
        )
        .unwrap();
        assert_eq!(last_played(mc.path()).as_deref(), Some("1.20.1"));
        let order: Vec<_> = find_jars_last_played_first(mc.path())
            .into_iter()
            .map(|c| c.path)
            .collect();
        assert_eq!(
            order,
            [
                versions.join("1.20.1").join("1.20.1.jar"),
                versions.join("fabric-1.21.11").join("fabric-1.21.11.jar"),
                versions.join("1.21.4").join("1.21.4.jar"),
            ]
        );
    }

    #[test]
    fn game_version_comes_from_the_first_jar() {
        let dir = tempfile::tempdir().unwrap();
        let jar = fake_jar(dir.path());
        assert_eq!(
            game_version(std::slice::from_ref(&jar)).unwrap().name,
            "1.21.4"
        );
        assert!(game_version(&[]).is_none());
        assert!(game_version(&[dir.path().join("nope.jar"), jar]).is_none());
    }

    #[test]
    fn autosave_reports_each_change_once() {
        let mut a = Autosave::default();
        let mut s = Settings::default();
        assert!(a.changed(&s), "first look saves");
        assert!(!a.changed(&s));
        s.first_run_done = true;
        assert!(a.changed(&s));
        assert!(!a.changed(&s));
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
