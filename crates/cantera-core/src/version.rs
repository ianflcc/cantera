use crate::error::{CanteraError, Result};

/// A supported Minecraft Java release.
#[derive(Debug, PartialEq, Eq)]
pub struct McVersion {
    pub name: &'static str,
    pub data_version: i32,
}

const fn v(name: &'static str, data_version: i32) -> McVersion {
    McVersion { name, data_version }
}

/// Ascending by `data_version`. A new Minecraft release is one new line here
/// plus a regenerated `crates/cantera-core/data/blocks.json`.
pub const VERSIONS: &[McVersion] = &[
    v("1.20", 3463),
    v("1.20.1", 3465),
    v("1.20.2", 3578),
    v("1.20.3", 3698),
    v("1.20.4", 3700),
    v("1.20.5", 3837),
    v("1.20.6", 3839),
    v("1.21", 3953),
    v("1.21.1", 3955),
    v("1.21.2", 4080),
    v("1.21.3", 4082),
    v("1.21.4", 4189),
    v("1.21.5", 4325),
    v("1.21.6", 4435),
    v("1.21.7", 4438),
    v("1.21.8", 4440),
    v("1.21.9", 4554),
    v("1.21.10", 4556),
    v("1.21.11", 4671),
    v("26.2", 4903),
];

pub fn find(name: &str) -> Result<&'static McVersion> {
    VERSIONS
        .iter()
        .find(|v| v.name == name)
        .ok_or_else(|| CanteraError::UnknownVersion {
            given: name.to_string(),
            known: VERSIONS.iter().map(|v| v.name.to_string()).collect(),
        })
}

pub fn latest() -> &'static McVersion {
    VERSIONS.last().expect("VERSIONS is not empty")
}

/// The version to target for a game with this world data version: the
/// newest known one that is not newer than the game. `None` for games older
/// than every known version.
pub fn for_data_version(data_version: i64) -> Option<&'static McVersion> {
    VERSIONS
        .iter()
        .rev()
        .find(|v| i64::from(v.data_version) <= data_version)
}

/// Litematica `(Version, SubVersion)` for a world data version.
pub fn litematic_version(data_version: i32) -> (i32, i32) {
    if data_version >= 3837 {
        (7, 1)
    } else {
        (6, 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_known() {
        let v = find("1.20.4").unwrap();
        assert_eq!((v.name, v.data_version), ("1.20.4", 3700));
    }

    #[test]
    fn find_unknown_lists_known() {
        match find("1.8") {
            Err(CanteraError::UnknownVersion { given, known }) => {
                assert_eq!(given, "1.8");
                assert!(known.iter().any(|k| k == "1.20"));
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn versions_ascend_and_latest_is_last() {
        assert!(VERSIONS
            .windows(2)
            .all(|w| w[0].data_version < w[1].data_version));
        assert_eq!(latest().name, VERSIONS.last().unwrap().name);
        assert_eq!(VERSIONS[0].name, "1.20");
    }

    /// `world_version` read from the real client jars (version.json).
    #[test]
    fn data_versions_match_real_jars() {
        for (name, world_version) in [
            ("1.20", 3463),
            ("1.21.9", 4554),
            ("1.21.10", 4556),
            ("1.21.11", 4671),
            ("26.2", 4903),
        ] {
            assert_eq!(find(name).unwrap().data_version, world_version, "{name}");
        }
    }

    #[test]
    fn for_data_version_picks_newest_not_newer() {
        assert_eq!(for_data_version(4671).unwrap().name, "1.21.11");
        assert_eq!(for_data_version(4700).unwrap().name, "1.21.11");
        assert_eq!(for_data_version(99_999).unwrap().name, latest().name);
        assert_eq!(for_data_version(3463).unwrap().name, "1.20");
        assert!(for_data_version(3000).is_none());
    }

    #[test]
    fn litematic_version_changes_at_1_20_5() {
        assert_eq!(
            litematic_version(find("1.20.4").unwrap().data_version),
            (6, 1)
        );
        assert_eq!(
            litematic_version(find("1.20.5").unwrap().data_version),
            (7, 1)
        );
        assert_eq!(litematic_version(latest().data_version), (7, 1));
    }
}
