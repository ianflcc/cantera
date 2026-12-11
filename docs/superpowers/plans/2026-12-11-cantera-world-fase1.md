# cantera-world (Fase 1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A new crate `cantera-world` that stores huge Minecraft builds sparsely in 16³ sections, runs parallel shape/pattern operations on them, and streams them to `.schem` / `.litematic` without ever building the dense array. No Python yet.

**Architecture:** A process-wide interner turns validated block-state strings into `BlockId(u32)`. A `World` is a sparse `FxHashMap<IVec3, Arc<Section>>` keyed by section coordinates; a `Section` is either uniform (one block, O(1)) or paletted with power-of-two bit packing. Every bulk operation collects the touched section keys, processes them with `rayon`, and takes O(1) fast paths for fully covered sections. Export walks the region one Y layer at a time, writes NBT by hand into a writer that gzips fixed-size chunks in parallel (multi-member gzip). `cantera-core` gains the full block-state registry (`data/block_states.json`) the interner validates against.

**Tech Stack:** Rust 2021, glam 0.29, rayon, rustc-hash, strsim, flate2, fastnbt (tests only, to cross-check the hand-written NBT), criterion (benches).

**Spec:** `docs/superpowers/specs/2026-12-11-cantera-python-roadmap.md` (section "Fase 1").

## Global Constraints

- Work on `main`, one commit per task; no push. Commit messages end with the `Co-Authored-By` line.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` stay green after every task.
- `cantera convert` and `cantera-gui` keep working unchanged (the bridge is `World ↔ BlockGrid`, Task 6).
- Python never appears in this phase; the public Rust API is what Phase 2 will bind, so names are the ones Python will see: `World`, `BlockId`, `Pattern`, `fill`, `replace`, `line`, `clear`, `save`.
- Section side is 16; section index order inside a section is `x + z*16 + y*256`; export cell order is `x + z*W + y*W*L` (same as `BlockGrid`).
- Air is always `BlockId::AIR == BlockId(0)` and is palette index 0 in every export.
- Performance targets (release build, from the spec): `fill` of 100 million blocks < 1 s; export of 100 million blocks to `.litematic` < 10 s; world 2000×384×2000 with ground + 10 000 spheres < 500 MB as reported by `World::memory_bytes()`.

## Review Focus

- **Negative coordinates.** Agents build around 0,0 and go negative. Section key must be `p >> 4` (floor), not `p / 16`; `get`/`set`/`fill` across `x = -1 | 0` must behave like any other boundary. Tested in Tasks 4 and 5.
- **Files we write must reopen.** Parallel gzip produces multi-member files; `flate2::GzDecoder` reads only the first member, so cantera's own importer (and the GUI project loader) must switch to `MultiGzDecoder` or it would silently load a truncated schematic. Tested in Task 7.
- **Loosely written block names.** `stone`, `Minecraft:Stone`, `oak_stairs[ half=bottom , facing=north ]` must all intern to the same id as the canonical form; a typo must fail with a suggestion, not export an unknown block. Tested in Task 2.
- **Exports that cannot be represented.** More than 65 535 distinct states, a `.schem` axis over 65 535, a `.litematic` volume over `i32::MAX`, or an empty world must return an error before anything is written, and a failed `save` must leave any existing file untouched. Tested in Task 8.
- **Stale palette entries.** A section that once held a block and no longer does keeps it in its palette until `compact`; counts, bounds and export palettes must come from the data, not the palette. Tested in Tasks 3 and 8.
- **Determinism of `mix`.** Same seed ⇒ same world, regardless of rayon thread count or the order shapes touch sections. Tested in Task 5.

---

### Task 1: Full block-state registry in `cantera-core`

The current `data/blocks.json` lists only ~290 full-cube blocks with colors. Builds need every block (stairs, doors, torches…) and its properties.

**Files:**
- Create: `crates/cantera-core/src/registry.rs`
- Create: `data/block_states.json` (generated in step 6, committed)
- Modify: `crates/cantera-core/src/lib.rs` (module + re-exports), `crates/cantera-core/src/assets.rs` (`test_jar::Zip::blockstate(name, json)` helper), `crates/cantera-cli/src/main.rs` (`cantera blocks build`)

**Interfaces:**
- Produces:
  - `pub struct BlockInfo { pub id: String, pub added: String, pub properties: BTreeMap<String, Vec<String>> }` (values sorted, deduplicated)
  - `pub struct BlockRegistry { pub format: u32, pub generated_from: Vec<String>, pub blocks: Vec<BlockInfo> }` (blocks sorted by `id`, `format == 1`)
  - `impl BlockRegistry { pub fn bundled() -> &'static BlockRegistry; pub fn from_json(s: &str) -> Result<Self>; pub fn to_json(&self) -> Result<String>; pub fn get(&self, id: &str) -> Option<&BlockInfo> /* binary search, base id */ }`
  - `pub fn build_registry(jars: &[PathBuf], report: &dyn Report) -> Result<BlockRegistry>`
  - CLI: `cantera blocks build --jar <jar>... -o <file> [--force]`

- [ ] **Step 1: Write the failing tests** in `registry.rs`:
  - `properties_from_variants`: a fake jar whose `oak_stairs` blockstate has variants `"facing=east,half=bottom,shape=straight"` and `"facing=north,half=top,shape=inner_left"` gives `properties == {facing: [east, north], half: [bottom, top], shape: [inner_left, straight]}`.
  - `properties_from_multipart`: `oak_fence` with multipart `when` `{"north":"true"}`, `{"east":"true|false"}` and an `OR` list gives `north: [true]`, `east: [false, true]` (split on `|`, walk `OR`/`AND` arrays).
  - `variant_with_empty_key_has_no_properties`: `stone` with `{"variants":{"":…}}` → empty map.
  - `two_jars_added_is_oldest`: same rule as `colorgen` (`added` = oldest jar id containing the block; blocks missing from the newest jar are dropped).
  - `json_roundtrip_and_get`: `to_json` → `from_json` equal; `get("minecraft:oak_stairs[facing=east]")` finds `minecraft:oak_stairs`; `get("minecraft:nope")` is `None`; `format != 1` is a `Parse` error.
  - `bundled_has_common_blocks`: `bundled()` contains `minecraft:air`, `minecraft:stone`, `minecraft:oak_door` with `half: [lower, upper]` and `minecraft:torch`.

- [ ] **Step 2: Run** `cargo test -p cantera-core registry` — FAIL (module missing).

- [ ] **Step 3: Implement** `registry.rs`. Reuse `assets::{open_zip, Layers, BLOCKSTATES}` and `textures::jar_version`. `bundled()` parses `include_str!("../../../data/block_states.json")` once in a `OnceLock`. JSON layout mirrors `BlockTable::to_json` (one block per line so regenerations diff well). Air variants (`air`, `cave_air`, `void_air`) have no blockstate file in some jars — insert them explicitly with `added` = oldest jar.

- [ ] **Step 4: Run** `cargo test -p cantera-core registry` — PASS except `bundled_has_common_blocks` (data file not yet generated).

- [ ] **Step 5: Add the CLI subcommand** `Blocks { command: BlocksCommand::Build { jars, output, force } }`, same flags and overwrite rule as `colors build`.

- [ ] **Step 6: Generate the data file** from the local jars:
  Run: `cargo run -p cantera-cli -- blocks build --jar local/1.20.jar --jar local/1.21.11.jar --jar local/26.2.jar -o data/block_states.json`
  Expected: file with > 1000 blocks; `generated_from` = `["1.20","1.21.11","26.2"]`.

- [ ] **Step 7: Run** `cargo test --workspace` — PASS.

- [ ] **Step 8: Commit** `feat(core): full block-state registry and 'cantera blocks build'`.

> Note: with only three jars, `added` is coarse (a 1.21.4 block reads as `1.21.11`). That is why version checks are warnings, never errors (Task 8).

---

### Task 2: `cantera-world` crate and block interning

**Files:**
- Create: `crates/cantera-world/Cargo.toml` (deps: `cantera-core = { path = "../cantera-core" }`, `glam = "0.29"`, `rayon = "1"`, `rustc-hash = "2"`, `strsim = "0.11"`, `flate2 = "1"`; dev: `fastnbt = "2"`, `tempfile = "3"`, `criterion = "0.5"`)
- Create: `crates/cantera-world/src/lib.rs`, `crates/cantera-world/src/block.rs`
- Modify: `crates/cantera-core/src/error.rs` (new variant)

**Interfaces:**
- Consumes: `BlockRegistry::bundled()`, `blockstate::{base_id, properties, join, is_air}`.
- Produces:
  - `#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)] pub struct BlockId(pub(crate) u32)`; `impl BlockId { pub const AIR: BlockId; pub fn parse(id: &str) -> Result<BlockId>; pub fn name(self) -> Arc<str>; pub fn is_air(self) -> bool }`
  - `pub(crate) fn intern_unchecked(id: &str) -> BlockId` (canonicalizes, no registry check; for ids read from existing files)
  - `CanteraError::InvalidBlock { given: String, reason: String, suggestion: Option<String> }`, displayed as `invalid block "{given}": {reason}` plus `; did you mean {s}?` when there is a suggestion.

- [ ] **Step 1: Write the failing tests** in `block.rs`:
  - `loose_names_canonicalize`: `parse("stone")`, `parse("minecraft:stone")`, `parse(" Minecraft:Stone ")` are equal and `name()` is `"minecraft:stone"`.
  - `state_order_and_spaces_do_not_matter`: `oak_stairs[ half=bottom , facing=north ]` == `minecraft:oak_stairs[facing=north,half=bottom]`.
  - `air_is_zero`: `parse("air") == BlockId::AIR`; `parse("cave_air").is_air()`.
  - `typo_suggests`: `parse("stone_brick")` → `InvalidBlock` with `suggestion == Some("minecraft:stone_bricks")` (Jaro-Winkler over registry ids, best ≥ 0.85).
  - `bad_property_value_fails`: `oak_stairs[facing=up]` → `InvalidBlock`, reason names the allowed values `east, north, south, west`.
  - `unknown_property_key_is_allowed`: `oak_stairs[waterlogged=true]` parses (the registry, built from models, does not list every key).
  - `interning_is_shared_across_threads`: 8 threads parsing the same 50 ids get identical `BlockId`s.

- [ ] **Step 2: Run** `cargo test -p cantera-world block` — FAIL.

- [ ] **Step 3: Implement.** Interner: `static INTERNER: OnceLock<RwLock<(Vec<Arc<str>>, FxHashMap<Arc<str>, u32>)>>`, pre-seeded with `minecraft:air` at 0; read-lock fast path, write-lock on miss. Canonical form: trim, lowercase, add `minecraft:` when there is no `:`, then `join(base, properties)`.

- [ ] **Step 4: Run** `cargo test -p cantera-world block` — PASS.

- [ ] **Step 5: Commit** `feat(world): new crate with validated block interning`.

---

### Task 3: `Section`

**Files:**
- Create: `crates/cantera-world/src/section.rs`

**Interfaces:**
- Consumes: `BlockId`.
- Produces:
  - `pub(crate) const SIDE: i32 = 16; pub(crate) const VOLUME: usize = 4096;`
  - `#[derive(Clone)] pub(crate) enum Section { Uniform(BlockId), Paletted { palette: Vec<BlockId>, bits: u8, data: Box<[u64]> } }`
  - `impl Section { fn get(&self, i: usize) -> BlockId; fn set(&mut self, i: usize, b: BlockId); fn compact(&mut self); fn counts(&self) -> Vec<(BlockId, u32)> /* from data, not palette */; fn is_air(&self) -> bool; fn replace_all(&mut self, from: BlockId, to: BlockId); fn memory_bytes(&self) -> usize; fn index(x: i32, y: i32, z: i32) -> usize /* local 0..16 */ }`

Bits by palette length: 2 → 1, ≤4 → 2, ≤16 → 4, ≤256 → 8, else 16 (power-of-two widths, so a value never straddles two `u64`s).

- [ ] **Step 1: Write the failing tests:**
  - `uniform_becomes_paletted_on_first_different_set` (bits 1, `get` of the other 4095 cells unchanged).
  - `bits_grow_at_3_5_17_257_entries`.
  - `matches_a_dense_model`: 20 000 xorshift-random `set`s with 300 distinct ids against a `[BlockId; 4096]` model; every `get` equal.
  - `compact_drops_stale_entries_and_returns_to_uniform`: set one cell to stone then back to air → `counts()` has only air before compact, `compact()` yields `Uniform(AIR)`.
  - `replace_all_rewrites_palette_without_touching_data`: works for `Uniform` and `Paletted`; if `to` is already in the palette the two entries merge.
  - `uniform_is_tiny`: `Section::Uniform(..).memory_bytes() <= 64`; a 2-block paletted section `<= 1024`.

- [ ] **Step 2: Run** `cargo test -p cantera-world section` — FAIL.
- [ ] **Step 3: Implement.** Palette lookup is a linear scan (palettes are small in practice); `set` repacks to the next width when the palette is full.
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(world): paletted 16³ sections`.

---

### Task 4: `World` storage and geometry types

**Files:**
- Create: `crates/cantera-world/src/geom.rs`, `crates/cantera-world/src/world.rs`

**Interfaces:**
- Consumes: `Section`.
- Produces:
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct IBox { pub min: IVec3, pub max: IVec3 }` (inclusive); `IBox::new(a, b)` sorts corners; `size() -> UVec3`, `volume() -> u64`, `contains(p)`, `intersect(&IBox) -> Option<IBox>`, `union(&IBox) -> IBox`, `sections() -> impl Iterator<Item = IVec3>` (section keys it touches).
  - `pub(crate) fn section_key(p: IVec3) -> IVec3 /* p >> 4 */`, `pub(crate) fn local(p: IVec3) -> usize`.
  - `#[derive(Clone, Default)] pub struct World { pub(crate) sections: FxHashMap<IVec3, Arc<Section>> }`
  - `impl World { pub fn new() -> Self; pub fn get(&self, p: IVec3) -> BlockId; pub fn set(&mut self, p: IVec3, b: BlockId); pub fn set_many(&mut self, cells: &[(IVec3, BlockId)]); pub fn bounds(&self) -> Option<IBox> /* non-air only */; pub fn counts(&self) -> Vec<(BlockId, u64)> /* non-air, most used first, ties by name */; pub fn total_blocks(&self) -> u64; pub fn memory_bytes(&self) -> usize; pub fn compact(&mut self) /* parallel; drops all-air sections */ }`
  - `pub(crate) fn update_sections(&mut self, keys: impl IntoIterator<Item = IVec3>, f: impl Fn(IVec3, &mut Section) + Sync)`: removes those entries, runs `f` in parallel with `Arc::make_mut` (absent ⇒ `Uniform(AIR)`), reinserts the ones that are not `Uniform(AIR)`. Every bulk op in Task 5 goes through it.

- [ ] **Step 1: Write the failing tests:**
  - `section_key_floors_negatives`: `section_key((-1, -16, -17)) == (-1, -1, -2)`; `local((-1, 0, 0)) == 15`.
  - `get_set_across_zero`: set at `x = -1` and `x = 0` land in different sections, both read back.
  - `bounds_ignore_air_and_stale_palette`: set a block then reset it to air → `bounds() == None`.
  - `set_many_matches_set`: 100 000 random cells via `set_many` == the same via `set` (compare every `get`).
  - `counts_sorted_most_used_first`.
  - `compact_removes_empty_sections`: after clearing everything `sections.len() == 0` and `memory_bytes()` small.
  - `ibox_sections_cover_negative_ranges`: `IBox::new((-17,0,0),(16,0,0)).sections()` yields x keys `-2, -1, 0, 1`.

- [ ] **Step 2: Run** `cargo test -p cantera-world world geom` — FAIL.
- [ ] **Step 3: Implement.** `set_many` groups cells by section key, then `update_sections`.
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(world): sparse world of sections`.

---

### Task 5: Shapes, patterns and parallel operations

**Files:**
- Create: `crates/cantera-world/src/shape.rs`, `crates/cantera-world/src/pattern.rs`, `crates/cantera-world/src/ops.rs`

**Interfaces:**
- Consumes: `World::update_sections`, `IBox`, `BlockId`.
- Produces:
  - `pub enum Coverage { None, Partial, Full }`
  - `pub trait Shape: Sync { fn bounds(&self) -> IBox; fn contains(&self, p: IVec3) -> bool; fn coverage(&self, b: &IBox) -> Coverage { Coverage::Partial } }`
  - Shapes (a block is inside when its center `p + 0.5` is): `Cuboid(IBox)`; `Ellipsoid { center: DVec3, radii: DVec3 }` with `Ellipsoid::sphere(center: IVec3, r: f64)` (center at the block center); `Cylinder { base: IVec3, axis: Axis, radius: f64, length: i32 }` (`Axis::{X, Y, Z}`, base block center on the axis); `Prism { points: Vec<IVec2> /* XZ polygon */, y: RangeInclusive<i32> }` (even-odd rule).
  - `Cuboid`, `Ellipsoid` and `Cylinder` override `coverage` exactly (convex: `Full` when all 8 corner block centers are inside, `None` when the box misses the bounds or, for the round ones, the nearest point of the box is outside).
  - `#[derive(Clone)] pub enum Pattern { Block(BlockId), Mix { entries: Vec<(BlockId, u32)>, seed: u64 } }`; `pub fn mix(entries: &[(BlockId, u32)], seed: u64) -> Result<Pattern>` (error on empty list or all-zero weights); `fn at(&self, p: IVec3) -> BlockId` = weighted pick by a hash of `(p, seed)` (SplitMix64 of the packed coordinates), so the result never depends on thread order.
  - `impl World { pub fn fill(&mut self, s: &dyn Shape, pat: &Pattern); pub fn fill_hollow(&mut self, b: IBox, pat: &Pattern) /* 6 faces */; pub fn clear(&mut self, s: &dyn Shape); pub fn replace(&mut self, s: &dyn Shape, from: BlockId, to: &Pattern); pub fn line(&mut self, a: IVec3, b: IVec3, pat: &Pattern) /* 3D Bresenham, both ends included */ }`
  - Fast paths: `fill` with `Pattern::Block` on a `Full` section ⇒ `Section::Uniform`; `replace` with `Pattern::Block` on a `Full` section ⇒ `Section::replace_all`.

- [ ] **Step 1: Write the failing tests** (`ops.rs`, each compares against a brute-force loop over the shape's bounds using `contains`):
  - `sphere_matches_brute_force` (r = 10, center `(-3, 5, 7)`, crosses negative and section boundaries); also counts `4/3·π·r³` within 3 %.
  - `cylinder_each_axis_matches_brute_force`, `prism_l_shape_matches_brute_force`, `ellipsoid_matches_brute_force`.
  - `full_sections_become_uniform`: `fill(Cuboid 0..=63)` ⇒ all 64 sections `Uniform`, `memory_bytes() < 64 * 64`.
  - `fill_hollow_leaves_inside_empty`: a 10³ hollow box has `10³ − 8³` blocks.
  - `replace_only_touches_from`; `replace_full_section_uses_palette_swap` (section stays `Uniform`).
  - `line_endpoints_and_length`: `(0,0,0)→(10,3,-4)` has 11 blocks, includes both ends, each step moves ≤ 1 per axis.
  - `mix_is_deterministic_and_weighted`: same seed ⇒ identical worlds, also when run inside a `rayon::ThreadPoolBuilder::new().num_threads(1)` pool vs the default pool; 70/20/10 weights over 100 000 cells within ±2 %; `mix(&[], 1)` errors.
  - `clear_returns_to_empty`: fill a sphere then `clear` the same sphere ⇒ `bounds() == None`.

- [ ] **Step 2: Run** `cargo test -p cantera-world ops` — FAIL.
- [ ] **Step 3: Implement** all ops on top of `update_sections`; per section, classify with `coverage`, then fast path or per-cell `contains` over the section ∩ bounds.
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(world): shapes, mix patterns and parallel fill/replace/line`.

---

### Task 6: Bridge to `BlockGrid`

**Files:**
- Create: `crates/cantera-world/src/grid.rs`

**Interfaces:**
- Consumes: `cantera_core::BlockGrid`, `intern_unchecked`.
- Produces: `impl World { pub fn from_grid(g: &BlockGrid, origin: IVec3) -> World; pub fn to_grid(&self, region: &IBox) -> Result<BlockGrid> }` (`to_grid` errors with `TooLarge` above `cantera_core::grid::MAX_CELLS`; palette[0] is air; palette order = first appearance in cell order).

- [ ] **Step 1: Write the failing tests:** `grid_roundtrip` (export test grid 2×3×4 with three blocks and a grid with block states, at origin `(-5, 0, 3)`, back to equal grid); `to_grid_rejects_huge_regions`; `from_grid_keeps_unknown_ids` (a modded id `foo:bar` survives the roundtrip).
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(world): convert to and from BlockGrid`.

---

### Task 7: Streaming NBT writer and parallel gzip

**Files:**
- Create: `crates/cantera-world/src/nbt.rs`, `crates/cantera-world/src/pargz.rs`
- Modify: `crates/cantera-core/src/import.rs:45`, `crates/cantera-core/src/export/mod.rs:93`, `crates/cantera-core/tests/pipeline.rs:73`, `crates/cantera-gui/src/state.rs:591` (`GzDecoder` → `MultiGzDecoder`)

**Interfaces:**
- Produces:
  - `pub(crate) struct NbtWriter<W: Write>` with `new(w)`, `begin_root(name)`, `begin_compound(name)`, `end_compound()`, `int(name, i32)`, `short(name, i16)`, `long(name, i64)`, `string(name, &str)`, `int_array(name, &[i32])`, `begin_long_array(name, len: u32)` + `longs(&[i64])`, `begin_byte_array(name, len: u32)` + `bytes(&[u8])`, `begin_list(name, elem_tag: u8, len: i32)`, `finish() -> io::Result<W>`. Lengths are declared up front so arrays can be streamed.
  - `pub(crate) struct ParGzWriter<W: Write>`: buffers 4 MiB blocks, compresses each as an independent gzip member in parallel (rayon, at most `2 × threads` blocks in flight), writes members in order; `finish() -> io::Result<W>`.

- [ ] **Step 1: Write the failing tests:**
  - `nbt_matches_fastnbt`: a struct with every tag used (compound, int, short, long, string, int array, long array, byte array, empty list of compounds) written with `NbtWriter` is byte-identical to `fastnbt::to_bytes_with_opts(.., root_name)`.
  - `pargz_roundtrip`: 20 MiB of xorshift bytes through `ParGzWriter`, read back with `MultiGzDecoder`, equal; output is more than one gzip member.
  - In core: `import_reads_multi_member_gzip`: a `.schem` from `write_schem`, decompressed and recompressed as two concatenated members, imports to the same grid.
- [ ] **Step 2: Run** — FAIL.
- [ ] **Step 3: Implement** and switch the four decoders.
- [ ] **Step 4: Run** `cargo test --workspace` — PASS.
- [ ] **Step 5: Commit** `feat(world): streaming NBT and parallel gzip; read multi-member gzip everywhere`.

---

### Task 8: Streaming `.schem` / `.litematic` export and `save`

**Files:**
- Create: `crates/cantera-world/src/export.rs`
- Modify: `crates/cantera-core/src/report.rs` (new warning), `crates/cantera-core/src/error.rs` (new variant)

**Interfaces:**
- Consumes: `NbtWriter`, `ParGzWriter`, `World`, `IBox`, `McVersion`, `litematic_version`, `BlockRegistry::get(..).added`.
- Produces:
  - `pub fn write_schem(w: &World, region: &IBox, data_version: i32, out: impl Write) -> Result<()>`
  - `pub fn write_litematic(w: &World, region: &IBox, mc: &McVersion, name: &str, out: impl Write) -> Result<()>`
  - `pub struct SaveSummary { pub region: IBox, pub total_blocks: u64, pub counts: Vec<(String, u64)> }`
  - `impl World { pub fn save(&self, path: &Path, mc: &McVersion, region: Option<IBox>, report: &dyn Report) -> Result<SaveSummary> }` — region defaults to `bounds()`; writes to `<path>.tmp` in the same directory, renames over `path` on success, deletes the temp file on error.
  - `Warning::BlockNewerThanVersion { id: String, added: String }` ("{id} was added in {added}; it may not exist in the target version"); `CanteraError::EmptyWorld` ("there are no blocks to save").
- Fields and values match `cantera-core`'s writers exactly (`Version` 2, `Offset [0,0,0]`, Litematica `Author "cantera"`, `RegionCount 1`, same metadata names).

Algorithm: pass 1 (parallel over sections in the region) gathers the region palette (air first, then the other ids sorted by `BlockId`), non-air count and, for `.schem`, the total varint byte length (indices ≥ 128 take 2 bytes, ≥ 16 384 take 3). Pass 2 goes Y layer by Y layer: build the layer's `W×L` palette indices in parallel over Z rows, then push them through a bit packer (`.litematic`, carrying the partial `u64` across layers) or varint encoder (`.schem`).

- [ ] **Step 1: Write the failing tests** (decode with `MultiGzDecoder` + `fastnbt`, compare **block names per cell**, not raw indices, against `cantera_core::export::{write_schem, write_litematic}` of `to_grid` of the same region):
  - `schem_equals_core_writer` and `litematic_equals_core_writer` on: the 2×3×4 sample, a 40×40×40 world with 20 random blocks, and a region spanning negative coordinates.
  - `litematic_palette_over_256_entries_crosses_longs` (300 distinct states).
  - `export_ignores_stale_palette_entries`: a block set then removed does not appear in the file palette.
  - `errors_before_writing`: 65 536 distinct states → error; `.schem` region 70 000 long → error; `.litematic` volume > `i32::MAX` → error; empty world `save` → `EmptyWorld`; in every case the output writer received 0 bytes.
  - `save_is_atomic`: an existing file with known contents survives a failing `save`, and no `.tmp` file is left; a successful `save` replaces it.
  - `save_warns`: a 400-tall world warns `ExceedsWorldHeight`; saving `minecraft:pale_oak_planks` (bundled `added = "1.21.11"`) for 1.20 warns `BlockNewerThanVersion`.
- [ ] **Step 2: Run** `cargo test -p cantera-world export` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace` — PASS.
- [ ] **Step 5: Commit** `feat(world): streaming schem/litematic export and atomic save`.

---

### Task 9: Benchmarks, acceptance test and CI

**Files:**
- Create: `crates/cantera-world/benches/world.rs` (`[[bench]] name = "world", harness = false`), `crates/cantera-world/tests/big_world.rs`, `crates/cantera-world/examples/sample_build.rs`
- Modify: `.github/workflows/ci.yml`, `README.md` (short "cantera-world" section for contributors)

**Interfaces:**
- Consumes: everything above.

- [ ] **Step 1: Benchmarks** (criterion): `fill_cuboid_100m` (1000×100×1000, single block), `fill_mix_100m`, `spheres_10k` (r 4–12), `set_many_1m_random`, `replace_100m`, `export_litematic_100m` and `export_schem_100m` into `io::sink()`.
- [ ] **Step 2: Run** `cargo bench -p cantera-world` and record the numbers in the commit message. Targets: `fill_cuboid_100m` < 1 s, each export < 10 s. If a target is missed, profile and fix before continuing; do not relax the target.
- [ ] **Step 3: Acceptance test** `big_world` (`#[ignore]`, run in release): 2000×384×2000 bounds, ground `fill` y 0..=3 with a `mix`, 10 000 seeded spheres (r 4–12, `mix` of 3 blocks) ⇒ assert `memory_bytes() < 500 * 1024 * 1024`; `save` a 300×120×300 sub-region to `.litematic` and `.schem` in a temp dir and read both back through `cantera_core::import::read_file` with identical counts. Print timings.
- [ ] **Step 4: Run** `cargo test -p cantera-world --release -- --ignored big_world` — PASS.
- [ ] **Step 5: Example** `sample_build` writes `local/world-sample.litematic` and `.schem` (a small castle: hollow walls with `mix`, round towers with `Cylinder`, a dome `Ellipsoid`, stairs with `facing`). **Manual check by Ian:** both load in Litematica and WorldEdit on 1.21.11 and look right (stairs oriented, no missing blocks).
- [ ] **Step 6: CI**: add to `ci.yml` after Test: `cargo test -p cantera-world --release -- --ignored` and `cargo bench -p cantera-world -- --quick` (compiles and runs benches briefly; timings are reported, not asserted).
- [ ] **Step 7: Run** fmt, clippy and `cargo test --workspace` — PASS.
- [ ] **Step 8: Commit** `test(world): benchmarks, big-world acceptance test, sample build, CI`.

---

## Phase 1 done when

- All tasks committed, CI green on Windows, Linux and macOS.
- Benchmarks meet the targets in Global Constraints.
- `big_world` passes and Ian confirmed the sample build in Litematica and WorldEdit.

**Deviation from the roadmap, on purpose:** the roadmap's "Terminado cuando" asks Litematica to load the whole 2000×384×2000 world; a single 1.5-billion-cell region is beyond what Litematica handles comfortably, so the full world is checked for memory and the in-game check uses a 300×120×300 sub-region. Splitting huge exports into several files stays in Phase 8.
