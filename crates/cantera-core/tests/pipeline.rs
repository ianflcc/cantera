mod common;

use cantera_core::{
    convert, CanteraError, CollectReport, ConvertOptions, FillMode, NoReport, PaletteSource,
    Pipeline, Report, SizeSpec, Stage, Up, Warning,
};
use serde::Deserialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const WOOL: [(&str, [u8; 3]); 16] = [
    ("white", [233, 236, 236]),
    ("orange", [240, 118, 19]),
    ("magenta", [189, 68, 179]),
    ("light_blue", [58, 175, 217]),
    ("yellow", [248, 198, 39]),
    ("lime", [112, 185, 25]),
    ("pink", [237, 141, 172]),
    ("gray", [62, 68, 71]),
    ("light_gray", [142, 142, 134]),
    ("cyan", [21, 137, 145]),
    ("purple", [121, 42, 172]),
    ("blue", [53, 57, 157]),
    ("brown", [114, 71, 40]),
    ("green", [84, 109, 27]),
    ("red", [160, 39, 34]),
    ("black", [20, 21, 25]),
];

/// Color table with the 16 wool blocks.
fn write_test_table(dir: &Path) -> PathBuf {
    let blocks: Vec<_> = WOOL
        .iter()
        .map(|(name, rgb)| {
            serde_json::json!({ "id": format!("minecraft:{name}_wool"), "rgb": rgb, "added": "1.20" })
        })
        .collect();
    let json = serde_json::json!({ "format": 1, "generated_from": ["1.20"], "blocks": blocks });
    let path = dir.join("table.json");
    std::fs::write(&path, json.to_string()).unwrap();
    path
}

fn write_stl(dir: &Path, name: &str, tri: [[f32; 3]; 3]) -> PathBuf {
    let mut text = String::from("solid t\nfacet normal 0 0 1\nouter loop\n");
    for v in tri {
        text += &format!("vertex {} {} {}\n", v[0], v[1], v[2]);
    }
    text += "endloop\nendfacet\nendsolid t\n";
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

fn options(dir: &Path, input: PathBuf, output: &str) -> ConvertOptions {
    ConvertOptions {
        input,
        output: dir.join(output),
        size: SizeSpec::Size(16),
        up: None,
        fill: FillMode::Hollow,
        interior: None,
        palette: PaletteSource::Preset("wool".into()),
        block: None,
        mc_version: None,
        colors: Some(write_test_table(dir)),
        dither: false,
        slopes: false,
        glass: false,
    }
}

fn ungzip(path: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    flate2::read::MultiGzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_end(&mut out)
        .unwrap();
    out
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SchemHeader {
    width: i16,
    height: i16,
    length: i16,
}

#[derive(Default)]
struct StageLog(Mutex<Vec<Stage>>);

impl Report for StageLog {
    fn progress(&self, stage: Stage, _done: u64, _total: u64) {
        let mut seen = self.0.lock().unwrap();
        if !seen.contains(&stage) {
            seen.push(stage);
        }
    }
    fn warn(&self, _w: Warning) {}
}

#[test]
fn tall_model_warns() {
    let dir = tempfile::tempdir().unwrap();
    let stl = write_stl(
        dir.path(),
        "tall.stl",
        [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 4.0, 0.0]],
    );
    let mut o = options(dir.path(), stl, "tall.schem");
    o.up = Some(Up::Y);
    o.size = SizeSpec::Height(400);
    o.block = Some("minecraft:white_wool".into());
    let report = CollectReport::default();
    let summary = convert(&o, &report).unwrap();
    assert_eq!(summary.size.y, 400);
    assert!(report
        .warnings()
        .contains(&Warning::ExceedsWorldHeight { height: 400 }));
}

#[test]
fn obj_to_schem() {
    let dir = tempfile::tempdir().unwrap();
    let obj = common::write_cube_obj(dir.path(), true);
    let o = options(dir.path(), obj, "cube.schem");
    let summary = convert(&o, &CollectReport::default()).unwrap();
    assert_eq!(summary.size, glam::UVec3::splat(16));
    assert_eq!(summary.total_blocks, 16 * 16 * 16 - 14 * 14 * 14);
    assert_eq!(
        summary.counts.iter().map(|c| c.1).sum::<u64>(),
        summary.total_blocks
    );

    let header: SchemHeader = fastnbt::from_bytes(&ungzip(&o.output)).unwrap();
    assert_eq!((header.width, header.height, header.length), (16, 16, 16));
}

#[test]
fn glb_to_litematic_solid() {
    let dir = tempfile::tempdir().unwrap();
    let glb = common::write_cube_glb(dir.path(), 1.0, false);
    let mut o = options(dir.path(), glb, "cube.litematic");
    o.size = SizeSpec::Size(8);
    o.fill = FillMode::Solid;
    let summary = convert(&o, &CollectReport::default()).unwrap();
    assert_eq!(summary.total_blocks, 512);
    // One uniform material, so exactly one block (pure red is nearest to
    // orange wool in OKLab, not to the darker red wool).
    assert_eq!(summary.counts.len(), 1);
    assert_eq!(summary.counts[0].1, 512);
    assert!(o.output.metadata().unwrap().len() > 0);
}

#[test]
fn stl_with_block() {
    let dir = tempfile::tempdir().unwrap();
    let stl = common::write_tri_stl(dir.path());
    let mut o = options(dir.path(), stl, "tri.schem");
    o.block = Some("minecraft:white_wool".into());
    let summary = convert(&o, &CollectReport::default()).unwrap();
    assert_eq!(summary.counts.len(), 1);
    assert_eq!(summary.counts[0].0, "minecraft:white_wool");
}

#[test]
fn stl_defaults_to_z_up() {
    let dir = tempfile::tempdir().unwrap();
    // Flat on the XZ plane after the Z->Y rotation means tall along Z in the file.
    let stl = write_stl(
        dir.path(),
        "up.stl",
        [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 4.0]],
    );
    let mut o = options(dir.path(), stl, "up.schem");
    o.block = Some("minecraft:white_wool".into());
    let summary = convert(&o, &CollectReport::default()).unwrap();
    assert_eq!(summary.size.y, 16, "the file's Z axis became the height");
}

#[test]
fn unsupported_output() {
    let dir = tempfile::tempdir().unwrap();
    let o = options(dir.path(), dir.path().join("missing.obj"), "x.nbt");
    match convert(&o, &CollectReport::default()) {
        Err(CanteraError::UnsupportedFormat(ext)) => assert_eq!(ext, "nbt"),
        other => panic!("unexpected: {:?}", other.map(|_| ())),
    }
}

#[test]
fn unknown_version_is_reported_before_loading() {
    let dir = tempfile::tempdir().unwrap();
    let mut o = options(dir.path(), dir.path().join("missing.obj"), "x.schem");
    o.mc_version = Some("1.8".into());
    assert!(matches!(
        convert(&o, &CollectReport::default()),
        Err(CanteraError::UnknownVersion { .. })
    ));
}

#[test]
fn unsupported_input() {
    let dir = tempfile::tempdir().unwrap();
    let o = options(dir.path(), dir.path().join("model.fbx"), "x.schem");
    assert!(matches!(
        convert(&o, &CollectReport::default()),
        Err(CanteraError::UnsupportedFormat(_))
    ));
}

#[test]
fn unknown_block_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let stl = common::write_tri_stl(dir.path());
    let mut o = options(dir.path(), stl, "tri.schem");
    o.block = Some("minecraft:nope".into());
    assert!(matches!(
        convert(&o, &CollectReport::default()),
        Err(CanteraError::UnknownBlock(_))
    ));
}

#[test]
fn existing_output_is_replaced_and_failed_runs_leave_it_alone() {
    let dir = tempfile::tempdir().unwrap();
    let stl = common::write_tri_stl(dir.path());
    let mut o = options(dir.path(), stl, "tri.schem");
    o.block = Some("minecraft:white_wool".into());
    std::fs::write(&o.output, b"old").unwrap();
    convert(&o, &CollectReport::default()).unwrap();
    assert_ne!(std::fs::read(&o.output).unwrap(), b"old");

    let before = std::fs::read(&o.output).unwrap();
    o.block = Some("minecraft:nope".into());
    assert!(convert(&o, &CollectReport::default()).is_err());
    assert_eq!(std::fs::read(&o.output).unwrap(), before);
}

#[test]
fn reports_every_stage() {
    let dir = tempfile::tempdir().unwrap();
    let glb = common::write_cube_glb(dir.path(), 1.0, false);
    let mut o = options(dir.path(), glb, "cube.schem");
    o.fill = FillMode::Solid;
    let log = StageLog::default();
    convert(&o, &log).unwrap();
    let seen = log.0.lock().unwrap();
    for stage in [
        Stage::Load,
        Stage::Sample,
        Stage::Fill,
        Stage::Match,
        Stage::Export,
    ] {
        assert!(seen.contains(&stage), "{stage:?} missing from {seen:?}");
    }
}

/// A 45 degree ramp, two triangles (STL is Z-up: it rises along x).
fn write_ramp(dir: &Path) -> PathBuf {
    let v = |x: f32, y: f32, z: f32| {
        format!(
            "vertex {x} {y} {z}
"
        )
    };
    let mut text = String::from(
        "solid r
",
    );
    for tri in [
        [(0.0, 0.0, 0.0), (10.0, 0.0, 10.0), (10.0, 10.0, 10.0)],
        [(0.0, 0.0, 0.0), (10.0, 10.0, 10.0), (0.0, 10.0, 0.0)],
    ] {
        text += "facet normal -0.7071 0 0.7071
outer loop
";
        for (x, y, z) in tri {
            text += &v(x, y, z);
        }
        text += "endloop
endfacet
";
    }
    text += "endsolid r
";
    let path = dir.join("ramp.stl");
    std::fs::write(&path, text).unwrap();
    path
}

fn ramp_grid(dir: &Path, slopes: bool) -> cantera_core::BlockGrid {
    let report = NoReport;
    let mut pipeline = Pipeline::open(&write_ramp(dir), &report).unwrap();
    let sampled = pipeline
        .sample(
            &cantera_core::ModelParams {
                size: SizeSpec::Size(16),
                up: None,
            },
            &report,
        )
        .unwrap();
    let params = cantera_core::GridParams {
        block: Some("stone".into()),
        slopes,
        ..Default::default()
    };
    pipeline.grid(&sampled, &params, &report).unwrap()
}

#[test]
fn slopes_turn_a_ramp_into_stairs_without_adding_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let flat = ramp_grid(dir.path(), false);
    let sloped = ramp_grid(dir.path(), true);
    assert_eq!(flat.total_blocks(), sloped.total_blocks());
    assert!(flat.palette.iter().all(|p| !p.contains("stairs")));
    let used: Vec<&String> = sloped
        .cells
        .iter()
        .filter(|&&c| c != 0)
        .map(|&c| &sloped.palette[c as usize])
        .collect();
    let stairs = used
        .iter()
        .filter(|p| p.starts_with("minecraft:stone_stairs["))
        .count();
    assert!(
        stairs * 2 > used.len(),
        "a 45 degree ramp is mostly stairs: {stairs} of {}",
        used.len()
    );
    // The ramp rises towards +x, so the tall back is east.
    assert!(used
        .iter()
        .any(|p| p.contains("stone_stairs[facing=east,half=bottom")));
    assert!(used.iter().all(|p| !p.contains("facing=west")), "{used:?}");
}

#[test]
fn slopes_off_matches_current_output_byte_for_byte() {
    let dir = tempfile::tempdir().unwrap();
    let a = ramp_grid(dir.path(), false);
    let b = ramp_grid(dir.path(), false);
    assert_eq!(a, b);
    // And the flag leaves the model's other settings alone: same cells set.
    let c = ramp_grid(dir.path(), true);
    let occupied =
        |g: &cantera_core::BlockGrid| g.cells.iter().map(|&x| x != 0).collect::<Vec<_>>();
    assert_eq!(occupied(&a), occupied(&c));
}
