use cantera_world::{
    BlockId, Cuboid, EditEntry, EditKind, EditedWorld, EditsFile, IBox, IVec3, Pattern, World,
};
use std::sync::Arc;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next() % (hi - lo + 1) as u64) as i32
    }
}

fn block(name: &str) -> BlockId {
    BlockId::parse(name).unwrap()
}

fn base() -> Arc<World> {
    let mut w = World::new();
    w.fill(
        &Cuboid(IBox::new(IVec3::new(-20, 0, -20), IVec3::new(20, 3, 20))),
        &Pattern::Block(block("stone")),
    );
    Arc::new(w)
}

fn area() -> IBox {
    IBox::new(IVec3::new(-24, -2, -24), IVec3::new(24, 12, 24))
}

fn cells(b: IBox) -> impl Iterator<Item = IVec3> {
    (b.min.y..=b.max.y).flat_map(move |y| {
        (b.min.z..=b.max.z).flat_map(move |z| (b.min.x..=b.max.x).map(move |x| IVec3::new(x, y, z)))
    })
}

#[test]
fn roundtrip_same_layer() {
    let palette = [
        block("air"),
        block("stone"),
        block("oak_planks"),
        block("glass"),
        block("oak_stairs[facing=east,half=bottom]"),
    ];
    let mut w = EditedWorld::new(base());
    let mut rng = Rng(0xC0FFEE);
    for _ in 0..40 {
        let b = palette[rng.next() as usize % palette.len()];
        if rng.next().is_multiple_of(3) {
            let lo = IVec3::new(rng.range(-22, 18), rng.range(-1, 8), rng.range(-22, 18));
            let hi = lo + IVec3::new(rng.range(0, 20), rng.range(0, 3), rng.range(0, 20));
            let e = w.plan_fill(EditKind::Region, IBox::new(lo, hi), b);
            w.apply(&e);
        } else {
            let list: Vec<(IVec3, BlockId)> = (0..30)
                .map(|_| {
                    let p = IVec3::new(rng.range(-22, 22), rng.range(-1, 10), rng.range(-22, 22));
                    (p, palette[rng.next() as usize % palette.len()])
                })
                .collect();
            let e = w.plan_set(EditKind::Place, &list);
            w.apply(&e);
        }
    }
    let file = EditsFile::from_world(&w, "1.21.4");
    assert!(file.edits.iter().any(|e| matches!(e, EditEntry::Box(..))));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("house.edits.json");
    file.write_atomic(&path).unwrap();
    assert!(!dir.path().join("house.edits.json.tmp").exists());

    let back = EditsFile::read(&path).unwrap();
    assert_eq!(back.mc_version, "1.21.4");
    let mut fresh = EditedWorld::new(base());
    assert_eq!(back.apply_to(&mut fresh).unwrap(), Vec::<String>::new());
    assert_eq!(fresh.edits(), w.edits());
    for p in cells(area()) {
        assert_eq!(fresh.get(p), w.get(p), "{p}");
    }

    let mut plain = (**w.base()).clone();
    assert!(back.apply_to_world(&mut plain).unwrap().is_empty());
    for p in cells(area()) {
        assert_eq!(plain.get(p), w.get(p), "{p}");
    }
}

fn parse(json: &str) -> EditsFile {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.edits.json");
    std::fs::write(&path, json).unwrap();
    EditsFile::read(&path).unwrap()
}

#[test]
fn boxes_expand_inclusive() {
    let f = parse(
        r#"{"format": 1, "mc_version": "1.21.4", "edits": [[0, 0, 0, 1, 0, 0, "minecraft:stone"]]}"#,
    );
    let mut w = EditedWorld::new(Arc::new(World::new()));
    f.apply_to(&mut w).unwrap();
    assert_eq!(w.edit_count(), 2);
    assert_eq!(w.get(IVec3::new(1, 0, 0)), block("stone"));
    assert_eq!(w.edit_at(IVec3::new(2, 0, 0)), None);
}

#[test]
fn box_corners_in_any_order() {
    let f = parse(
        r#"{"format": 1, "mc_version": "1.21.4", "edits": [[1, 2, 0, 0, 0, 3, "minecraft:stone"]]}"#,
    );
    assert_eq!(
        f.edits,
        vec![EditEntry::Box(
            IBox::new(IVec3::ZERO, IVec3::new(1, 2, 3)),
            "minecraft:stone".into()
        )]
    );
}

#[test]
fn later_entries_win() {
    let f = parse(
        r#"{"format": 1, "mc_version": "1.21.4", "edits": [
            [0, 0, 0, 40, 0, 0, "minecraft:stone"],
            [5, 0, 0, "minecraft:glass"],
            [30, 0, 0, 35, 0, 0, "minecraft:air"]
        ]}"#,
    );
    let mut w = EditedWorld::new(Arc::new(World::new()));
    f.apply_to(&mut w).unwrap();
    let mut plain = World::new();
    f.apply_to_world(&mut plain).unwrap();
    for x in 0..=40 {
        let want = match x {
            5 => block("glass"),
            30..=35 => block("air"),
            _ => block("stone"),
        };
        let p = IVec3::new(x, 0, 0);
        assert_eq!(w.get(p), want, "{x}");
        assert_eq!(plain.get(p), want, "{x}");
    }
}

#[test]
fn unknown_block_reported() {
    let f = parse(
        r#"{"format": 1, "mc_version": "1.21.4", "edits": [
            [0, 0, 0, "minecraft:nope"],
            [1, 0, 0, "minecraft:glass"],
            [2, 0, 0, 3, 0, 0, "minecraft:nope"]
        ]}"#,
    );
    let mut w = EditedWorld::new(Arc::new(World::new()));
    assert_eq!(
        f.apply_to(&mut w).unwrap(),
        vec!["minecraft:nope".to_string()]
    );
    assert_eq!(w.edits(), vec![(IVec3::new(1, 0, 0), block("glass"))]);
    let mut plain = World::new();
    assert_eq!(
        f.apply_to_world(&mut plain).unwrap(),
        vec!["minecraft:nope".to_string()]
    );
    assert_eq!(plain.get(IVec3::new(1, 0, 0)), block("glass"));
}

#[test]
fn format_2_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.edits.json");
    std::fs::write(
        &path,
        r#"{"format": 2, "mc_version": "1.21.4", "edits": []}"#,
    )
    .unwrap();
    let err = EditsFile::read(&path).unwrap_err().to_string();
    assert!(err.contains("newer cantera"), "{err}");
}

#[test]
fn malformed_entries_are_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.edits.json");
    for bad in [
        r#"{"format": 1, "mc_version": "1.21.4", "edits": [[0, 0, "minecraft:stone"]]}"#,
        r#"{"format": 1, "mc_version": "1.21.4", "edits": [[0, 0, 0, 5]]}"#,
        r#"{"format": 1, "mc_version": "1.21.4", "edits": [[0, 0, 3000000000, "minecraft:stone"]]}"#,
        r#"{"format": 1, "mc_version": "1.21.4", "edits": [[0, 0, 1.5, "minecraft:stone"]]}"#,
        r#"{"format": 1, "edits": []}"#,
        r#"not json"#,
    ] {
        std::fs::write(&path, bad).unwrap();
        assert!(EditsFile::read(&path).is_err(), "{bad}");
    }
}
