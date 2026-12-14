//! Writes a build straight into a Minecraft Java world folder: Anvil region
//! files (`region/r.<x>.<z>.mca`, 1.18+ chunk layout) and, when the folder is
//! not a world yet, a playable `level.dat`. Lighting is left out with
//! `isLightOn = 0` so Minecraft computes it on load.

use crate::block::BlockId;
use crate::entities;
use crate::nbt::{NbtWriter, TAG_COMPOUND, TAG_END, TAG_STRING};
use crate::section::{Section, SIDE, VOLUME};
use crate::world::World;
use cantera_core::blockstate::{base_id, properties};
use cantera_core::registry::BlockRegistry;
use cantera_core::version::{find, McVersion};
use cantera_core::{CanteraError, Report, Result, Stage, Warning};
use flate2::write::{GzEncoder, ZlibEncoder};
use flate2::Compression;
use glam::{IVec2, IVec3};
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Lowest and highest block y of the overworld in Minecraft 1.18+.
pub const MIN_Y: i32 = -64;
pub const MAX_Y: i32 = 319;
const MIN_SECTION_Y: i32 = MIN_Y >> 4; // -4
const MAX_SECTION_Y: i32 = MAX_Y >> 4; // 19
const SECTOR: usize = 4096;
const HEADER_BYTES: usize = SECTOR * 2;
const CHUNKS_PER_REGION: usize = 32 * 32;
const COMPRESSION_ZLIB: u8 = 2;

#[derive(Clone, Debug)]
pub struct WorldOptions {
    /// Added to every y before writing (a build made around y = 0 usually
    /// wants to be lifted to the ground level of the target world).
    pub y_offset: i32,
    pub biome: String,
    /// Copy the region files that will change to `region.backup-<time>`
    /// before touching them.
    pub backup: bool,
    /// Name for `level.dat` when the folder is a new world.
    pub level_name: String,
}

impl Default for WorldOptions {
    fn default() -> Self {
        WorldOptions {
            y_offset: 0,
            biome: "minecraft:plains".into(),
            backup: true,
            level_name: "cantera".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldSummary {
    pub folder: PathBuf,
    pub regions: usize,
    pub chunks: usize,
    pub blocks: u64,
    /// `true` when `level.dat` was created (the folder was not a world yet).
    pub created: bool,
    pub backup: Option<PathBuf>,
}

/// Index width for a section palette of `len` entries in the world format:
/// at least 4, and values never straddle two longs.
fn state_bits(len: usize) -> u32 {
    (usize::BITS - len.saturating_sub(1).leading_zeros()).max(4)
}

/// Packs `indices` at `bits` per entry without straddling longs.
fn pack(bits: u32, indices: impl Iterator<Item = usize>, count: usize) -> Vec<i64> {
    let per = (64 / bits) as usize;
    let mut out = vec![0i64; count.div_ceil(per)];
    for (i, v) in indices.enumerate() {
        out[i / per] |= (v as i64) << ((i % per) as u32 * bits);
    }
    out
}

/// One 16³ section as the palette of block ids and the packed indices
/// (empty when the palette has a single entry).
struct SectionData {
    y: i8,
    palette: Vec<BlockId>,
    data: Vec<i64>,
    non_air: u64,
}

fn encode_section(section: &Section, y: i8) -> Option<SectionData> {
    match section {
        Section::Uniform(b) => (!b.is_air()).then(|| SectionData {
            y,
            palette: vec![*b],
            data: Vec::new(),
            non_air: VOLUME as u64,
        }),
        Section::Paletted { .. } => {
            // Re-index by use, so stale palette entries do not leak out.
            let mut order: Vec<BlockId> = Vec::new();
            let mut slot: FxHashMap<BlockId, usize> = FxHashMap::default();
            let mut cells = Vec::with_capacity(VOLUME);
            let mut non_air = 0u64;
            for i in 0..VOLUME {
                let b = section.get(i);
                if !b.is_air() {
                    non_air += 1;
                }
                let k = *slot.entry(b).or_insert_with(|| {
                    order.push(b);
                    order.len() - 1
                });
                cells.push(k);
            }
            if non_air == 0 {
                return None;
            }
            if order.len() == 1 {
                return Some(SectionData {
                    y,
                    palette: order,
                    data: Vec::new(),
                    non_air,
                });
            }
            let bits = state_bits(order.len());
            let data = pack(bits, cells.into_iter(), VOLUME);
            Some(SectionData {
                y,
                palette: order,
                data,
                non_air,
            })
        }
    }
}

fn write_state(w: &mut NbtWriter<&mut Vec<u8>>, name: &str) -> std::io::Result<()> {
    let base = base_id(name);
    let props = properties(name);
    w.string("Name", base)?;
    if !props.is_empty() {
        w.begin_compound("Properties")?;
        for (k, v) in &props {
            w.string(k, v)?;
        }
        w.end_compound()?;
    }
    Ok(())
}

/// Computes `heights[z * 16 + x] = highest_y - MIN_Y + 1` (0 if column is empty).
fn chunk_heights(sections: &[(i32, &Section)]) -> [i32; 256] {
    let mut heights = [0i32; 256];
    // Walk sections top-down so the first non-air block in each column wins.
    let mut sorted: Vec<(i32, &Section)> = sections.to_vec();
    sorted.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
    let mut remaining = 256usize;
    for (sy, sec) in sorted {
        if remaining == 0 {
            break;
        }
        let base_y = sy * SIDE;
        match sec {
            Section::Uniform(b) => {
                if b.is_air() {
                    continue;
                }
                let h = (base_y + (SIDE - 1)) - MIN_Y + 1;
                for slot in &mut heights {
                    if *slot == 0 {
                        *slot = h;
                        remaining -= 1;
                    }
                }
            }
            Section::Paletted { .. } => {
                for ly in (0..SIDE).rev() {
                    let h = (base_y + ly) - MIN_Y + 1;
                    let y_off = (ly * SIDE * SIDE) as usize;
                    for lz in 0..SIDE {
                        let z_off = y_off + (lz * SIDE) as usize;
                        let col_row = (lz * SIDE) as usize;
                        for lx in 0..SIDE {
                            let col = col_row + lx as usize;
                            if heights[col] == 0 && !sec.get(z_off + lx as usize).is_air() {
                                heights[col] = h;
                                remaining -= 1;
                            }
                        }
                    }
                    if remaining == 0 {
                        break;
                    }
                }
            }
        }
    }
    heights
}

/// Shifts a chunk's sections vertically by `y_offset` when `y_offset % 16 != 0`.
/// Returns owned target sections within `MIN_SECTION_Y..=MAX_SECTION_Y` and
/// whether any non-air block was clipped outside `MIN_Y..=MAX_Y`.
fn shift_chunk_sections(
    sections: &[(i32, &Section)],
    y_offset: i32,
) -> (Vec<(i32, Section)>, bool) {
    let mut out: FxHashMap<i32, Section> = FxHashMap::default();
    let mut clipped = false;
    for &(sy, sec) in sections {
        let base_y = sy * SIDE;
        match sec {
            Section::Uniform(b) => {
                if b.is_air() {
                    continue;
                }
                for ly in 0..SIDE {
                    let wy = base_y + ly + y_offset;
                    if !(MIN_Y..=MAX_Y).contains(&wy) {
                        clipped = true;
                        continue;
                    }
                    let tsy = wy.div_euclid(SIDE);
                    let tly = wy.rem_euclid(SIDE);
                    let target = out.entry(tsy).or_insert(Section::Uniform(BlockId::AIR));
                    for lz in 0..SIDE {
                        for lx in 0..SIDE {
                            target.set(Section::index(lx, tly, lz), *b);
                        }
                    }
                }
            }
            Section::Paletted { .. } => {
                for ly in 0..SIDE {
                    let wy = base_y + ly + y_offset;
                    let in_bounds = (MIN_Y..=MAX_Y).contains(&wy);
                    let tsy = wy.div_euclid(SIDE);
                    let tly = wy.rem_euclid(SIDE);
                    for lz in 0..SIDE {
                        for lx in 0..SIDE {
                            let b = sec.get(Section::index(lx, ly, lz));
                            if b.is_air() {
                                continue;
                            }
                            if !in_bounds {
                                clipped = true;
                                continue;
                            }
                            let target = out.entry(tsy).or_insert(Section::Uniform(BlockId::AIR));
                            target.set(Section::index(lx, tly, lz), b);
                        }
                    }
                }
            }
        }
    }
    let mut vec: Vec<(i32, Section)> = out.into_iter().collect();
    vec.sort_unstable_by_key(|(y, _)| *y);
    (vec, clipped)
}

/// The NBT of one chunk (uncompressed) and its non-air block count.
fn encode_chunk(
    cx: i32,
    cz: i32,
    sections: &[(i32, &Section)],
    data_version: i32,
    biome: &str,
    entities: &[(IVec3, &fastnbt::Value)],
) -> std::io::Result<Option<(Vec<u8>, u64)>> {
    let mut encoded: Vec<SectionData> = sections
        .iter()
        .filter_map(|(y, s)| encode_section(s, *y as i8))
        .collect();
    if encoded.is_empty() {
        return Ok(None);
    }
    encoded.sort_unstable_by_key(|s| s.y);
    let blocks: u64 = encoded.iter().map(|s| s.non_air).sum();
    let heights = chunk_heights(sections);

    let mut buf = Vec::with_capacity(4096);
    let mut w = NbtWriter::new(&mut buf);
    w.begin_root("")?;
    w.int("DataVersion", data_version)?;
    w.int("xPos", cx)?;
    w.int("zPos", cz)?;
    w.int("yPos", MIN_SECTION_Y)?;
    w.string("Status", "minecraft:full")?;
    w.long("LastUpdate", 0)?;
    w.long("InhabitedTime", 0)?;
    w.byte("isLightOn", 0)?;

    w.begin_list("sections", TAG_COMPOUND, encoded.len() as i32)?;
    for s in &encoded {
        w.begin_list_compound()?;
        w.byte("Y", s.y)?;
        w.begin_compound("block_states")?;
        w.begin_list("palette", TAG_COMPOUND, s.palette.len() as i32)?;
        for b in &s.palette {
            w.begin_list_compound()?;
            write_state(&mut w, &b.name())?;
            w.end_compound()?;
        }
        if !s.data.is_empty() {
            w.begin_long_array("data", s.data.len() as u32)?;
            w.longs(&s.data)?;
        }
        w.end_compound()?;
        w.begin_compound("biomes")?;
        w.begin_list("palette", TAG_STRING, 1)?;
        w.list_string(biome)?;
        w.end_compound()?;
        w.end_compound()?;
    }

    // Heightmaps: 256 columns of 9 bits (7 per long), 37 longs.
    w.begin_compound("Heightmaps")?;
    let packed = pack(9, heights.iter().map(|&h| h as usize), 256);
    for name in ["MOTION_BLOCKING", "WORLD_SURFACE"] {
        w.begin_long_array(name, packed.len() as u32)?;
        w.longs(&packed)?;
    }
    w.end_compound()?;

    w.begin_list("block_entities", TAG_COMPOUND, entities.len() as i32)?;
    for (p, v) in entities {
        w.element(&entities::to_chunk(*p, v))?;
    }
    w.begin_list("block_ticks", TAG_COMPOUND, 0)?;
    w.begin_list("fluid_ticks", TAG_COMPOUND, 0)?;
    w.begin_compound("structures")?;
    w.begin_compound("starts")?;
    w.end_compound()?;
    w.begin_compound("References")?;
    w.end_compound()?;
    w.end_compound()?;
    w.end_compound()?;
    w.finish()?;
    Ok(Some((buf, blocks)))
}

fn zlib_compress(raw: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut enc = ZlibEncoder::new(Vec::with_capacity(raw.len() / 2), Compression::fast());
    enc.write_all(raw)?;
    enc.finish()
}

/// One raw chunk slot in a region file: `(timestamp_secs, framed_payload)`.
/// `framed_payload` already includes the 4-byte BE length, 1-byte compression
/// type, and compressed bytes (not yet padded to 4096 bytes).
struct RawChunkSlot {
    timestamp: u32,
    framed: Vec<u8>,
}

/// Reads existing chunks from an `.mca` file into a 1024-slot table.
fn read_existing_region(path: &Path) -> std::io::Result<Vec<Option<RawChunkSlot>>> {
    let mut slots: Vec<Option<RawChunkSlot>> = (0..CHUNKS_PER_REGION).map(|_| None).collect();
    let data = std::fs::read(path)?;
    if data.len() < HEADER_BYTES {
        return Ok(slots);
    }
    for i in 0..CHUNKS_PER_REGION {
        let loc = u32::from_be_bytes(data[i * 4..i * 4 + 4].try_into().unwrap());
        if loc == 0 {
            continue;
        }
        let offset = (loc >> 8) as usize;
        let sectors = (loc & 0xFF) as usize;
        if offset < 2 || sectors == 0 {
            continue;
        }
        let start = offset * SECTOR;
        if start + 5 > data.len() {
            continue;
        }
        let len = u32::from_be_bytes(data[start..start + 4].try_into().unwrap()) as usize;
        let end = (start + 4 + len).min(data.len());
        let ts = u32::from_be_bytes(data[SECTOR + i * 4..SECTOR + i * 4 + 4].try_into().unwrap());
        slots[i] = Some(RawChunkSlot {
            timestamp: ts,
            framed: data[start..end].to_vec(),
        });
    }
    Ok(slots)
}

/// Writes a complete `.mca` region file atomically via `.tmp` + rename.
fn write_region_file(path: &Path, slots: &[Option<RawChunkSlot>]) -> std::io::Result<()> {
    let mut locations = [0u8; SECTOR];
    let mut timestamps = [0u8; SECTOR];
    let mut body = Vec::new();
    let mut next_sector: u32 = 2;

    for (i, slot) in slots.iter().enumerate() {
        let Some(chunk) = slot else {
            continue;
        };
        let sectors = chunk.framed.len().div_ceil(SECTOR);
        if sectors > 255 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("chunk in slot {i} exceeds 1 MiB Anvil sector limit"),
            ));
        }
        let loc = (next_sector << 8) | (sectors as u32);
        locations[i * 4..i * 4 + 4].copy_from_slice(&loc.to_be_bytes());
        timestamps[i * 4..i * 4 + 4].copy_from_slice(&chunk.timestamp.to_be_bytes());
        body.extend_from_slice(&chunk.framed);
        let pad = sectors * SECTOR - chunk.framed.len();
        body.resize(body.len() + pad, 0);
        next_sector += sectors as u32;
    }

    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("region.mca");
    let tmp = path.with_file_name(format!("{name}.tmp"));
    let res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&locations)?;
        f.write_all(&timestamps)?;
        f.write_all(&body)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Generates a minimal, valid gzipped `level.dat` for a new Minecraft 1.18+
/// creative void world centered on `spawn`.
fn write_level_dat(
    path: &Path,
    mc: &McVersion,
    opts: &WorldOptions,
    spawn: IVec3,
    now_ms: i64,
) -> std::io::Result<()> {
    let mut raw = Vec::with_capacity(1024);
    let mut w = NbtWriter::new(&mut raw);
    w.begin_root("")?;
    w.begin_compound("Data")?;
    w.int("DataVersion", mc.data_version)?;
    w.int("version", 19133)?;
    w.begin_compound("Version")?;
    w.int("Id", mc.data_version)?;
    w.string("Name", mc.name)?;
    w.string("Series", "main")?;
    w.byte("Snapshot", 0)?;
    w.end_compound()?;
    w.string("LevelName", &opts.level_name)?;
    w.int("GameType", 1)?; // Creative
    w.byte("Difficulty", 2)?; // Normal
    w.byte("DifficultyLocked", 0)?;
    w.byte("hardcore", 0)?;
    w.byte("allowCommands", 1)?;
    w.byte("initialized", 1)?;
    w.long("LastPlayed", now_ms)?;
    w.long("Time", 0)?;
    w.long("DayTime", 6000)?;
    w.int("clearWeatherTime", 0)?;
    w.int("rainTime", 0)?;
    w.int("thunderTime", 0)?;
    w.byte("raining", 0)?;
    w.byte("thundering", 0)?;
    w.int("SpawnX", spawn.x)?;
    w.int("SpawnY", spawn.y)?;
    w.int("SpawnZ", spawn.z)?;
    w.float("SpawnAngle", 0.0)?;

    w.begin_compound("WorldGenSettings")?;
    w.byte("bonus_chest", 0)?;
    w.byte("generate_features", 0)?;
    w.long("seed", 0)?;
    w.begin_compound("dimensions")?;
    w.begin_compound("minecraft:overworld")?;
    w.string("type", "minecraft:overworld")?;
    w.begin_compound("generator")?;
    w.string("type", "minecraft:flat")?;
    w.begin_compound("settings")?;
    w.string("biome", &opts.biome)?;
    w.byte("features", 0)?;
    w.byte("lakes", 0)?;
    w.begin_list("layers", TAG_COMPOUND, 0)?;
    w.begin_list("structure_overrides", TAG_STRING, 0)?;
    w.end_compound()?; // settings
    w.end_compound()?; // generator
    w.end_compound()?; // minecraft:overworld
    w.end_compound()?; // dimensions
    w.end_compound()?; // WorldGenSettings

    w.begin_compound("DataPacks")?;
    w.begin_list("Enabled", TAG_STRING, 1)?;
    w.list_string("vanilla")?;
    w.begin_list("Disabled", TAG_END, 0)?;
    w.end_compound()?;

    w.begin_compound("GameRules")?;
    w.string("doDaylightCycle", "false")?;
    w.string("doWeatherCycle", "false")?;
    w.string("doMobSpawning", "false")?;
    w.end_compound()?;

    w.end_compound()?; // Data
    w.end_compound()?; // root
    w.finish()?;

    let tmp = path.with_file_name("level.dat.tmp");
    let res = (|| -> std::io::Result<()> {
        let file = std::fs::File::create(&tmp)?;
        let mut gz = GzEncoder::new(file, Compression::default());
        gz.write_all(&raw)?;
        let file = gz.finish()?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

fn now_unix() -> (u32, i64) {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    (dur.as_secs() as u32, dur.as_millis() as i64)
}

impl World {
    /// Writes this build directly into a Minecraft Java 1.18+ world folder
    /// (`region/r.<x>.<z>.mca`).
    ///
    /// If `folder` does not contain a `level.dat`, a new playable Creative
    /// void world is created there. If `folder` already has region files that
    /// will be modified and `opts.backup` is true, those files are copied to
    /// `region.backup-<timestamp>` first, and untouched chunks inside modified
    /// regions are preserved.
    pub fn save_world(
        &self,
        folder: &Path,
        mc: &McVersion,
        opts: &WorldOptions,
        report: &dyn Report,
    ) -> Result<WorldSummary> {
        let bounds = self.bounds().ok_or(CanteraError::EmptyWorld)?;
        let shifted_min_y = bounds.min.y.saturating_add(opts.y_offset);
        let shifted_max_y = bounds.max.y.saturating_add(opts.y_offset);
        if shifted_min_y < MIN_Y || shifted_max_y > MAX_Y {
            report.warn(Warning::ExceedsWorldHeight {
                height: bounds.size().y,
            });
        }

        // Warn about blocks newer than the target Minecraft version.
        let mut seen_blocks: FxHashMap<BlockId, ()> = FxHashMap::default();
        for s in self.sections.values() {
            match &**s {
                Section::Uniform(b) => {
                    if !b.is_air() {
                        seen_blocks.insert(*b, ());
                    }
                }
                Section::Paletted { palette, .. } => {
                    for &b in palette {
                        if !b.is_air() {
                            seen_blocks.insert(b, ());
                        }
                    }
                }
            }
        }
        let mut warned_bases: FxHashMap<String, ()> = FxHashMap::default();
        for b in seen_blocks.keys() {
            let id = b.name();
            let base = base_id(&id);
            if warned_bases.contains_key(base) {
                continue;
            }
            if let Some(info) = BlockRegistry::bundled().get(&id) {
                if find(&info.added).is_ok_and(|v| v.data_version > mc.data_version) {
                    warned_bases.insert(base.to_string(), ());
                    report.warn(Warning::BlockNewerThanVersion {
                        id: base.to_string(),
                        added: info.added.clone(),
                    });
                }
            }
        }

        // Group sections by chunk (cx, cz), then by region (rx, rz).
        let mut by_chunk: FxHashMap<IVec2, Vec<(i32, &Section)>> = FxHashMap::default();
        for (&key, sec) in &self.sections {
            by_chunk
                .entry(IVec2::new(key.x, key.z))
                .or_default()
                .push((key.y, sec));
        }

        // Block entities by chunk, at their final height.
        let mut ents_by_chunk: FxHashMap<IVec2, Vec<(IVec3, &fastnbt::Value)>> =
            FxHashMap::default();
        for (p, v) in self.entities(None) {
            let at = p + IVec3::new(0, opts.y_offset, 0);
            if (MIN_Y..=MAX_Y).contains(&at.y) {
                ents_by_chunk
                    .entry(IVec2::new(at.x >> 4, at.z >> 4))
                    .or_default()
                    .push((at, v));
            }
        }
        let ents_by_chunk = &ents_by_chunk;

        type ChunkSections<'a> = (IVec2, Vec<(i32, &'a Section)>);
        type EncodedSlot = (usize, Option<(Vec<u8>, u64)>);

        let mut by_region: FxHashMap<IVec2, Vec<ChunkSections<'_>>> = FxHashMap::default();
        for (chunk, secs) in by_chunk {
            let region = IVec2::new(chunk.x.div_euclid(32), chunk.y.div_euclid(32));
            by_region.entry(region).or_default().push((chunk, secs));
        }

        let region_dir = folder.join("region");
        std::fs::create_dir_all(&region_dir)?;

        let (now_secs, now_ms) = now_unix();

        // Back up any existing region files we are about to modify.
        let mut backup_dir: Option<PathBuf> = None;
        if opts.backup {
            let mut region_keys: Vec<IVec2> = by_region.keys().copied().collect();
            region_keys.sort_unstable_by_key(|r| (r.x, r.y));
            for r in region_keys {
                let mca = region_dir.join(format!("r.{}.{}.mca", r.x, r.y));
                if mca.is_file() {
                    let bdir = backup_dir
                        .get_or_insert_with(|| folder.join(format!("region.backup-{now_secs}")));
                    std::fs::create_dir_all(&*bdir)?;
                    std::fs::copy(&mca, bdir.join(format!("r.{}.{}.mca", r.x, r.y)))?;
                }
            }
        }

        let total_regions = by_region.len() as u64;
        let done_regions = AtomicU64::new(0);
        report.progress(Stage::Export, 0, total_regions);

        let regions_vec: Vec<(IVec2, Vec<ChunkSections<'_>>)> = by_region.into_iter().collect();

        let results: Result<Vec<(usize, u64)>> = regions_vec
            .into_par_iter()
            .map(|(reg, chunks)| {
                if report.is_cancelled() {
                    return Err(CanteraError::Cancelled);
                }
                let mca_path = region_dir.join(format!("r.{}.{}.mca", reg.x, reg.y));
                let mut slots = if mca_path.is_file() {
                    read_existing_region(&mca_path)?
                } else {
                    (0..CHUNKS_PER_REGION).map(|_| None).collect()
                };

                // Encode chunks in this region in parallel when there are many.
                let encoded_chunks: Result<Vec<EncodedSlot>> = chunks
                    .into_par_iter()
                    .map(|(chunk, secs)| {
                        if report.is_cancelled() {
                            return Err(CanteraError::Cancelled);
                        }
                        let slot_idx =
                            (chunk.x.rem_euclid(32) + chunk.y.rem_euclid(32) * 32) as usize;
                        let encoded = if opts.y_offset.rem_euclid(SIDE) == 0 {
                            let sy_off = opts.y_offset / SIDE;
                            let shifted: Vec<(i32, &Section)> = secs
                                .into_iter()
                                .filter_map(|(sy, s)| {
                                    let nsy = sy + sy_off;
                                    (MIN_SECTION_Y..=MAX_SECTION_Y)
                                        .contains(&nsy)
                                        .then_some((nsy, s))
                                })
                                .collect();
                            encode_chunk(
                                chunk.x,
                                chunk.y,
                                &shifted,
                                mc.data_version,
                                &opts.biome,
                                ents_by_chunk.get(&chunk).map_or(&[], |v| v.as_slice()),
                            )?
                        } else {
                            let (owned, _clipped) = shift_chunk_sections(&secs, opts.y_offset);
                            let refs: Vec<(i32, &Section)> =
                                owned.iter().map(|(y, s)| (*y, s)).collect();
                            encode_chunk(
                                chunk.x,
                                chunk.y,
                                &refs,
                                mc.data_version,
                                &opts.biome,
                                ents_by_chunk.get(&chunk).map_or(&[], |v| v.as_slice()),
                            )?
                        };
                        let framed = match encoded {
                            Some((nbt, count)) => {
                                let compressed = zlib_compress(&nbt)?;
                                let len = (compressed.len() + 1) as u32;
                                let mut buf = Vec::with_capacity(5 + compressed.len());
                                buf.extend_from_slice(&len.to_be_bytes());
                                buf.push(COMPRESSION_ZLIB);
                                buf.extend_from_slice(&compressed);
                                Some((buf, count))
                            }
                            None => None,
                        };
                        Ok((slot_idx, framed))
                    })
                    .collect();

                let mut written_chunks = 0usize;
                let mut written_blocks = 0u64;
                for (slot_idx, item) in encoded_chunks? {
                    if let Some((framed, count)) = item {
                        slots[slot_idx] = Some(RawChunkSlot {
                            timestamp: now_secs,
                            framed,
                        });
                        written_chunks += 1;
                        written_blocks += count;
                    }
                }

                if written_chunks > 0 {
                    write_region_file(&mca_path, &slots)?;
                }

                let done = done_regions.fetch_add(1, Ordering::Relaxed) + 1;
                report.progress(Stage::Export, done, total_regions);
                Ok((written_chunks, written_blocks))
            })
            .collect();

        let results = results?;
        let written_regions = results.iter().filter(|(c, _)| *c > 0).count();
        let written_chunks: usize = results.iter().map(|(c, _)| *c).sum();
        let written_blocks: u64 = results.iter().map(|(_, b)| *b).sum();

        if written_blocks == 0 {
            return Err(CanteraError::EmptyWorld);
        }

        let level_dat = folder.join("level.dat");
        let created = !level_dat.is_file();
        if created {
            let spawn_x = bounds.min.x + (bounds.max.x - bounds.min.x) / 2;
            let spawn_z = bounds.min.z + (bounds.max.z - bounds.min.z) / 2;
            let top = self.top_of(
                spawn_x,
                spawn_z,
                bounds.min.y,
                bounds.max.y,
                &crate::terrain::skip_set(&[]),
            );
            let surface_y = if top != crate::terrain::NO_HEIGHT {
                top + opts.y_offset + 1
            } else {
                shifted_max_y + 1
            }
            .clamp(MIN_Y, MAX_Y);
            let spawn = IVec3::new(spawn_x, surface_y, spawn_z);
            write_level_dat(&level_dat, mc, opts, spawn, now_ms)?;
        }

        Ok(WorldSummary {
            folder: folder.to_path_buf(),
            regions: written_regions,
            chunks: written_chunks,
            blocks: written_blocks,
            created,
            backup: backup_dir,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::IBox;
    use crate::pattern::Pattern;
    use crate::shape::Cuboid;
    use cantera_core::version::find;
    use cantera_core::{CollectReport, NoReport};
    use fastnbt::Value;
    use flate2::read::{GzDecoder, ZlibDecoder};
    use std::io::Read;

    fn block(name: &str) -> BlockId {
        BlockId::parse(name).unwrap()
    }

    fn read_chunk_nbt(mca: &Path, cx: i32, cz: i32) -> Value {
        let data = std::fs::read(mca).unwrap();
        let slot = (cx.rem_euclid(32) + cz.rem_euclid(32) * 32) as usize;
        let loc = u32::from_be_bytes(data[slot * 4..slot * 4 + 4].try_into().unwrap());
        assert_ne!(loc, 0, "chunk ({cx}, {cz}) missing from {}", mca.display());
        let offset = (loc >> 8) as usize * SECTOR;
        let len = u32::from_be_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
        assert_eq!(data[offset + 4], COMPRESSION_ZLIB);
        let mut raw = Vec::new();
        ZlibDecoder::new(&data[offset + 5..offset + 4 + len])
            .read_to_end(&mut raw)
            .unwrap();
        fastnbt::from_bytes(&raw).unwrap()
    }

    fn read_gzip_nbt(path: &Path) -> Value {
        let bytes = std::fs::read(path).unwrap();
        let mut raw = Vec::new();
        GzDecoder::new(&bytes[..]).read_to_end(&mut raw).unwrap();
        fastnbt::from_bytes(&raw).unwrap()
    }

    fn field<'a>(v: &'a Value, key: &str) -> &'a Value {
        match v {
            Value::Compound(m) => m.get(key).unwrap_or_else(|| panic!("missing key {key}")),
            other => panic!("expected compound, got {other:?}"),
        }
    }

    #[test]
    fn creates_new_world_with_level_dat_and_valid_chunk() {
        let mut w = World::new();
        let stone = block("minecraft:stone");
        let stairs = block("minecraft:oak_stairs[facing=east,half=top]");
        w.fill(
            &Cuboid(IBox::new(IVec3::new(0, 0, 0), IVec3::new(3, 2, 3))),
            &Pattern::Block(stone),
        );
        w.set(IVec3::new(1, 3, 1), stairs);

        let dir = tempfile::tempdir().unwrap();
        let mc = find("1.21.4").unwrap();
        let opts = WorldOptions {
            y_offset: 64,
            biome: "minecraft:meadow".into(),
            backup: true,
            level_name: "Mi Ciudad".into(),
        };
        let summary = w.save_world(dir.path(), mc, &opts, &NoReport).unwrap();
        assert!(summary.created);
        assert_eq!(summary.regions, 1);
        assert_eq!(summary.chunks, 1);
        assert_eq!(summary.blocks, 4 * 3 * 4 + 1);
        assert!(summary.backup.is_none());

        // Check level.dat
        let level = read_gzip_nbt(&dir.path().join("level.dat"));
        let data = field(&level, "Data");
        assert_eq!(field(data, "DataVersion"), &Value::Int(mc.data_version));
        assert_eq!(field(data, "LevelName"), &Value::String("Mi Ciudad".into()));
        assert_eq!(field(data, "GameType"), &Value::Int(1));
        assert_eq!(field(data, "SpawnX"), &Value::Int(1));
        assert_eq!(field(data, "SpawnY"), &Value::Int(68)); // y=3 + 64 + 1
        assert_eq!(field(data, "SpawnZ"), &Value::Int(1));

        // Check region/r.0.0.mca chunk (0, 0)
        let mca = dir.path().join("region").join("r.0.0.mca");
        assert_eq!(std::fs::metadata(&mca).unwrap().len() % SECTOR as u64, 0);
        let chunk = read_chunk_nbt(&mca, 0, 0);
        assert_eq!(field(&chunk, "DataVersion"), &Value::Int(mc.data_version));
        assert_eq!(field(&chunk, "xPos"), &Value::Int(0));
        assert_eq!(field(&chunk, "zPos"), &Value::Int(0));
        assert_eq!(field(&chunk, "yPos"), &Value::Int(-4));
        assert_eq!(
            field(&chunk, "Status"),
            &Value::String("minecraft:full".into())
        );
        assert_eq!(field(&chunk, "isLightOn"), &Value::Byte(0));

        // Check sections and block_states palette
        let Value::List(sections) = field(&chunk, "sections") else {
            panic!("sections not a list");
        };
        assert_eq!(sections.len(), 1);
        assert_eq!(field(&sections[0], "Y"), &Value::Byte(4)); // y=64..=67 -> section 4
        let bs = field(&sections[0], "block_states");
        let Value::List(palette) = field(bs, "palette") else {
            panic!("palette not a list");
        };
        assert_eq!(palette.len(), 3); // air, stone, oak_stairs
        let has_stairs = palette.iter().any(|entry| {
            field(entry, "Name") == &Value::String("minecraft:oak_stairs".into())
                && field(field(entry, "Properties"), "facing") == &Value::String("east".into())
                && field(field(entry, "Properties"), "half") == &Value::String("top".into())
        });
        assert!(has_stairs, "oak_stairs properties missing in palette");

        // Heightmaps: 37 longs, column (1, 1) has highest y=67 -> 67 - (-64) + 1 = 132.
        let hms = field(&chunk, "Heightmaps");
        let Value::LongArray(mb) = field(hms, "MOTION_BLOCKING") else {
            panic!("MOTION_BLOCKING not a long array");
        };
        assert_eq!(mb.len(), 37);
        let col_idx = 16 + 1; // z=1, x=1
        let val = ((mb[col_idx / 7] as u64) >> ((col_idx % 7) * 9)) & 0x1FF;
        assert_eq!(val, (67 - MIN_Y + 1) as u64);
    }

    #[test]
    fn non_aligned_y_offset_splits_sections_accurately() {
        let mut w = World::new();
        let gold = block("minecraft:gold_block");
        w.set(IVec3::new(0, 15, 0), gold); // with y_offset=5 -> y=20 (section 1, local y=4)

        let dir = tempfile::tempdir().unwrap();
        let mc = find("1.21.4").unwrap();
        let opts = WorldOptions {
            y_offset: 5,
            ..Default::default()
        };
        let summary = w.save_world(dir.path(), mc, &opts, &NoReport).unwrap();
        assert_eq!(summary.blocks, 1);

        let chunk = read_chunk_nbt(&dir.path().join("region/r.0.0.mca"), 0, 0);
        let Value::List(sections) = field(&chunk, "sections") else {
            panic!("sections not a list");
        };
        assert_eq!(sections.len(), 1);
        assert_eq!(field(&sections[0], "Y"), &Value::Byte(1));

        // Verify heightmap at (0, 0) is 20 - (-64) + 1 = 85.
        let Value::LongArray(ws) = field(field(&chunk, "Heightmaps"), "WORLD_SURFACE") else {
            panic!("WORLD_SURFACE not a long array");
        };
        assert_eq!((ws[0] as u64) & 0x1FF, (20 - MIN_Y + 1) as u64);
    }

    #[test]
    fn preserves_untouched_chunks_and_creates_backup() {
        let dir = tempfile::tempdir().unwrap();
        let mc = find("1.21.4").unwrap();

        // First write chunk (0, 0).
        let mut w1 = World::new();
        w1.set(IVec3::new(0, 64, 0), block("minecraft:stone"));
        let s1 = w1
            .save_world(dir.path(), mc, &WorldOptions::default(), &NoReport)
            .unwrap();
        assert!(s1.created);
        assert!(s1.backup.is_none());

        // Second write chunk (1, 0) in the same region r.0.0.mca.
        let mut w2 = World::new();
        w2.set(IVec3::new(16, 64, 0), block("minecraft:oak_planks"));
        let s2 = w2
            .save_world(dir.path(), mc, &WorldOptions::default(), &NoReport)
            .unwrap();
        assert!(!s2.created);
        let backup = s2.backup.expect("backup should be created");
        assert!(backup.join("r.0.0.mca").is_file());

        // Both chunk (0, 0) and chunk (1, 0) must now be readable in r.0.0.mca.
        let mca = dir.path().join("region/r.0.0.mca");
        let c0 = read_chunk_nbt(&mca, 0, 0);
        let c1 = read_chunk_nbt(&mca, 1, 0);
        assert_eq!(field(&c0, "xPos"), &Value::Int(0));
        assert_eq!(field(&c1, "xPos"), &Value::Int(1));
    }

    #[test]
    fn negative_coordinates_map_to_negative_regions() {
        let mut w = World::new();
        w.set(IVec3::new(-1, 64, -1), block("minecraft:diamond_block"));
        let dir = tempfile::tempdir().unwrap();
        let mc = find("1.21.4").unwrap();
        let summary = w
            .save_world(dir.path(), mc, &WorldOptions::default(), &NoReport)
            .unwrap();
        assert_eq!(summary.regions, 1);
        assert_eq!(summary.chunks, 1);
        let mca = dir.path().join("region/r.-1.-1.mca");
        assert!(mca.is_file());
        let chunk = read_chunk_nbt(&mca, -1, -1);
        assert_eq!(field(&chunk, "xPos"), &Value::Int(-1));
        assert_eq!(field(&chunk, "zPos"), &Value::Int(-1));
    }

    #[test]
    fn warns_when_blocks_exceed_world_height() {
        let mut w = World::new();
        w.set(IVec3::new(0, 319, 0), block("minecraft:stone"));
        w.set(IVec3::new(0, 320, 0), block("minecraft:stone"));
        let dir = tempfile::tempdir().unwrap();
        let mc = find("1.21.4").unwrap();
        let report = CollectReport::default();
        let summary = w
            .save_world(dir.path(), mc, &WorldOptions::default(), &report)
            .unwrap();
        assert_eq!(summary.blocks, 1);
        assert!(report
            .warnings()
            .iter()
            .any(|w| matches!(w, Warning::ExceedsWorldHeight { .. })));
    }

    #[test]
    fn anvil_region_contains_block_entity() {
        let mut w = World::new();
        w.fill(
            &Cuboid(IBox::new(IVec3::new(0, 0, 0), IVec3::new(3, 0, 3))),
            &Pattern::Block(block("minecraft:stone")),
        );
        w.place_sign(
            IVec3::new(1, 1, 2),
            "oak_sign[rotation=2]",
            &["Hola"],
            false,
            "black",
            4671,
        )
        .unwrap();
        w.place_barrel(IVec3::new(2, 1, 1), &[("bread", 3, 0)], 4671)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mc = find("1.21.11").unwrap();
        let opts = WorldOptions {
            y_offset: 64,
            ..WorldOptions::default()
        };
        w.save_world(dir.path(), mc, &opts, &NoReport).unwrap();
        let chunk = read_chunk_nbt(&dir.path().join("region").join("r.0.0.mca"), 0, 0);
        let Value::List(list) = field(&chunk, "block_entities") else {
            panic!("block_entities is not a list")
        };
        assert_eq!(list.len(), 2);
        let sign = list
            .iter()
            .find(|e| matches!(field(e, "id"), Value::String(s) if s == "minecraft:sign"))
            .unwrap();
        assert_eq!(field(sign, "x"), &Value::Int(1));
        assert_eq!(field(sign, "y"), &Value::Int(65));
        assert_eq!(field(sign, "z"), &Value::Int(2));
        assert!(matches!(field(sign, "front_text"), Value::Compound(_)));
        let barrel = list
            .iter()
            .find(|e| matches!(field(e, "id"), Value::String(s) if s == "minecraft:barrel"))
            .unwrap();
        assert_eq!(field(barrel, "x"), &Value::Int(2));
    }
}
