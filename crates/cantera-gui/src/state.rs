//! What the user is working on: the requested settings, the shown world with
//! its edits and history, and the messages to show. No egui here.

use crate::jobs::{Converted, Job};
use crate::project_file::{EntityEdit, ProjectFile, Source};
use crate::tools::{self, selection_to_template, Anchor, Selection};
use cantera_core::version::McVersion;
use cantera_core::{format_count, BlockTable, CanteraError, GridParams, ModelParams, Warning};
use cantera_world::{
    BlockId, EditKind, EditedWorld, IVec3, World, WorldChange, WorldEdit, WorldEditStack,
};
use glam::{UVec3, Vec3};
use std::collections::BTreeSet;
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
    pub world: Option<EditedWorld>,
    pub history: WorldEditStack,
    /// Centre the symmetry tools mirror about: the middle of the build
    /// when it was loaded, so edits do not move it.
    pub mirror_center: Vec3,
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
    /// Non-air blocks of the shown world, most used first; see
    /// [`Project::refresh_counts`].
    pub counts: Arc<Vec<(String, u64)>>,
    /// Sum of `counts`.
    pub total: u64,
    counts_revision: Option<u64>,
    geometry: Option<Geometry>,
    /// The model's triangles in grid coordinates, for the overlay.
    pub original: Option<Arc<cantera_core::mesh::Mesh>>,
    /// Edits of a loaded project, put back when its model arrives.
    pending_edits: Option<Vec<(IVec3, String)>>,
    pending_entities: Vec<EntityEdit>,
    /// Materials marked as gathered in the Survival checklist.
    pub checklist: std::collections::HashSet<String>,
}

impl Project {
    pub fn new(model: ModelParams, grid: GridParams) -> Self {
        Project {
            path: None,
            model,
            grid,
            world: None,
            history: WorldEditStack::new(WorldEditStack::DEFAULT_LIMIT),
            mirror_center: Vec3::ZERO,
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
            pending_entities: Vec::new(),
            checklist: std::collections::HashSet::new(),
        }
    }

    /// The project as a file; `None` until a model is shown.
    pub fn to_file(&self, active: Option<String>) -> Option<ProjectFile> {
        let path = self.path.clone()?;
        let source = if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("py"))
        {
            Source::Script { path }
        } else {
            Source::Model {
                path,
                model: self.model.clone(),
                grid: self.grid.clone(),
            }
        };
        let mut pf = ProjectFile::new(source, active, self.world.as_ref()?);
        let mut list: Vec<String> = self.checklist.iter().cloned().collect();
        list.sort();
        pf.checklist = list;
        Some(pf)
    }

    /// Takes the settings of a saved project. Its edits go back on the
    /// world that the next conversion of its model produces (the caller
    /// starts that conversion). `false` for a script project, which this
    /// window cannot open yet.
    pub fn load_project(&mut self, file: &ProjectFile) -> bool {
        let Source::Model { path, model, grid } = &file.source else {
            return false;
        };
        self.path = Some(path.clone());
        self.model = model.clone();
        self.grid = grid.clone();
        self.pending_edits = Some(
            file.edits
                .iter()
                .map(|(x, y, z, id)| (IVec3::new(*x, *y, *z), id.clone()))
                .collect(),
        );
        self.pending_entities = file.entities.clone();
        self.checklist = file.checklist.iter().cloned().collect();
        // Whatever is shown now is replaced, never rebased.
        self.geometry = None;
        self.history.clear();
        true
    }

    /// Restore a saved script project's layer before the script's first run.
    pub fn restore_script_project(&mut self, file: &ProjectFile) {
        self.checklist = file.checklist.iter().cloned().collect();
        let mut world = EditedWorld::new(Arc::new(World::new()));
        let mut changes: Vec<_> = file
            .edits
            .iter()
            .map(|(x, y, z, id)| WorldChange::Cell {
                pos: IVec3::new(*x, *y, *z),
                before: None,
                after: BlockId::intern(id),
            })
            .collect();
        changes.extend(file.entities.iter().map(|entity| {
            WorldChange::Entity {
                pos: IVec3::from_array(entity.pos),
                before: None,
                after: entity
                    .data
                    .as_ref()
                    .map(|data| (BlockId::intern(&data.block), data.nbt.clone())),
            }
        }));
        world.apply(&WorldEdit {
            kind: EditKind::Paint,
            changes,
        });
        self.world = Some(world);
        self.unsaved = false;
    }

    /// Recounts the blocks when the world changed since the last call; a
    /// pass over the edited sections, so it must not run every frame.
    pub fn refresh_counts(&mut self) {
        if self.counts_revision == Some(self.revision) {
            return;
        }
        let counts: Vec<(String, u64)> = self.world.as_ref().map_or_else(Vec::new, |w| {
            w.counts()
                .into_iter()
                .map(|(id, n)| (id.name().to_string(), n))
                .collect()
        });
        self.total = counts.iter().map(|c| c.1).sum();
        self.counts = Arc::new(counts);
        self.counts_revision = Some(self.revision);
    }

    /// Edits that would be lost by replacing the shown world.
    pub fn edit_count(&self) -> usize {
        let cells = self.world.as_ref().map_or(0, EditedWorld::edit_count);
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
        let mut base = World::from_grid(&c.base, IVec3::ZERO);
        for (pos, nbt) in &c.entities {
            base.set_entity(*pos, nbt.clone());
        }
        let base = Arc::new(base);
        if self.geometry.as_ref() == Some(&geometry) {
            if let Some(world) = self.world.as_mut() {
                world.rebase(base);
                let edited: BTreeSet<Arc<str>> =
                    world.edits().into_iter().map(|(_, id)| id.name()).collect();
                for id in edited {
                    if &*id != "minecraft:air" && !c.palette_ids.iter().any(|p| **p == *id) {
                        self.notices.push(format!(
                            "edited block {id} is not in the current palette; kept as is"
                        ));
                    }
                }
                self.mirror_center = tools::mirror_center(world.bounds());
                return Applied::Rebased;
            }
        }
        let mut world = EditedWorld::new(base);
        if let Some(edits) = self.pending_edits.take() {
            // Put back as the file says, even where the base already shows
            // the same block, so a later palette change keeps them.
            let e = WorldEdit {
                kind: EditKind::Paint,
                changes: edits
                    .iter()
                    .map(|(pos, id)| WorldChange::Cell {
                        pos: *pos,
                        before: None,
                        after: BlockId::intern(id),
                    })
                    .collect(),
            };
            world.apply(&e);
        }
        let changes = std::mem::take(&mut self.pending_entities)
            .into_iter()
            .map(|entity| WorldChange::Entity {
                pos: IVec3::from_array(entity.pos),
                before: None,
                after: entity
                    .data
                    .map(|data| (BlockId::intern(&data.block), data.nbt)),
            })
            .collect();
        world.apply(&WorldEdit {
            kind: EditKind::Paint,
            changes,
        });
        self.mirror_center = tools::mirror_center(world.bounds());
        self.world = Some(world);
        self.history.clear();
        self.unsaved = false;
        self.geometry = Some(geometry);
        Applied::Fresh
    }

    /// Shows a failed conversion; the last world stays on screen.
    pub fn fail(&mut self, e: &CanteraError) {
        if let Some(msg) = error_message(e) {
            self.error = Some(msg);
        }
    }

    /// Applies and records an edit; returns the cells it changed.
    pub fn edit(&mut self, e: WorldEdit) -> Vec<IVec3> {
        let Some(world) = self.world.as_mut() else {
            return Vec::new();
        };
        let cells = changed_cells(&e);
        if cells.is_empty() {
            return cells;
        }
        if self.history.push(world, e) {
            self.notices.push(
                "the oldest edits left the undo history (memory limit); they stay applied".into(),
            );
        }
        self.unsaved = true;
        self.revision += 1;
        cells
    }

    pub fn record_applied_edit(&mut self, e: WorldEdit) {
        if e.changes.is_empty() {
            return;
        }
        if self.history.push_applied(e) {
            self.notices.push(
                "the oldest edits left the undo history (memory limit); they stay applied".into(),
            );
        }
        self.unsaved = true;
        self.revision += 1;
    }

    pub fn undo(&mut self) -> Vec<IVec3> {
        let (Some(world), Some(e)) = (self.world.as_mut(), self.history.next_undo()) else {
            return Vec::new();
        };
        let cells = changed_cells(e);
        self.history.undo(world);
        self.unsaved = true;
        self.revision += 1;
        cells
    }

    pub fn redo(&mut self) -> Vec<IVec3> {
        let (Some(world), Some(e)) = (self.world.as_mut(), self.history.next_redo()) else {
            return Vec::new();
        };
        let cells = changed_cells(e);
        self.history.redo(world);
        self.unsaved = true;
        self.revision += 1;
        cells
    }

    /// Every cell showing `from` becomes `to`, as one undoable edit.
    pub fn replace(&mut self, from: &str, to: &str) -> Vec<IVec3> {
        let Some(world) = self.world.as_ref() else {
            return Vec::new();
        };
        let e = world.plan_replace(None, BlockId::intern(from), BlockId::intern(to));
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

    /// The job that writes the shown world; the format comes from the
    /// extension. The world is materialized first, so editing can go on.
    pub fn export_job(&self, path: PathBuf) -> cantera_core::Result<Job> {
        let (Some(world), Some(mc)) = (self.world.as_ref(), self.mc) else {
            return Err(CanteraError::Io(std::io::Error::other(
                "nothing to export yet; open a model first",
            )));
        };
        Ok(Job::Export {
            world: world.materialize(),
            mc,
            path,
            revision: self.revision,
        })
    }

    /// The job that writes the shown world into a Minecraft Java 1.18+ world folder.
    pub fn export_world_job(
        &self,
        folder: PathBuf,
        opts: cantera_world::WorldOptions,
    ) -> cantera_core::Result<Job> {
        let (Some(world), Some(mc)) = (self.world.as_ref(), self.mc) else {
            return Err(CanteraError::Io(std::io::Error::other(
                "nothing to export yet; open a model first",
            )));
        };
        Ok(Job::ExportWorld {
            world: world.materialize(),
            mc,
            folder,
            opts,
            revision: self.revision,
        })
    }

    /// The job that splits the shown world into `.litematic` parts inside `dir`.
    pub fn export_parts_job(
        &self,
        dir: PathBuf,
        name: String,
        max_size: cantera_world::UVec3,
    ) -> cantera_core::Result<Job> {
        let (Some(world), Some(mc)) = (self.world.as_ref(), self.mc) else {
            return Err(CanteraError::Io(std::io::Error::other(
                "nothing to export yet; open a model first",
            )));
        };
        Ok(Job::ExportParts {
            world: world.materialize(),
            mc,
            dir,
            name,
            max_size,
            revision: self.revision,
        })
    }

    /// The job that splits the shown world into vanilla `.nbt` tiles inside `dir`.
    pub fn export_nbt_parts_job(&self, dir: PathBuf, name: String) -> cantera_core::Result<Job> {
        let (Some(world), Some(mc)) = (self.world.as_ref(), self.mc) else {
            return Err(CanteraError::Io(std::io::Error::other(
                "nothing to export yet; open a model first",
            )));
        };
        Ok(Job::ExportNbtParts {
            world: world.materialize(),
            mc,
            dir,
            name,
            revision: self.revision,
        })
    }

    /// The job that writes the shown world's shopping list to `path`
    /// (`.csv`, `.md` or `.txt`).
    pub fn export_materials_job(&self, path: PathBuf) -> cantera_core::Result<Job> {
        let Some(world) = self.world.as_ref() else {
            return Err(CanteraError::Io(std::io::Error::other(
                "nothing to export yet; open a model first",
            )));
        };
        Ok(Job::ExportMaterials {
            world: world.materialize(),
            path,
            revision: self.revision,
        })
    }

    /// The job that saves `sel` as a template at `path`; `None` when the
    /// selection holds no blocks (or no model is open).
    pub fn template_job(&self, sel: Selection, anchor: Anchor, path: PathBuf) -> Option<Job> {
        let (world, mc) = (self.world.as_ref()?, self.mc?);
        let template = selection_to_template(sel, world, anchor)?;
        (template.block_count() > 0).then_some(Job::SaveTemplate { template, mc, path })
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

/// Every cell an edit touches, boxes expanded.
fn changed_cells(e: &WorldEdit) -> Vec<IVec3> {
    let mut cells = Vec::new();
    for c in &e.changes {
        match c {
            WorldChange::Cell { pos, .. } | WorldChange::Entity { pos, .. } => cells.push(*pos),
            WorldChange::Box { region, .. } => {
                for y in region.min.y..=region.max.y {
                    for z in region.min.z..=region.max.z {
                        for x in region.min.x..=region.max.x {
                            cells.push(IVec3::new(x, y, z));
                        }
                    }
                }
            }
        }
    }
    cells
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

/// Rows of the materials list matching `query` against technical IDs or
/// localized human names (case- and accent-insensitive).
pub fn filter_counts_localized<'a>(
    counts: &'a [(String, u64)],
    query: &str,
    names: &cantera_core::BlockNames,
    lang: cantera_core::UiLang,
) -> Vec<&'a (String, u64)> {
    counts
        .iter()
        .filter(|(id, _)| names.matches_query(id, query, lang))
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

/// Search the active catalog for the replacement picker.
pub fn picker_blocks<'a>(
    catalog: &'a cantera_core::catalog::BlockCatalog,
    query: &str,
    family: Option<cantera_core::catalog::Family>,
) -> Vec<&'a cantera_core::catalog::CatalogBlock> {
    cantera_core::catalog::search(catalog, query, family, usize::MAX)
}

/// Search the active catalog using technical IDs and localized human names.
pub fn picker_blocks_localized<'a>(
    catalog: &'a cantera_core::catalog::BlockCatalog,
    query: &str,
    family: Option<cantera_core::catalog::Family>,
    lang: cantera_core::UiLang,
) -> Vec<&'a cantera_core::catalog::CatalogBlock> {
    cantera_core::catalog::search_localized(catalog, query, family, lang, usize::MAX)
}

pub struct BlockEditor {
    pub id: String,
    pub properties: std::collections::BTreeMap<String, String>,
}
impl BlockEditor {
    pub fn new(catalog: &cantera_core::catalog::BlockCatalog, id: &str) -> Option<Self> {
        let info = &catalog.get(id)?.info;
        Some(Self {
            id: info.id.clone(),
            properties: info
                .properties
                .iter()
                .filter_map(|(k, v)| v.first().map(|x| (k.clone(), x.clone())))
                .collect(),
        })
    }
    pub fn values<'a>(
        &self,
        catalog: &'a cantera_core::catalog::BlockCatalog,
        key: &str,
    ) -> Option<&'a Vec<String>> {
        catalog.get(&self.id)?.info.properties.get(key)
    }
    pub fn validated_state(
        &self,
        catalog: &cantera_core::catalog::BlockCatalog,
    ) -> Result<String, String> {
        let info = &catalog
            .get(&self.id)
            .ok_or_else(|| "Unknown block".to_string())?
            .info;
        for (key, value) in &self.properties {
            let values = info
                .properties
                .get(key)
                .ok_or_else(|| format!("Unknown property: {key}"))?;
            if !values.contains(value) {
                return Err(format!(
                    "{key}={value} is invalid; valid values: {}",
                    values.join(", ")
                ));
            }
        }
        Ok(cantera_core::blockstate::join(&self.id, &self.properties))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cantera_core::{version, BlockGrid, SizeSpec};
    use cantera_world::Template;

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
            entities: Vec::new(),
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

    fn paint(p: &mut Project, cell: IVec3, id: &str) -> Vec<IVec3> {
        let w = p.world.as_ref().unwrap();
        let e = w.plan_set(EditKind::Paint, &[(cell, BlockId::intern(id))]);
        p.edit(e)
    }

    fn name_at(p: &Project, cell: IVec3) -> String {
        p.world.as_ref().unwrap().get(cell).name().to_string()
    }

    fn counts(p: &mut Project) -> Vec<(String, u64)> {
        p.refresh_counts();
        p.counts.to_vec()
    }

    #[test]
    fn palette_change_keeps_edits() {
        let mut p = project_with(solid(2, STONE));
        paint(&mut p, IVec3::ZERO, DIRT);
        assert!(p.unsaved);
        let applied = p.apply(2, converted("a.stl", 4, solid(2, OAK), &[OAK, DIRT]));
        assert!(matches!(applied, Applied::Rebased));
        assert_eq!(name_at(&p, IVec3::ZERO), DIRT);
        assert_eq!(name_at(&p, IVec3::ONE), OAK);
        assert_eq!(p.history.len(), 1);
        assert!(p.notices.is_empty());
    }

    #[test]
    fn size_change_needs_confirmation_and_resets() {
        let mut p = project_with(solid(2, STONE));
        let a = Path::new("a.stl");
        assert_eq!(p.discards_edits(a, &model(8)), None, "no edits yet");
        paint(&mut p, IVec3::ZERO, DIRT);
        assert_eq!(p.discards_edits(a, &model(4)), None);
        assert_eq!(p.discards_edits(a, &model(8)), Some(1));
        assert_eq!(p.discards_edits(Path::new("b.stl"), &model(4)), Some(1));
        let applied = p.apply(2, converted("a.stl", 8, solid(4, STONE), &[STONE]));
        assert!(matches!(applied, Applied::Fresh));
        assert_eq!(p.world.as_ref().unwrap().edit_count(), 0);
        assert!(p.history.is_empty());
        assert!(!p.unsaved);
    }

    #[test]
    fn older_generation_does_not_replace_newer() {
        let mut p = Project::new(model(4), GridParams::default());
        p.apply(5, converted("a.stl", 4, solid(2, STONE), &[STONE]));
        let applied = p.apply(4, converted("a.stl", 4, solid(2, OAK), &[OAK]));
        assert!(matches!(applied, Applied::Ignored));
        assert_eq!(name_at(&p, IVec3::ZERO), STONE);
    }

    #[test]
    fn failure_keeps_last_grid() {
        let mut p = project_with(solid(2, STONE));
        p.fail(&CanteraError::TooLarge { cells: 5, limit: 4 });
        assert!(p.error.is_some());
        assert_eq!(name_at(&p, IVec3::ZERO), STONE);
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
        let cells = paint(&mut p, IVec3::ONE, DIRT);
        assert_eq!(cells, [IVec3::ONE]);
        assert_eq!(p.undo(), [IVec3::ONE]);
        assert_eq!(name_at(&p, IVec3::ONE), STONE);
        assert_eq!(p.redo(), [IVec3::ONE]);
        assert_eq!(name_at(&p, IVec3::ONE), DIRT);
        assert!(p.redo().is_empty());
    }

    #[test]
    fn edited_block_outside_palette_gets_notice() {
        let mut p = project_with(solid(2, STONE));
        paint(&mut p, IVec3::ZERO, GOLD);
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
        assert_eq!(counts(&mut p), [(DIRT.to_string(), 27)]);
        assert_eq!(p.history.len(), 1);
        p.undo();
        assert_eq!(counts(&mut p), [(STONE.to_string(), 27)]);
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

    fn export_to(p: &Project, path: &Path) {
        let Job::Export {
            world,
            mc,
            path: out,
            ..
        } = p.export_job(path.to_path_buf()).unwrap()
        else {
            unreachable!()
        };
        world
            .save(&out, mc, None, &cantera_core::report::NoReport)
            .unwrap();
    }

    #[test]
    fn export_matches_materialize() {
        let mut p = project_with(solid(3, STONE));
        let w = p.world.as_ref().unwrap();
        let e = w.plan_set(EditKind::Remove, &[(IVec3::ZERO, BlockId::AIR)]);
        p.edit(e);
        paint(&mut p, IVec3::ONE, GOLD);
        let m = p.world.as_ref().unwrap().materialize();
        assert!(m.counts().iter().any(|(id, _)| &*id.name() == GOLD));

        let dir = tempfile::tempdir().unwrap();
        for name in ["out.schem", "out.litematic"] {
            let path = dir.path().join(name);
            export_to(&p, &path);
            let t = Template::load(&path, IVec3::ZERO).unwrap();
            for y in 0..3 {
                for z in 0..3 {
                    for x in 0..3 {
                        let c = IVec3::new(x, y, z);
                        assert_eq!(t.cells().get(c), m.get(c), "{name} at {c}");
                    }
                }
            }
            assert_eq!(t.cells().counts(), m.counts(), "{name}");
        }
    }

    #[test]
    fn saved_project_comes_back_with_its_edits() {
        let mut p = project_with(solid(3, STONE));
        paint(&mut p, IVec3::ONE, GOLD);
        paint(&mut p, IVec3::new(2, 2, 2), DIRT);
        let file = p.to_file(Some(DIRT.into())).unwrap();
        assert!(matches!(&file.source, Source::Model { path, .. } if path == Path::new("a.stl")));

        let mut q = Project::new(model(8), GridParams::default());
        assert!(q.load_project(&file));
        assert_eq!(q.path.as_deref(), Some(Path::new("a.stl")));
        assert_eq!(q.model, model(4));
        let applied = q.apply(1, converted("a.stl", 4, solid(3, STONE), &[STONE]));
        assert!(matches!(applied, Applied::Fresh));
        assert_eq!(name_at(&q, IVec3::ONE), GOLD);
        assert_eq!(name_at(&q, IVec3::new(2, 2, 2)), DIRT);
        assert_eq!(name_at(&q, IVec3::ZERO), STONE);
        assert!(!q.unsaved, "just loaded");
        assert!(q.notices.is_empty());
        // The edits are applied once, not on every later conversion.
        let again = q.apply(2, converted("a.stl", 4, solid(3, STONE), &[STONE]));
        assert!(matches!(again, Applied::Rebased));
    }

    #[test]
    fn script_projects_are_not_opened_here() {
        let mut p = project_with(solid(2, STONE));
        let file = ProjectFile::new(
            Source::Script {
                path: "build.py".into(),
            },
            None,
            p.world.as_ref().unwrap(),
        );
        assert!(!p.load_project(&file));
        assert_eq!(p.path.as_deref(), Some(Path::new("a.stl")));
    }

    #[test]
    fn loading_replaces_even_the_same_model() {
        let mut p = project_with(solid(2, STONE));
        paint(&mut p, IVec3::ZERO, DIRT);
        let file = p.to_file(None).unwrap();
        paint(&mut p, IVec3::ONE, GOLD);
        p.load_project(&file);
        let applied = p.apply(2, converted("a.stl", 4, solid(2, STONE), &[STONE]));
        assert!(matches!(applied, Applied::Fresh));
        assert_eq!(name_at(&p, IVec3::ZERO), DIRT);
        assert_eq!(name_at(&p, IVec3::ONE), STONE, "the later edit is gone");
    }

    #[test]
    fn edits_outside_the_model_come_back_too() {
        let mut p = project_with(solid(2, STONE));
        paint(&mut p, IVec3::new(-5, -60, 7), GOLD);
        let file = p.to_file(None).unwrap();
        let mut q = Project::new(model(4), GridParams::default());
        q.load_project(&file);
        q.apply(1, converted("a.stl", 4, solid(2, STONE), &[STONE]));
        assert_eq!(name_at(&q, IVec3::new(-5, -60, 7)), GOLD);
        assert!(q.notices.is_empty());
    }

    #[test]
    fn mirror_center_is_the_middle_of_the_loaded_build() {
        let mut p = project_with(solid(3, STONE));
        assert_eq!(p.mirror_center, Vec3::ONE);
        paint(&mut p, IVec3::new(9, 0, 0), GOLD);
        assert_eq!(p.mirror_center, Vec3::ONE, "edits do not move it");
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
        paint(&mut p, IVec3::ZERO, DIRT);
        let exported = p.revision;
        paint(&mut p, IVec3::ONE, GOLD);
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
        paint(&mut p, IVec3::ZERO, DIRT);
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
        paint(&mut p, IVec3::ZERO, DIRT);
        let r1 = p.revision;
        p.undo();
        let r2 = p.revision;
        p.apply(2, converted("a.stl", 4, solid(2, OAK), &[OAK]));
        assert!(r0 < r1 && r1 < r2 && r2 < p.revision);
    }
}
