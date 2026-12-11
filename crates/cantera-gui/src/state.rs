//! What the user is working on: the requested settings, the shown grid with
//! its edits and history, and the messages to show. No egui here.

use crate::jobs::{Converted, Job};
use crate::project_file::ProjectFile;
use cantera_core::version::McVersion;
use cantera_core::{
    format_count, BlockTable, CanteraError, Edit, EditStack, EditedGrid, GridParams, ModelParams,
    Warning,
};
use glam::{UVec3, Vec3};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What [`Project::apply`] did with a conversion result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// New geometry: edits and history were reset; re-frame and re-mesh.
    Fresh,
    /// Same geometry, new blocks: edits kept; re-mesh.
    Rebased,
    /// An older generation than the one shown.
    Ignored,
}

/// The geometry a grid was built from; edits only survive while it holds.
#[derive(Debug, Clone, PartialEq)]
struct Geometry {
    path: PathBuf,
    model: ModelParams,
    size: UVec3,
}

pub struct Project {
    /// Requested settings (what the panels show).
    pub path: Option<PathBuf>,
    pub model: ModelParams,
    pub grid: GridParams,
    /// The shown result.
    pub edited: Option<EditedGrid>,
    pub history: EditStack,
    pub mc: Option<&'static McVersion>,
    pub table: Option<Arc<BlockTable>>,
    pub warnings: Vec<Warning>,
    pub notices: Vec<String>,
    pub error: Option<String>,
    pub applied_gen: u64,
    /// Edits made since the last export.
    pub unsaved: bool,
    /// Bumped whenever the shown blocks change (edit, undo, redo, new grid).
    pub revision: u64,
    /// Non-air blocks of the shown grid, most used first; see
    /// [`Project::refresh_counts`].
    pub counts: Arc<Vec<(String, u64)>>,
    /// Sum of `counts`.
    pub total: u64,
    counts_revision: Option<u64>,
    geometry: Option<Geometry>,
    /// The model's triangles in grid coordinates, for the overlay.
    pub original: Option<Arc<Vec<[Vec3; 3]>>>,
    /// Edits of a loaded project, put back when its model arrives.
    pending_edits: Option<Vec<(UVec3, String)>>,
}

impl Project {
    pub fn new(model: ModelParams, grid: GridParams) -> Self {
        Project {
            path: None,
            model,
            grid,
            edited: None,
            history: EditStack::new(EditStack::DEFAULT_LIMIT),
            mc: None,
            table: None,
            warnings: Vec::new(),
            notices: Vec::new(),
            error: None,
            applied_gen: 0,
            unsaved: false,
            revision: 0,
            counts: Arc::new(Vec::new()),
            total: 0,
            counts_revision: None,
            geometry: None,
            original: None,
            pending_edits: None,
        }
    }

    /// The project as a file; `None` until a model is shown.
    pub fn to_file(&self, active: Option<String>) -> Option<ProjectFile> {
        Some(ProjectFile::new(
            self.path.clone()?,
            self.model.clone(),
            self.grid.clone(),
            active,
            self.edited.as_ref()?,
        ))
    }

    /// Takes the settings of a saved project. Its edits go back on the
    /// grid that the next conversion of its model produces (the caller
    /// starts that conversion).
    pub fn load_project(&mut self, file: &ProjectFile) {
        self.path = Some(file.path.clone());
        self.model = file.model.clone();
        self.grid = file.grid.clone();
        self.pending_edits = Some(file.edits().map(|(p, id)| (p, id.to_string())).collect());
        // Whatever is shown now is replaced, never rebased.
        self.geometry = None;
        self.history.clear();
    }

    /// Recounts the blocks when the grid changed since the last call; a
    /// full pass over the grid, so it must not run every frame.
    pub fn refresh_counts(&mut self) {
        if self.counts_revision == Some(self.revision) {
            return;
        }
        let counts = self
            .edited
            .as_ref()
            .map_or_else(Vec::new, EditedGrid::counts);
        self.total = counts.iter().map(|c| c.1).sum();
        self.counts = Arc::new(counts);
        self.counts_revision = Some(self.revision);
    }

    /// Edits that would be lost by replacing the shown grid.
    pub fn edit_count(&self) -> usize {
        let cells = self.edited.as_ref().map_or(0, EditedGrid::overlay_len);
        if cells == 0 {
            0
        } else {
            self.history.len().max(1)
        }
    }

    /// `Some(n)` when converting `path` with `model` would change the
    /// geometry under `n > 0` edits (they would be lost).
    pub fn discards_edits(&self, path: &Path, model: &ModelParams) -> Option<usize> {
        let n = self.edit_count();
        let geometry = self.geometry.as_ref()?;
        let same = geometry.path == path && geometry.model == *model;
        (n > 0 && !same).then_some(n)
    }

    pub fn apply(&mut self, gen: u64, c: Converted) -> Applied {
        if gen < self.applied_gen {
            return Applied::Ignored;
        }
        self.applied_gen = gen;
        self.revision += 1;
        self.error = None;
        self.notices.clear();
        self.warnings = c.warnings;
        self.mc = Some(c.mc);
        self.table = Some(c.table);
        self.original = c.original;
        let geometry = Geometry {
            path: c.path,
            model: c.model,
            size: c.base.size,
        };
        if self.geometry.as_ref() == Some(&geometry) {
            if let Some(edited) = self.edited.as_mut() {
                if edited.rebase(c.base.clone()) {
                    for id in edited.overlay_blocks() {
                        if id != "minecraft:air" && !c.palette_ids.iter().any(|p| p == id) {
                            self.notices.push(format!(
                                "edited block {id} is not in the current palette; kept as is"
                            ));
                        }
                    }
                    return Applied::Rebased;
                }
            }
        }
        let mut edited = EditedGrid::new(c.base);
        if let Some(edits) = self.pending_edits.take() {
            let set = edited.restore_overlay(edits.iter().map(|(p, id)| (*p, id.as_str())));
            if set < edits.len() {
                self.notices.push(format!(
                    "{} saved edits fell outside the model and were skipped",
                    edits.len() - set
                ));
            }
        }
        self.edited = Some(edited);
        self.history.clear();
        self.unsaved = false;
        self.geometry = Some(geometry);
        Applied::Fresh
    }

    /// Shows a failed conversion; the last grid stays on screen.
    pub fn fail(&mut self, e: &CanteraError) {
        if let Some(msg) = error_message(e) {
            self.error = Some(msg);
        }
    }

    /// Applies and records an edit; returns the cells it changed.
    pub fn edit(&mut self, e: Edit) -> Vec<UVec3> {
        let Some(grid) = self.edited.as_mut() else {
            return Vec::new();
        };
        let cells: Vec<UVec3> = e.changes.iter().map(|c| c.pos).collect();
        if cells.is_empty() {
            return cells;
        }
        if self.history.push(grid, e) {
            self.notices.push(
                "the oldest edits left the undo history (memory limit); they stay applied".into(),
            );
        }
        self.unsaved = true;
        self.revision += 1;
        cells
    }

    pub fn undo(&mut self) -> Vec<UVec3> {
        let (Some(grid), Some(e)) = (self.edited.as_mut(), self.history.next_undo()) else {
            return Vec::new();
        };
        let cells = e.changes.iter().map(|c| c.pos).collect();
        self.history.undo(grid);
        self.unsaved = true;
        self.revision += 1;
        cells
    }

    pub fn redo(&mut self) -> Vec<UVec3> {
        let (Some(grid), Some(e)) = (self.edited.as_mut(), self.history.next_redo()) else {
            return Vec::new();
        };
        let cells = e.changes.iter().map(|c| c.pos).collect();
        self.history.redo(grid);
        self.unsaved = true;
        self.revision += 1;
        cells
    }

    /// Every cell showing `from` becomes `to`, as one undoable edit.
    pub fn replace(&mut self, from: &str, to: &str) -> Vec<UVec3> {
        let Some(grid) = self.edited.as_mut() else {
            return Vec::new();
        };
        let e = grid.plan_replace(from, to);
        self.edit(e)
    }

    /// Removes a block from the palette (not an edit). `true` when the
    /// settings changed and a new conversion is needed.
    pub fn exclude(&mut self, id: &str) -> bool {
        self.grid.exclude.insert(id.to_string())
    }

    /// Puts every excluded block back; `true` when something changed.
    pub fn include_all(&mut self) -> bool {
        let changed = !self.grid.exclude.is_empty();
        self.grid.exclude.clear();
        changed
    }

    /// The job that writes the shown grid; the format comes from the
    /// extension. The grid is snapshotted (cheap), so editing can go on.
    pub fn export_job(&self, path: PathBuf) -> cantera_core::Result<Job> {
        let (Some(grid), Some(mc)) = (self.edited.as_ref(), self.mc) else {
            return Err(CanteraError::Io(std::io::Error::other(
                "nothing to export yet; open a model first",
            )));
        };
        Ok(Job::Export {
            grid: grid.clone(),
            mc,
            path,
            revision: self.revision,
        })
    }

    /// The job that saves the project to `path`.
    pub fn save_job(&self, path: PathBuf, active: Option<String>) -> cantera_core::Result<Job> {
        let file = self.to_file(active).ok_or_else(|| {
            CanteraError::Io(std::io::Error::other(
                "nothing to save yet; open a model first",
            ))
        })?;
        Ok(Job::SaveProject {
            file: Box::new(file),
            path,
            revision: self.revision,
        })
    }

    /// An export of `revision` finished: the edits are saved unless more
    /// were made since it started.
    pub fn exported(&mut self, revision: u64) {
        if revision == self.revision {
            self.unsaved = false;
        }
    }
}

/// Text for the error strip; `None` for superseded (cancelled) work. CLI
/// flag names become plain words.
pub fn error_message(e: &CanteraError) -> Option<String> {
    if matches!(e, CanteraError::Cancelled) {
        return None;
    }
    Some(
        e.to_string()
            .replace("--size, --height or --scale", "the size, height or scale"),
    )
}

const SEARCH_LIMIT: usize = 50;

/// Table blocks whose id (without namespace) contains `query`, ignoring
/// case, in table order.
pub fn search_blocks<'a>(table: &'a BlockTable, query: &str) -> Vec<&'a str> {
    let query = query.trim().to_lowercase();
    table
        .blocks
        .iter()
        .map(|b| b.id.as_str())
        .filter(|id| {
            let name = id.split_once(':').map_or(*id, |(_, n)| n);
            name.to_lowercase().contains(&query)
        })
        .take(SEARCH_LIMIT)
        .collect()
}

/// Rows of the materials list whose id (without namespace) contains
/// `query`, ignoring case; an empty query keeps everything.
pub fn filter_counts<'a>(counts: &'a [(String, u64)], query: &str) -> Vec<&'a (String, u64)> {
    let query = query.trim().to_lowercase();
    counts
        .iter()
        .filter(|(id, _)| {
            let name = id.split_once(':').map_or(id.as_str(), |(_, n)| n);
            name.to_lowercase().contains(&query)
        })
        .collect()
}

/// The materials list for the clipboard: one `id count` line per block.
pub fn materials_text(counts: &[(String, u64)]) -> String {
    counts
        .iter()
        .map(|(id, n)| {
            let id = id.strip_prefix("minecraft:").unwrap_or(id);
            format!("{id} {}\n", format_count(*n))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cantera_core::{version, BlockGrid, EditKind, SizeSpec};
    use serde::Deserialize;
    use std::collections::HashMap;
    use std::io::Read;

    const STONE: &str = "minecraft:stone";
    const OAK: &str = "minecraft:oak_planks";
    const DIRT: &str = "minecraft:dirt";
    const GOLD: &str = "minecraft:gold_block";

    fn table() -> BlockTable {
        BlockTable::from_json(
            r#"{"format":1,"generated_from":["1.20"],"blocks":[
            {"id":"minecraft:stone","rgb":[125,125,125],"added":"1.20"},
            {"id":"minecraft:oak_planks","rgb":[160,130,80],"added":"1.20"}]}"#,
        )
        .unwrap()
    }

    fn solid(size: u32, id: &str) -> Arc<BlockGrid> {
        Arc::new(BlockGrid {
            size: UVec3::splat(size),
            palette: vec!["minecraft:air".into(), id.into()],
            cells: vec![1; (size * size * size) as usize],
        })
    }

    fn model(size: u32) -> ModelParams {
        ModelParams {
            size: SizeSpec::Size(size),
            up: None,
        }
    }

    fn converted(path: &str, size: u32, base: Arc<BlockGrid>, palette: &[&str]) -> Converted {
        Converted {
            path: path.into(),
            model: model(size),
            grid: GridParams::default(),
            base,
            mc: version::latest(),
            table: Arc::new(table()),
            palette_ids: palette.iter().map(|s| s.to_string()).collect(),
            warnings: vec![],
            original: None,
        }
    }

    fn project_with(base: Arc<BlockGrid>) -> Project {
        let mut p = Project::new(model(4), GridParams::default());
        p.path = Some("a.stl".into());
        assert!(matches!(
            p.apply(1, converted("a.stl", 4, base, &[STONE])),
            Applied::Fresh
        ));
        p
    }

    fn paint(p: &mut Project, cell: UVec3, id: &str) -> Vec<UVec3> {
        let g = p.edited.as_mut().unwrap();
        let r = g.intern(id);
        let e = g.plan_set(EditKind::Paint, &[(cell, r)]);
        p.edit(e)
    }

    fn name_at(p: &Project, cell: UVec3) -> String {
        let g = p.edited.as_ref().unwrap();
        g.names()[g.cell(cell) as usize].clone()
    }

    #[test]
    fn palette_change_keeps_edits() {
        let mut p = project_with(solid(2, STONE));
        paint(&mut p, UVec3::ZERO, DIRT);
        assert!(p.unsaved);
        let applied = p.apply(2, converted("a.stl", 4, solid(2, OAK), &[OAK, DIRT]));
        assert!(matches!(applied, Applied::Rebased));
        assert_eq!(name_at(&p, UVec3::ZERO), DIRT);
        assert_eq!(name_at(&p, UVec3::ONE), OAK);
        assert_eq!(p.history.len(), 1);
        assert!(p.notices.is_empty());
    }

    #[test]
    fn size_change_needs_confirmation_and_resets() {
        let mut p = project_with(solid(2, STONE));
        let a = Path::new("a.stl");
        assert_eq!(p.discards_edits(a, &model(8)), None, "no edits yet");
        paint(&mut p, UVec3::ZERO, DIRT);
        assert_eq!(p.discards_edits(a, &model(4)), None);
        assert_eq!(p.discards_edits(a, &model(8)), Some(1));
        assert_eq!(p.discards_edits(Path::new("b.stl"), &model(4)), Some(1));
        let applied = p.apply(2, converted("a.stl", 8, solid(4, STONE), &[STONE]));
        assert!(matches!(applied, Applied::Fresh));
        assert_eq!(p.edited.as_ref().unwrap().overlay_len(), 0);
        assert!(p.history.is_empty());
        assert!(!p.unsaved);
    }

    #[test]
    fn older_generation_does_not_replace_newer() {
        let mut p = Project::new(model(4), GridParams::default());
        p.apply(5, converted("a.stl", 4, solid(2, STONE), &[STONE]));
        let applied = p.apply(4, converted("a.stl", 4, solid(2, OAK), &[OAK]));
        assert!(matches!(applied, Applied::Ignored));
        assert_eq!(name_at(&p, UVec3::ZERO), STONE);
    }

    #[test]
    fn failure_keeps_last_grid() {
        let mut p = project_with(solid(2, STONE));
        p.fail(&CanteraError::TooLarge { cells: 5, limit: 4 });
        assert!(p.error.is_some());
        assert_eq!(name_at(&p, UVec3::ZERO), STONE);
        p.error = None;
        p.fail(&CanteraError::Cancelled);
        assert!(p.error.is_none());
    }

    #[test]
    fn error_message_drops_cli_flags() {
        let msg = error_message(&CanteraError::TooLarge { cells: 5, limit: 4 }).unwrap();
        assert!(msg.contains("lower the size, height or scale"), "{msg}");
        assert!(!msg.contains("--"), "{msg}");
        assert_eq!(error_message(&CanteraError::Cancelled), None);
    }

    #[test]
    fn undo_and_redo_return_changed_cells() {
        let mut p = project_with(solid(2, STONE));
        let cells = paint(&mut p, UVec3::ONE, DIRT);
        assert_eq!(cells, [UVec3::ONE]);
        assert_eq!(p.undo(), [UVec3::ONE]);
        assert_eq!(name_at(&p, UVec3::ONE), STONE);
        assert_eq!(p.redo(), [UVec3::ONE]);
        assert_eq!(name_at(&p, UVec3::ONE), DIRT);
        assert!(p.redo().is_empty());
    }

    #[test]
    fn edited_block_outside_palette_gets_notice() {
        let mut p = project_with(solid(2, STONE));
        paint(&mut p, UVec3::ZERO, GOLD);
        p.apply(2, converted("a.stl", 4, solid(2, STONE), &[STONE]));
        assert_eq!(
            p.notices,
            ["edited block minecraft:gold_block is not in the current palette; kept as is"]
        );
    }

    #[test]
    fn replace_is_one_undoable_edit() {
        let mut p = project_with(solid(3, STONE));
        let cells = p.replace(STONE, DIRT);
        assert_eq!(cells.len(), 27);
        assert_eq!(
            p.edited.as_ref().unwrap().counts(),
            [(DIRT.to_string(), 27)]
        );
        assert_eq!(p.history.len(), 1);
        p.undo();
        assert_eq!(
            p.edited.as_ref().unwrap().counts(),
            [(STONE.to_string(), 27)]
        );
    }

    #[test]
    fn replace_with_same_block_is_noop() {
        let mut p = project_with(solid(2, STONE));
        assert!(p.replace(STONE, STONE).is_empty());
        assert!(p.history.is_empty());
        assert!(!p.unsaved);
    }

    #[test]
    fn exclude_updates_grid_params_once() {
        let mut p = project_with(solid(2, STONE));
        assert!(p.exclude(STONE));
        assert!(!p.exclude(STONE));
        assert!(p.grid.exclude.contains(STONE));
        assert!(p.include_all());
        assert!(!p.include_all());
        assert!(p.grid.exclude.is_empty());
    }

    #[test]
    fn search_blocks_matches_substring() {
        let dir = tempfile::tempdir().unwrap();
        let table = BlockTable::load(&crate::test_support::write_wool_table(dir.path())).unwrap();
        assert_eq!(search_blocks(&table, "wool").len(), 16);
        assert_eq!(search_blocks(&table, "RED"), ["minecraft:red_wool"]);
        assert_eq!(search_blocks(&table, "").len(), 17);
        assert!(
            search_blocks(&table, "minecraft").is_empty(),
            "namespace is not searched"
        );
    }

    #[test]
    fn filter_counts_matches_name_ignoring_case() {
        let counts = vec![
            (STONE.to_string(), 5),
            ("minecraft:red_wool".to_string(), 3),
            ("minecraft:white_wool".to_string(), 2),
        ];
        let ids = |q: &str| -> Vec<String> {
            filter_counts(&counts, q)
                .into_iter()
                .map(|(id, _)| id.clone())
                .collect()
        };
        assert_eq!(ids("WOOL"), ["minecraft:red_wool", "minecraft:white_wool"]);
        assert_eq!(ids("  "), ids(""));
        assert_eq!(ids("").len(), 3);
        assert!(ids("minecraft").is_empty());
    }

    #[test]
    fn materials_text_format() {
        let counts = vec![(STONE.to_string(), 130), ("mod:thing".to_string(), 3)];
        assert_eq!(
            materials_text(&counts),
            "stone 130 (2 stacks + 2)\nmod:thing 3\n"
        );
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
    struct Schem {
        width: i16,
        height: i16,
        length: i16,
        palette: HashMap<String, i32>,
        block_data: fastnbt::ByteArray,
    }

    fn schem_names(path: &Path) -> (UVec3, Vec<String>) {
        let s: Schem = fastnbt::from_bytes(&ungzip(path)).unwrap();
        let mut by_index = HashMap::new();
        for (name, i) in &s.palette {
            by_index.insert(*i as u32, name.clone());
        }
        let mut names = Vec::new();
        let (mut value, mut shift) = (0u32, 0);
        for &b in s.block_data.iter() {
            let b = b as u8;
            value |= ((b & 0x7f) as u32) << shift;
            if b & 0x80 == 0 {
                names.push(by_index[&value].clone());
                value = 0;
                shift = 0;
            } else {
                shift += 7;
            }
        }
        let size = UVec3::new(s.width as u32, s.height as u32, s.length as u32);
        (size, names)
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Lite {
        regions: HashMap<String, Region>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Region {
        size: Xyz,
        block_state_palette: Vec<State>,
        block_states: fastnbt::LongArray,
    }

    #[derive(Deserialize)]
    struct Xyz {
        x: i32,
        y: i32,
        z: i32,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct State {
        name: String,
    }

    fn litematic_names(path: &Path) -> (UVec3, Vec<String>) {
        let lite: Lite = fastnbt::from_bytes(&ungzip(path)).unwrap();
        let region = lite.regions.into_values().next().unwrap();
        let size = UVec3::new(
            region.size.x as u32,
            region.size.y as u32,
            region.size.z as u32,
        );
        let count = (size.x * size.y * size.z) as usize;
        let len = region.block_state_palette.len();
        let bits = (usize::BITS - len.saturating_sub(1).leading_zeros()).max(2) as u64;
        let mask = (1u64 << bits) - 1;
        let longs: Vec<u64> = region.block_states.iter().map(|&l| l as u64).collect();
        let names = (0..count as u64)
            .map(|i| {
                let start = i * bits;
                let (lo, off) = ((start / 64) as usize, start % 64);
                let mut v = longs[lo] >> off;
                if off + bits > 64 {
                    v |= longs[lo + 1] << (64 - off);
                }
                region.block_state_palette[(v & mask) as usize].name.clone()
            })
            .collect();
        (size, names)
    }

    fn export_to(p: &Project, path: &Path) {
        let Job::Export {
            grid,
            mc,
            path: out,
            ..
        } = p.export_job(path.to_path_buf()).unwrap()
        else {
            unreachable!()
        };
        cantera_core::export::write_file(&grid.materialize(), mc, &out).unwrap();
    }

    #[test]
    fn export_matches_materialize() {
        let mut p = project_with(solid(3, STONE));
        let g = p.edited.as_mut().unwrap();
        let e = g.plan_set(EditKind::Remove, &[(UVec3::ZERO, 0)]);
        p.edit(e);
        paint(&mut p, UVec3::ONE, GOLD);
        let m = p.edited.as_ref().unwrap().materialize();
        let expected: Vec<String> = m
            .cells
            .iter()
            .map(|&c| m.palette[c as usize].clone())
            .collect();
        assert!(expected.contains(&GOLD.to_string()));

        let dir = tempfile::tempdir().unwrap();
        let schem = dir.path().join("out.schem");
        export_to(&p, &schem);
        assert_eq!(schem_names(&schem), (m.size, expected.clone()));

        let lite = dir.path().join("out.litematic");
        export_to(&p, &lite);
        assert_eq!(litematic_names(&lite), (m.size, expected));
    }

    #[test]
    fn saved_project_comes_back_with_its_edits() {
        let mut p = project_with(solid(3, STONE));
        paint(&mut p, UVec3::ONE, GOLD);
        paint(&mut p, UVec3::new(2, 2, 2), DIRT);
        let file = p.to_file(Some(DIRT.into())).unwrap();
        assert_eq!(file.path, Path::new("a.stl"));

        let mut q = Project::new(model(8), GridParams::default());
        q.load_project(&file);
        assert_eq!(q.path.as_deref(), Some(Path::new("a.stl")));
        assert_eq!(q.model, model(4));
        let applied = q.apply(1, converted("a.stl", 4, solid(3, STONE), &[STONE]));
        assert!(matches!(applied, Applied::Fresh));
        assert_eq!(name_at(&q, UVec3::ONE), GOLD);
        assert_eq!(name_at(&q, UVec3::new(2, 2, 2)), DIRT);
        assert_eq!(name_at(&q, UVec3::ZERO), STONE);
        assert!(!q.unsaved, "just loaded");
        assert!(q.notices.is_empty());
        // The edits are applied once, not on every later conversion.
        let again = q.apply(2, converted("a.stl", 4, solid(3, STONE), &[STONE]));
        assert!(matches!(again, Applied::Rebased));
    }

    #[test]
    fn loading_replaces_even_the_same_model() {
        let mut p = project_with(solid(2, STONE));
        paint(&mut p, UVec3::ZERO, DIRT);
        let file = p.to_file(None).unwrap();
        paint(&mut p, UVec3::ONE, GOLD);
        p.load_project(&file);
        let applied = p.apply(2, converted("a.stl", 4, solid(2, STONE), &[STONE]));
        assert!(matches!(applied, Applied::Fresh));
        assert_eq!(name_at(&p, UVec3::ZERO), DIRT);
        assert_eq!(name_at(&p, UVec3::ONE), STONE, "the later edit is gone");
    }

    #[test]
    fn edits_outside_a_smaller_model_are_skipped_with_a_notice() {
        let mut p = project_with(solid(3, STONE));
        paint(&mut p, UVec3::new(2, 2, 2), DIRT);
        paint(&mut p, UVec3::ZERO, GOLD);
        let file = p.to_file(None).unwrap();
        let mut q = Project::new(model(4), GridParams::default());
        q.load_project(&file);
        q.apply(1, converted("a.stl", 4, solid(2, STONE), &[STONE]));
        assert_eq!(name_at(&q, UVec3::ZERO), GOLD);
        assert_eq!(
            q.notices,
            ["1 saved edits fell outside the model and were skipped"]
        );
    }

    #[test]
    fn nothing_to_save_without_a_grid() {
        let p = Project::new(model(4), GridParams::default());
        assert!(p.to_file(None).is_none());
        assert!(p.save_job("x.cantera".into(), None).is_err());
    }

    #[test]
    fn export_without_a_grid_is_an_error() {
        let p = Project::new(model(4), GridParams::default());
        assert!(p.export_job("x.schem".into()).is_err());
    }

    #[test]
    fn export_clears_unsaved_only_for_the_exported_state() {
        let mut p = project_with(solid(2, STONE));
        paint(&mut p, UVec3::ZERO, DIRT);
        let exported = p.revision;
        paint(&mut p, UVec3::ONE, GOLD);
        p.exported(exported);
        assert!(p.unsaved, "an edit came after the exported state");
        p.exported(p.revision);
        assert!(!p.unsaved);
    }

    #[test]
    fn counts_are_recomputed_only_after_a_change() {
        let mut p = project_with(solid(2, STONE));
        p.refresh_counts();
        assert_eq!(
            (p.counts.as_slice(), p.total),
            (&[(STONE.to_string(), 8)][..], 8)
        );
        let first = p.counts.clone();
        p.refresh_counts();
        assert!(Arc::ptr_eq(&first, &p.counts), "no change, no recount");
        paint(&mut p, UVec3::ZERO, DIRT);
        p.refresh_counts();
        assert_eq!(p.counts.len(), 2);
        p.undo();
        p.refresh_counts();
        assert_eq!(p.counts.as_slice(), &[(STONE.to_string(), 8)][..]);
        p.redo();
        p.refresh_counts();
        assert_eq!(p.counts.len(), 2);
    }

    #[test]
    fn revision_moves_with_every_change_of_the_grid() {
        let mut p = project_with(solid(2, STONE));
        let r0 = p.revision;
        paint(&mut p, UVec3::ZERO, DIRT);
        let r1 = p.revision;
        p.undo();
        let r2 = p.revision;
        p.apply(2, converted("a.stl", 4, solid(2, OAK), &[OAK]));
        assert!(r0 < r1 && r1 < r2 && r2 < p.revision);
    }
}
