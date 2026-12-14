//! `.schem` and `.litematic` straight from the sections: a first pass
//! gathers the palette, a second one streams the cells layer by layer
//! through the NBT writer and parallel gzip. The dense array never exists.

use crate::block::BlockId;
use crate::entities;
use crate::geom::{local, section_key, IBox};
use crate::nbt::{NbtWriter, TAG_COMPOUND, TAG_END};
use crate::pargz::ParGzWriter;
use crate::section::{Section, SIDE};
use crate::world::World;
use cantera_core::blockstate::{base_id, properties};
use cantera_core::registry::BlockRegistry;
use cantera_core::version::{find, litematic_version, McVersion};
use cantera_core::{CanteraError, NoReport, OutputFormat, Report, Result, Stage, Warning};
use glam::{IVec3, UVec3};
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Minecraft's build height; taller builds still save, with a warning.
const WORLD_HEIGHT: u32 = 384;
/// Sponge schematic axes are unsigned shorts.
const MAX_SCHEM_AXIS: u32 = u16::MAX as u32;

pub struct SaveSummary {
    pub region: IBox,
    pub total_blocks: u64,
    /// Non-air blocks, most used first (ties by name).
    pub counts: Vec<(String, u64)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartInfo {
    pub path: PathBuf,
    pub region: IBox,
    pub blocks: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartsSummary {
    pub dir: PathBuf,
    pub parts: Vec<PartInfo>,
    pub total_blocks: u64,
}

/// What the first pass learns about a region.
struct Scan {
    /// Air first, then every block that is really in the region, by id.
    palette: Vec<BlockId>,
    /// Cells per palette entry.
    counts: Vec<u64>,
    index: FxHashMap<BlockId, u16>,
}

impl Scan {
    /// Cells that are not palette entry 0 (`minecraft:air`).
    fn filled(&self) -> u64 {
        self.counts[1..].iter().sum()
    }
}

fn scan(w: &World, region: &IBox) -> Result<Scan> {
    // Walks the sections that exist, not the ones the region spans: a
    // region far bigger than the build costs nothing, and what is not in
    // any section is air.
    let tally = w
        .sections
        .par_iter()
        .filter_map(|(&key, s)| Some((s, IBox::of_section(key).intersect(region)?)))
        .fold(FxHashMap::default, |mut acc, (s, r)| {
            match &**s {
                Section::Uniform(b) => *acc.entry(*b).or_insert(0u64) += r.volume(),
                Section::Paletted { palette, .. } => {
                    let mut n = vec![0u64; palette.len()];
                    for_each(&r, |p| n[s.palette_index(local(p))] += 1);
                    for (b, n) in palette.iter().zip(n) {
                        *acc.entry(*b).or_insert(0) += n;
                    }
                }
            }
            acc
        })
        .reduce(FxHashMap::default, |mut a, b| {
            for (k, v) in b {
                *a.entry(k).or_insert(0) += v;
            }
            a
        });
    let mut others: Vec<(BlockId, u64)> = tally
        .into_iter()
        .filter(|&(b, n)| b != BlockId::AIR && n > 0)
        .collect();
    others.sort();
    if others.len() + 1 > u16::MAX as usize {
        return Err(CanteraError::TooManyBlockStates {
            count: others.len() + 1,
        });
    }
    let filled: u64 = others.iter().map(|(_, n)| n).sum();
    let mut palette = vec![BlockId::AIR];
    let mut counts = vec![region.volume() - filled];
    for (b, n) in others {
        palette.push(b);
        counts.push(n);
    }
    let index = palette
        .iter()
        .enumerate()
        .map(|(i, &b)| (b, i as u16))
        .collect();
    Ok(Scan {
        palette,
        counts,
        index,
    })
}

fn for_each(b: &IBox, mut f: impl FnMut(IVec3)) {
    for y in b.min.y..=b.max.y {
        for z in b.min.z..=b.max.z {
            for x in b.min.x..=b.max.x {
                f(IVec3::new(x, y, z));
            }
        }
    }
}

/// Palette indices of the row `y`, `z` of `region`, walking the sections
/// it crosses.
fn fill_row(w: &World, region: &IBox, scan: &Scan, y: i32, z: i32, out: &mut [u16]) {
    let mut x = region.min.x;
    while x <= region.max.x {
        let p = IVec3::new(x, y, z);
        let end = (section_key(p).x * SIDE + (SIDE - 1)).min(region.max.x);
        let row = &mut out[(x - region.min.x) as usize..=(end - region.min.x) as usize];
        match w.sections.get(&section_key(p)).map(|s| &**s) {
            None => row.fill(0),
            Some(Section::Uniform(b)) => row.fill(scan.index[b]),
            Some(s @ Section::Paletted { palette, .. }) => {
                // Stale palette entries are in no cell; any index will do.
                let remap: Vec<u16> = palette
                    .iter()
                    .map(|b| scan.index.get(b).copied().unwrap_or(0))
                    .collect();
                for (i, cell) in row.iter_mut().enumerate() {
                    let q = IVec3::new(x + i as i32, y, z);
                    *cell = remap[s.palette_index(local(q))];
                }
            }
        }
        // `end` can be `i32::MAX`.
        let Some(next) = end.checked_add(1) else {
            break;
        };
        x = next;
    }
}

/// Streams the region one Y layer at a time to `sink`.
fn layers(
    w: &World,
    region: &IBox,
    scan: &Scan,
    report: &dyn Report,
    mut sink: impl FnMut(&[u16]) -> Result<()>,
) -> Result<()> {
    let size = region.size();
    let (width, length) = (size.x as usize, size.z as usize);
    let mut layer = vec![0u16; width * length];
    for (done, y) in (region.min.y..=region.max.y).enumerate() {
        if report.is_cancelled() {
            return Err(CanteraError::Cancelled);
        }
        report.progress(Stage::Export, done as u64, size.y as u64);
        layer
            .par_chunks_mut(width)
            .enumerate()
            .for_each(|(z, row)| fill_row(w, region, scan, y, region.min.z + z as i32, row));
        sink(&layer)?;
    }
    report.progress(Stage::Export, size.y as u64, size.y as u64);
    Ok(())
}

fn varint_len(v: usize) -> u64 {
    match v {
        0..=0x7F => 1,
        0x80..=0x3FFF => 2,
        _ => 3,
    }
}

fn check_schem(region: &IBox) -> Result<()> {
    let s = region.size();
    if let Some(axis) = [s.x, s.y, s.z].into_iter().find(|&a| a > MAX_SCHEM_AXIS) {
        return Err(CanteraError::TooLarge {
            cells: axis as u64,
            limit: MAX_SCHEM_AXIS as u64,
        });
    }
    // `BlockData` is one byte array, and its length is an `i32`.
    if region.volume() > i32::MAX as u64 {
        return Err(CanteraError::TooLarge {
            cells: region.volume(),
            limit: i32::MAX as u64,
        });
    }
    Ok(())
}

fn check_litematic(region: &IBox) -> Result<()> {
    if region.volume() > i32::MAX as u64 {
        return Err(CanteraError::TooLarge {
            cells: region.volume(),
            limit: i32::MAX as u64,
        });
    }
    Ok(())
}

fn schem_body(
    w: &World,
    region: &IBox,
    scan: &Scan,
    data_version: i32,
    out: impl Write,
    report: &dyn Report,
) -> Result<()> {
    let size = region.size();
    let data_len: u64 = scan
        .counts
        .iter()
        .enumerate()
        .map(|(i, n)| n * varint_len(i))
        .sum();
    let data_len = u32::try_from(data_len).map_err(|_| CanteraError::TooLarge {
        cells: data_len,
        limit: i32::MAX as u64,
    })?;
    let mut nbt = NbtWriter::new(ParGzWriter::new(out));
    nbt.begin_root("Schematic")?;
    nbt.int("Version", 2)?;
    nbt.int("DataVersion", data_version)?;
    nbt.short("Width", size.x as u16 as i16)?;
    nbt.short("Height", size.y as u16 as i16)?;
    nbt.short("Length", size.z as u16 as i16)?;
    nbt.int_array("Offset", &[0, 0, 0])?;
    nbt.int("PaletteMax", scan.palette.len() as i32)?;
    nbt.begin_compound("Palette")?;
    let mut names: Vec<(std::sync::Arc<str>, usize)> = scan
        .palette
        .iter()
        .enumerate()
        .map(|(i, b)| (b.name(), i))
        .collect();
    names.sort();
    for (name, i) in names {
        nbt.int(&name, i as i32)?;
    }
    nbt.end_compound()?;
    nbt.begin_byte_array("BlockData", data_len)?;
    let mut bytes = Vec::new();
    layers(w, region, scan, report, |layer| {
        bytes.clear();
        for &v in layer {
            let mut v = v as u32;
            while v >= 0x80 {
                bytes.push((v & 0x7F) as u8 | 0x80);
                v >>= 7;
            }
            bytes.push(v as u8);
        }
        Ok(nbt.bytes(&bytes)?)
    })?;
    let entities = w.entities(Some(region));
    if entities.is_empty() {
        nbt.begin_list("BlockEntities", TAG_END, 0)?;
    } else {
        nbt.begin_list("BlockEntities", TAG_COMPOUND, entities.len() as i32)?;
        for (p, v) in entities {
            nbt.element(&entities::to_schem(p - region.min, v))?;
        }
    }
    nbt.end_compound()?;
    nbt.finish()?.finish()?;
    Ok(())
}

/// Packs values contiguously, `bits` each; a value may straddle two longs.
struct Packer {
    bits: u32,
    cur: u64,
    used: u32,
    out: Vec<i64>,
}

impl Packer {
    fn push(&mut self, v: u64) {
        self.cur |= v << self.used;
        self.used += self.bits;
        if self.used >= 64 {
            self.out.push(self.cur as i64);
            self.used -= 64;
            self.cur = if self.used > 0 {
                v >> (self.bits - self.used)
            } else {
                0
            };
        }
    }
}

/// Largest side of a vanilla structure block's area.
pub const NBT_TILE_MAX: u32 = 48;

/// `region` cut into tiles of at most `max` blocks per axis: `(ix, iy, iz,
/// box)`, y outermost.
fn tiles_of(region: &IBox, max: UVec3) -> Vec<(u32, u32, u32, IBox)> {
    let size = region.size();
    let (nx, ny, nz) = (
        size.x.div_ceil(max.x),
        size.y.div_ceil(max.y),
        size.z.div_ceil(max.z),
    );
    let mut tiles = Vec::new();
    for iy in 0..ny {
        let y0 = region.min.y + (iy * max.y) as i32;
        let y1 = (y0 + max.y as i32 - 1).min(region.max.y);
        for iz in 0..nz {
            let z0 = region.min.z + (iz * max.z) as i32;
            let z1 = (z0 + max.z as i32 - 1).min(region.max.z);
            for ix in 0..nx {
                let x0 = region.min.x + (ix * max.x) as i32;
                let x1 = (x0 + max.x as i32 - 1).min(region.max.x);
                tiles.push((
                    ix,
                    iy,
                    iz,
                    IBox::new(IVec3::new(x0, y0, z0), IVec3::new(x1, y1, z1)),
                ));
            }
        }
    }
    tiles
}

/// One tile as a vanilla structure (`size`, `palette`, `blocks`), the format
/// structure blocks and datapacks load. Air is left out of `blocks`.
fn nbt_structure_body(
    w: &World,
    region: &IBox,
    scan: &Scan,
    data_version: i32,
    out: impl Write,
    report: &dyn Report,
) -> Result<()> {
    let size = region.size();
    let mut nbt = NbtWriter::new(ParGzWriter::new(out));
    nbt.begin_root("")?;
    nbt.int("DataVersion", data_version)?;
    nbt.int_list("size", &[size.x as i32, size.y as i32, size.z as i32])?;
    nbt.begin_list("palette", TAG_COMPOUND, scan.palette.len() as i32 - 1)?;
    for b in &scan.palette[1..] {
        let id = b.name();
        nbt.begin_list_compound()?;
        nbt.string("Name", base_id(&id))?;
        let props = properties(&id);
        if !props.is_empty() {
            nbt.begin_compound("Properties")?;
            for (k, v) in &props {
                nbt.string(k, v)?;
            }
            nbt.end_compound()?;
        }
        nbt.end_compound()?;
    }
    let tiles: FxHashMap<IVec3, &fastnbt::Value> = w.entities(Some(region)).into_iter().collect();
    nbt.begin_list("blocks", TAG_COMPOUND, scan.filled() as i32)?;
    let (width, min) = (size.x as usize, region.min);
    let mut y = 0i32;
    layers(w, region, scan, report, |layer| {
        for (i, &v) in layer.iter().enumerate() {
            if v == 0 {
                continue;
            }
            let (x, z) = ((i % width) as i32, (i / width) as i32);
            nbt.begin_list_compound()?;
            nbt.int("state", i32::from(v) - 1)?;
            nbt.int_list("pos", &[x, y, z])?;
            if let Some(data) = tiles.get(&(min + IVec3::new(x, y, z))) {
                nbt.value("nbt", data)?;
            }
            nbt.end_compound()?;
        }
        y += 1;
        Ok(())
    })?;
    nbt.begin_list("entities", TAG_END, 0)?;
    nbt.end_compound()?;
    nbt.finish()?.finish()?;
    Ok(())
}

fn litematic_body(
    w: &World,
    region: &IBox,
    scan: &Scan,
    mc: &McVersion,
    name: &str,
    out: impl Write,
    report: &dyn Report,
) -> Result<()> {
    let size = region.size().as_ivec3();
    let volume = region.volume();
    let bits = (usize::BITS - (scan.palette.len() - 1).leading_zeros()).max(2);
    let longs = (volume * bits as u64).div_ceil(64);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let (version, sub_version) = litematic_version(mc.data_version);

    let mut nbt = NbtWriter::new(ParGzWriter::new(out));
    let xyz = |nbt: &mut NbtWriter<_>, tag: &str, v: IVec3| -> std::io::Result<()> {
        nbt.begin_compound(tag)?;
        nbt.int("x", v.x)?;
        nbt.int("y", v.y)?;
        nbt.int("z", v.z)?;
        nbt.end_compound()
    };
    nbt.begin_root("")?;
    nbt.int("MinecraftDataVersion", mc.data_version)?;
    nbt.int("Version", version)?;
    nbt.int("SubVersion", sub_version)?;
    nbt.begin_compound("Metadata")?;
    nbt.string("Name", name)?;
    nbt.string("Author", "cantera")?;
    nbt.string("Description", "")?;
    nbt.int("RegionCount", 1)?;
    nbt.int("TotalBlocks", scan.filled() as i32)?;
    nbt.int("TotalVolume", volume as i32)?;
    xyz(&mut nbt, "EnclosingSize", size)?;
    nbt.long("TimeCreated", now)?;
    nbt.long("TimeModified", now)?;
    nbt.end_compound()?;
    nbt.begin_compound("Regions")?;
    nbt.begin_compound(name)?;
    xyz(&mut nbt, "Position", IVec3::ZERO)?;
    xyz(&mut nbt, "Size", size)?;
    nbt.begin_list("BlockStatePalette", TAG_COMPOUND, scan.palette.len() as i32)?;
    for b in &scan.palette {
        let id = b.name();
        nbt.begin_list_compound()?;
        nbt.string("Name", base_id(&id))?;
        let props = properties(&id);
        if !props.is_empty() {
            nbt.begin_compound("Properties")?;
            for (k, v) in &props {
                nbt.string(k, v)?;
            }
            nbt.end_compound()?;
        }
        nbt.end_compound()?;
    }
    nbt.begin_long_array("BlockStates", longs as u32)?;
    let mut packer = Packer {
        bits,
        cur: 0,
        used: 0,
        out: Vec::new(),
    };
    layers(w, region, scan, report, |layer| {
        for &v in layer {
            packer.push(v as u64);
        }
        nbt.longs(&packer.out)?;
        packer.out.clear();
        Ok(())
    })?;
    if packer.used > 0 {
        nbt.longs(&[packer.cur as i64])?;
    }
    nbt.begin_list("Entities", TAG_END, 0)?;
    let tiles = w.entities(Some(region));
    if tiles.is_empty() {
        nbt.begin_list("TileEntities", TAG_END, 0)?;
    } else {
        nbt.begin_list("TileEntities", TAG_COMPOUND, tiles.len() as i32)?;
        for (p, v) in tiles {
            nbt.element(&entities::to_litematic(p - region.min, v))?;
        }
    }
    for list in ["PendingBlockTicks", "PendingFluidTicks"] {
        nbt.begin_list(list, TAG_END, 0)?;
    }
    nbt.end_compound()?;
    nbt.end_compound()?;
    nbt.end_compound()?;
    nbt.finish()?.finish()?;
    Ok(())
}

/// Writes `region` of `w` as a gzipped Sponge Schematic v2.
pub fn write_schem(w: &World, region: &IBox, data_version: i32, out: impl Write) -> Result<()> {
    check_schem(region)?;
    let scan = scan(w, region)?;
    schem_body(w, region, &scan, data_version, out, &NoReport)
}

/// Writes `region` of `w` as a gzipped Litematica file with one region
/// called `name`.
pub fn write_litematic(
    w: &World,
    region: &IBox,
    mc: &McVersion,
    name: &str,
    out: impl Write,
) -> Result<()> {
    check_litematic(region)?;
    let scan = scan(w, region)?;
    litematic_body(w, region, &scan, mc, name, out, &NoReport)
}

impl World {
    /// Saves `region` (by default every block) to `path`; the format comes
    /// from the extension. The file is written next to `path` first and
    /// only then moved over it, so a failed save leaves any old file alone.
    pub fn save(
        &self,
        path: &Path,
        mc: &McVersion,
        region: Option<IBox>,
        report: &dyn Report,
    ) -> Result<SaveSummary> {
        let format = OutputFormat::from_path(path)?;
        let region = match region {
            Some(r) => r,
            None => self.bounds().ok_or(CanteraError::EmptyWorld)?,
        };
        match format {
            OutputFormat::Schem => check_schem(&region)?,
            OutputFormat::Litematic => check_litematic(&region)?,
        }
        let scan = scan(self, &region)?;
        let mut counts: Vec<(String, u64)> = scan
            .palette
            .iter()
            .zip(&scan.counts)
            .filter(|(b, _)| !b.is_air())
            .map(|(b, &n)| (b.name().to_string(), n))
            .collect();
        if counts.is_empty() {
            return Err(CanteraError::EmptyWorld);
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        if region.size().y > WORLD_HEIGHT {
            report.warn(Warning::ExceedsWorldHeight {
                height: region.size().y,
            });
        }
        for (id, _) in &counts {
            let Some(info) = BlockRegistry::bundled().get(id) else {
                continue;
            };
            if find(&info.added).is_ok_and(|v| v.data_version > mc.data_version) {
                report.warn(Warning::BlockNewerThanVersion {
                    id: base_id(id).to_string(),
                    added: info.added.clone(),
                });
            }
        }

        let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("build");
        let tmp = path.with_file_name(format!("{file_name}.tmp"));
        let written = (|| -> Result<()> {
            let mut file = BufWriter::new(std::fs::File::create(&tmp)?);
            match format {
                OutputFormat::Schem => {
                    schem_body(self, &region, &scan, mc.data_version, &mut file, report)?
                }
                OutputFormat::Litematic => {
                    let name = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("cantera");
                    litematic_body(self, &region, &scan, mc, name, &mut file, report)?
                }
            }
            file.into_inner().map_err(|e| e.into_error())?.sync_all()?;
            std::fs::rename(&tmp, path)?;
            Ok(())
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(SaveSummary {
            region,
            total_blocks: counts.iter().map(|(_, n)| n).sum(),
            counts,
        })
    }

    /// Splits `region` (by default every block) into vanilla structure files
    /// (`.nbt`, for structure blocks and datapacks) of at most `tile` blocks
    /// per side (48 at most, the structure block's own limit), skipping
    /// empty tiles. Files are named `<name>_<x>_<y>_<z>.nbt`.
    pub fn save_nbt_parts(
        &self,
        dir: &Path,
        name: &str,
        mc: &McVersion,
        tile: u32,
        region: Option<IBox>,
        report: &dyn Report,
    ) -> Result<PartsSummary> {
        if tile == 0 || tile > NBT_TILE_MAX {
            return Err(CanteraError::InvalidArgument(format!(
                "tile must be between 1 and {NBT_TILE_MAX} (a structure block cannot hold more), got {tile}"
            )));
        }
        let region = match region {
            Some(r) => r,
            None => self.bounds().ok_or(CanteraError::EmptyWorld)?,
        };
        let tiles = tiles_of(&region, UVec3::splat(tile));
        let clean_name = if name.is_empty() { "cantera" } else { name };
        let total = tiles.len() as u64;
        report.progress(Stage::Export, 0, total);
        let mut dir_created = false;
        let mut parts = Vec::new();
        let mut total_blocks = 0u64;
        for (idx, (ix, iy, iz, sub)) in tiles.into_iter().enumerate() {
            if report.is_cancelled() {
                return Err(CanteraError::Cancelled);
            }
            let scan = scan(self, &sub)?;
            let filled = scan.filled();
            if filled == 0 {
                report.progress(Stage::Export, (idx + 1) as u64, total);
                continue;
            }
            if !dir_created {
                std::fs::create_dir_all(dir)?;
                dir_created = true;
            }
            let stem = format!("{clean_name}_{ix}_{iy}_{iz}");
            let path = dir.join(format!("{stem}.nbt"));
            let tmp = dir.join(format!("{stem}.nbt.tmp"));
            let written = (|| -> Result<()> {
                let mut file = BufWriter::new(std::fs::File::create(&tmp)?);
                nbt_structure_body(self, &sub, &scan, mc.data_version, &mut file, &NoReport)?;
                file.into_inner().map_err(|e| e.into_error())?.sync_all()?;
                std::fs::rename(&tmp, &path)?;
                Ok(())
            })();
            if let Err(e) = written {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
            total_blocks += filled;
            parts.push(PartInfo {
                path,
                region: sub,
                blocks: filled,
            });
            report.progress(Stage::Export, (idx + 1) as u64, total);
        }
        if parts.is_empty() {
            return Err(CanteraError::EmptyWorld);
        }
        Ok(PartsSummary {
            dir: dir.to_path_buf(),
            parts,
            total_blocks,
        })
    }

    /// Splits `region` (by default every block) into tiles of at most
    /// `max_size` blocks along each axis and writes each non-empty tile as a
    /// `.litematic` file inside `dir`.
    pub fn save_parts(
        &self,
        dir: &Path,
        name: &str,
        mc: &McVersion,
        max_size: UVec3,
        region: Option<IBox>,
        report: &dyn Report,
    ) -> Result<PartsSummary> {
        if max_size.x == 0 || max_size.y == 0 || max_size.z == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "max_size axes must be positive",
            )
            .into());
        }
        let region = match region {
            Some(r) => r,
            None => self.bounds().ok_or(CanteraError::EmptyWorld)?,
        };
        let tiles = tiles_of(&region, max_size);
        let ny = region.size().y.div_ceil(max_size.y);

        let clean_name = if name.is_empty() { "cantera" } else { name };
        let total = tiles.len() as u64;
        report.progress(Stage::Export, 0, total);
        let mut dir_created = false;
        let mut parts = Vec::new();
        let mut total_blocks = 0u64;

        for (idx, (ix, iy, iz, sub)) in tiles.into_iter().enumerate() {
            if report.is_cancelled() {
                return Err(CanteraError::Cancelled);
            }
            check_litematic(&sub)?;
            let scan = scan(self, &sub)?;
            let filled = scan.filled();
            if filled == 0 {
                report.progress(Stage::Export, (idx + 1) as u64, total);
                continue;
            }
            if !dir_created {
                std::fs::create_dir_all(dir)?;
                dir_created = true;
            }
            let stem = if ny == 1 {
                format!("{clean_name}_{ix}_{iz}")
            } else {
                format!("{clean_name}_{ix}_{iy}_{iz}")
            };
            let path = dir.join(format!("{stem}.litematic"));
            let tmp = dir.join(format!("{stem}.litematic.tmp"));
            let written = (|| -> Result<()> {
                let mut file = BufWriter::new(std::fs::File::create(&tmp)?);
                litematic_body(self, &sub, &scan, mc, &stem, &mut file, &NoReport)?;
                file.into_inner().map_err(|e| e.into_error())?.sync_all()?;
                std::fs::rename(&tmp, &path)?;
                Ok(())
            })();
            if let Err(e) = written {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
            total_blocks += filled;
            parts.push(PartInfo {
                path,
                region: sub,
                blocks: filled,
            });
            report.progress(Stage::Export, (idx + 1) as u64, total);
        }

        if parts.is_empty() {
            return Err(CanteraError::EmptyWorld);
        }
        Ok(PartsSummary {
            dir: dir.to_path_buf(),
            parts,
            total_blocks,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::intern_unchecked;
    use cantera_core::blockstate::join;
    use cantera_core::version::find;
    use cantera_core::{CollectReport, NoReport};
    use fastnbt::Value;
    use flate2::read::MultiGzDecoder;
    use glam::UVec3;
    use std::collections::BTreeMap;
    use std::collections::HashMap;
    use std::io::Read;

    fn block(name: &str) -> BlockId {
        BlockId::parse(name).unwrap()
    }

    fn decode(bytes: &[u8]) -> Value {
        let mut raw = Vec::new();
        MultiGzDecoder::new(bytes).read_to_end(&mut raw).unwrap();
        fastnbt::from_bytes(&raw).unwrap()
    }

    fn compound(v: &Value) -> &HashMap<String, Value> {
        match v {
            Value::Compound(c) => c,
            other => panic!("not a compound: {other:?}"),
        }
    }

    fn int(v: &Value) -> i64 {
        match v {
            Value::Short(x) => *x as i64,
            Value::Int(x) => *x as i64,
            Value::Long(x) => *x,
            other => panic!("not an integer: {other:?}"),
        }
    }

    /// Cell names of a `.schem`, in `x + z*W + y*W*L` order.
    fn schem_cells(v: &Value) -> (UVec3, Vec<String>) {
        let c = compound(v);
        let size = UVec3::new(
            int(&c["Width"]) as u16 as u32,
            int(&c["Height"]) as u16 as u32,
            int(&c["Length"]) as u16 as u32,
        );
        let mut names = HashMap::new();
        for (name, i) in compound(&c["Palette"]) {
            names.insert(int(i) as usize, name.clone());
        }
        assert_eq!(int(&c["PaletteMax"]) as usize, names.len());
        let Value::ByteArray(data) = &c["BlockData"] else {
            panic!("BlockData")
        };
        let mut cells = Vec::new();
        let (mut v, mut shift) = (0usize, 0);
        for &b in data.iter() {
            v |= ((b as u8 & 0x7F) as usize) << shift;
            if b as u8 & 0x80 != 0 {
                shift += 7;
            } else {
                cells.push(names[&v].clone());
                v = 0;
                shift = 0;
            }
        }
        assert_eq!(cells.len() as u32, size.x * size.y * size.z);
        (size, cells)
    }

    /// Cell names of a single-region `.litematic`.
    fn litematic_cells(v: &Value) -> (UVec3, Vec<String>) {
        let regions = compound(&compound(v)["Regions"]);
        assert_eq!(regions.len(), 1);
        let r = compound(regions.values().next().unwrap());
        let s = compound(&r["Size"]);
        let size = UVec3::new(
            int(&s["x"]) as u32,
            int(&s["y"]) as u32,
            int(&s["z"]) as u32,
        );
        let Value::List(palette) = &r["BlockStatePalette"] else {
            panic!("palette")
        };
        let names: Vec<String> = palette
            .iter()
            .map(|e| {
                let e = compound(e);
                let Value::String(name) = &e["Name"] else {
                    panic!("Name")
                };
                let props: BTreeMap<String, String> = e
                    .get("Properties")
                    .map(|p| {
                        compound(p)
                            .iter()
                            .map(|(k, v)| match v {
                                Value::String(s) => (k.clone(), s.clone()),
                                _ => panic!("property"),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                join(name, &props)
            })
            .collect();
        let Value::LongArray(longs) = &r["BlockStates"] else {
            panic!("BlockStates")
        };
        let bits = (usize::BITS - (names.len() - 1).leading_zeros()).max(2) as u64;
        let n = (size.x * size.y * size.z) as u64;
        assert_eq!(longs.len() as u64, (n * bits).div_ceil(64));
        let cells = (0..n)
            .map(|i| {
                let start = i * bits;
                let (lo, off) = ((start / 64) as usize, start % 64);
                let mut v = (longs[lo] as u64) >> off;
                if off + bits > 64 {
                    v |= (longs[lo + 1] as u64) << (64 - off);
                }
                names[(v & ((1 << bits) - 1)) as usize].clone()
            })
            .collect();
        (size, cells)
    }

    /// Every field except the cells, palettes and timestamps.
    fn header(v: &Value) -> Value {
        match v {
            Value::Compound(c) => Value::Compound(
                c.iter()
                    .filter(|(k, _)| {
                        !matches!(
                            k.as_str(),
                            "Palette"
                                | "BlockData"
                                | "BlockStatePalette"
                                | "BlockStates"
                                | "TimeCreated"
                                | "TimeModified"
                        )
                    })
                    .map(|(k, v)| (k.clone(), header(v)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    fn worlds() -> Vec<(World, IBox)> {
        let mut out = Vec::new();
        // The 2×3×4 sample with block states.
        let size = UVec3::new(2, 3, 4);
        let palette = [
            "minecraft:air",
            "minecraft:stone",
            "minecraft:oak_stairs[facing=east,half=top]",
            "minecraft:oak_planks",
        ];
        let g = cantera_core::BlockGrid {
            size,
            palette: palette.iter().map(|s| s.to_string()).collect(),
            cells: (0..24).map(|i| (i % 4) as u16).collect(),
        };
        out.push((
            World::from_grid(&g, IVec3::ZERO),
            IBox::new(IVec3::ZERO, size.as_ivec3() - 1),
        ));
        // 40³ with 20 scattered blocks.
        let mut w = World::new();
        let ids = [block("stone"), block("dirt"), block("glass")];
        for i in 0..20 {
            let p = IVec3::new((i * 7) % 40, (i * 13) % 40, (i * 29) % 40);
            w.set(p, ids[i as usize % 3]);
        }
        out.push((w, IBox::new(IVec3::ZERO, IVec3::splat(39))));
        // Across negative coordinates, with a region wider than the blocks.
        let mut w = World::new();
        for i in 0..200 {
            let p = IVec3::new((i * 7) % 40 - 20, (i * 3) % 16 - 5, (i * 11) % 40 - 20);
            w.set(p, ids[(i % 3) as usize]);
        }
        out.push((
            w,
            IBox::new(IVec3::new(-22, -6, -21), IVec3::new(19, 12, 20)),
        ));
        out
    }

    #[test]
    fn schem_equals_core_writer() {
        for (w, region) in worlds() {
            let mut ours = Vec::new();
            write_schem(&w, &region, 4671, &mut ours).unwrap();
            let mut theirs = Vec::new();
            cantera_core::export::write_schem(&w.to_grid(&region).unwrap(), 4671, &mut theirs)
                .unwrap();
            let (ours, theirs) = (decode(&ours), decode(&theirs));
            assert_eq!(header(&ours), header(&theirs));
            assert_eq!(schem_cells(&ours), schem_cells(&theirs));
        }
    }

    #[test]
    fn litematic_equals_core_writer() {
        let mc = find("1.21.11").unwrap();
        for (w, region) in worlds() {
            let mut ours = Vec::new();
            write_litematic(&w, &region, mc, "test", &mut ours).unwrap();
            let mut theirs = Vec::new();
            cantera_core::export::write_litematic(
                &w.to_grid(&region).unwrap(),
                mc,
                "test",
                &mut theirs,
            )
            .unwrap();
            let (ours, theirs) = (decode(&ours), decode(&theirs));
            assert_eq!(header(&ours), header(&theirs));
            assert_eq!(litematic_cells(&ours), litematic_cells(&theirs));
        }
    }

    #[test]
    fn litematic_palette_over_256_entries_crosses_longs() {
        let mut w = World::new();
        for i in 0..300 {
            w.set(
                IVec3::new(i % 17, i / 17, 0),
                intern_unchecked(&format!("test:b{i}")),
            );
        }
        let region = w.bounds().unwrap();
        let mc = find("1.21.11").unwrap();
        let mut ours = Vec::new();
        write_litematic(&w, &region, mc, "big", &mut ours).unwrap();
        let mut theirs = Vec::new();
        cantera_core::export::write_litematic(&w.to_grid(&region).unwrap(), mc, "big", &mut theirs)
            .unwrap();
        assert_eq!(
            litematic_cells(&decode(&ours)),
            litematic_cells(&decode(&theirs))
        );
    }

    #[test]
    fn export_ignores_stale_palette_entries() {
        let mut w = World::new();
        w.set(IVec3::ZERO, block("stone"));
        w.set(IVec3::ONE, block("dirt"));
        w.set(IVec3::ONE, BlockId::AIR);
        let region = IBox::new(IVec3::ZERO, IVec3::ONE);
        let mut out = Vec::new();
        write_schem(&w, &region, 4671, &mut out).unwrap();
        let palette = compound(&compound(&decode(&out))["Palette"]).clone();
        let mut names: Vec<&String> = palette.keys().collect();
        names.sort();
        assert_eq!(names, ["minecraft:air", "minecraft:stone"]);
    }

    struct Counting(usize);
    impl Write for Counting {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0 += b.len();
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn errors_before_writing() {
        let mc = find("1.21.11").unwrap();
        let mut many = World::new();
        for i in 0..65_536 {
            many.set(
                IVec3::new(i % 256, 0, i / 256),
                intern_unchecked(&format!("test:s{i}")),
            );
        }
        let region = many.bounds().unwrap();
        let mut out = Counting(0);
        assert!(matches!(
            write_schem(&many, &region, 4671, &mut out),
            Err(CanteraError::TooManyBlockStates { .. })
        ));
        assert!(matches!(
            write_litematic(&many, &region, mc, "x", &mut out),
            Err(CanteraError::TooManyBlockStates { .. })
        ));

        let mut one = World::new();
        one.set(IVec3::ZERO, block("stone"));
        let long = IBox::new(IVec3::ZERO, IVec3::new(69_999, 0, 0));
        assert!(matches!(
            write_schem(&one, &long, 4671, &mut out),
            Err(CanteraError::TooLarge { .. })
        ));
        let huge = IBox::new(IVec3::ZERO, IVec3::new(1999, 383, 2999));
        assert!(matches!(
            write_litematic(&one, &huge, mc, "x", &mut out),
            Err(CanteraError::TooLarge { .. })
        ));
        // Each axis of a `.schem` fits, the volume of the data does not; the
        // check must come before a scan of billions of sections.
        let cube = IBox::new(IVec3::ZERO, IVec3::splat(65_534));
        assert!(matches!(
            write_schem(&one, &cube, 4671, &mut out),
            Err(CanteraError::TooLarge { .. })
        ));
        // Boxes whose axes do not fit an `i32`, either side of zero.
        let all = IBox::new(IVec3::splat(i32::MIN), IVec3::splat(i32::MAX));
        assert!(matches!(
            write_litematic(&one, &all, mc, "x", &mut out),
            Err(CanteraError::TooLarge { .. })
        ));
        assert!(matches!(
            write_schem(&one, &all, 4671, &mut out),
            Err(CanteraError::TooLarge { .. })
        ));
        assert_eq!(out.0, 0);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.schem");
        assert!(matches!(
            World::new().save(&path, mc, None, &NoReport),
            Err(CanteraError::EmptyWorld)
        ));
        assert!(!path.exists());
    }

    /// A region far bigger than the build costs only the build's sections,
    /// and the section next to `i32::MAX` does not overflow the row walk.
    #[test]
    fn sparse_world_in_a_wide_region_and_at_the_edge_of_i32() {
        let mut w = World::new();
        w.set(IVec3::new(-1_000, 0, 0), block("stone"));
        w.set(IVec3::new(1_000, 3, 0), block("dirt"));
        let region = IBox::new(IVec3::new(-2_000, 0, 0), IVec3::new(2_000, 3, 1));
        let (mut a, mut b) = (Vec::new(), Vec::new());
        write_schem(&w, &region, 4671, &mut a).unwrap();
        write_litematic(&w, &region, find("1.21.11").unwrap(), "x", &mut b).unwrap();
        let (_, cells) = schem_cells(&decode(&a));
        assert_eq!(cells.iter().filter(|c| *c != "minecraft:air").count(), 2);
        assert_eq!(cells[1_000], "minecraft:stone");

        let mut edge = World::new();
        let top = IVec3::new(i32::MAX, 0, 0);
        edge.set(top, block("stone"));
        edge.set(top - IVec3::new(2, 0, 0), block("dirt"));
        let region = IBox::new(top - IVec3::new(5, 0, 0), top);
        let mut out = Vec::new();
        write_schem(&edge, &region, 4671, &mut out).unwrap();
        let (size, cells) = schem_cells(&decode(&out));
        assert_eq!(size, UVec3::new(6, 1, 1));
        assert_eq!(cells[3], "minecraft:dirt");
        assert_eq!(cells[5], "minecraft:stone");
    }

    /// Asks every long stage to stop.
    struct Cancel;
    impl Report for Cancel {
        fn progress(&self, _: Stage, _: u64, _: u64) {}
        fn warn(&self, _: Warning) {}
        fn is_cancelled(&self) -> bool {
            true
        }
    }

    #[test]
    fn save_is_atomic() {
        let mc = find("1.21.11").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("build.schem");
        std::fs::write(&path, b"old contents").unwrap();
        let mut w = World::new();
        w.set(IVec3::ZERO, block("stone"));
        w.set(IVec3::new(70_000, 0, 0), block("stone"));
        assert!(w.save(&path, mc, None, &NoReport).is_err());
        let small = IBox::new(IVec3::ZERO, IVec3::splat(3));
        assert!(matches!(
            w.save(&path, mc, Some(small), &Cancel),
            Err(CanteraError::Cancelled)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"old contents");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(leftovers.len(), 1, "temp file left behind");

        let summary = w.save(&path, mc, Some(small), &NoReport).unwrap();
        assert_eq!(summary.total_blocks, 1);
        assert_eq!(summary.counts, [("minecraft:stone".to_string(), 1)]);
        assert_eq!(summary.region, small);
        let read = cantera_core::import::read_file(&path).unwrap();
        assert_eq!(read.grid.counts(), [("minecraft:stone".to_string(), 1)]);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn save_warns() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = World::new();
        w.set(IVec3::ZERO, block("stone"));
        w.set(IVec3::new(0, 399, 0), block("pale_oak_planks"));
        let report = CollectReport::default();
        w.save(
            &dir.path().join("a.litematic"),
            find("1.20").unwrap(),
            None,
            &report,
        )
        .unwrap();
        let warnings = report.warnings();
        assert!(warnings.contains(&Warning::ExceedsWorldHeight { height: 400 }));
        assert!(warnings.contains(&Warning::BlockNewerThanVersion {
            id: "minecraft:pale_oak_planks".into(),
            added: "1.21.2".into()
        }));
        assert!(!warnings.iter().any(
            |w| matches!(w, Warning::BlockNewerThanVersion { id, .. } if id == "minecraft:stone")
        ));
    }

    #[test]
    fn save_parts_splits_and_skips_empty_tiles() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = World::new();
        // Place blocks in corners (0, 0, 0) and (25, 0, 25); middle tiles are empty.
        w.set(IVec3::new(0, 0, 0), block("stone"));
        w.set(IVec3::new(1, 0, 0), block("stone"));
        w.set(IVec3::new(25, 0, 25), block("oak_planks"));
        let mc = find("1.21.4").unwrap();
        let summary = w
            .save_parts(
                dir.path(),
                "city",
                mc,
                UVec3::new(10, 384, 10),
                None,
                &NoReport,
            )
            .unwrap();
        assert_eq!(summary.total_blocks, 3);
        assert_eq!(summary.parts.len(), 2);
        assert_eq!(
            summary.parts[0].path.file_name().unwrap(),
            "city_0_0.litematic"
        );
        assert_eq!(summary.parts[0].blocks, 2);
        assert_eq!(
            summary.parts[1].path.file_name().unwrap(),
            "city_2_2.litematic"
        );
        assert_eq!(summary.parts[1].blocks, 1);

        // Verify each file loads cleanly as a valid .litematic
        let r0 = cantera_core::import::read_file(&summary.parts[0].path).unwrap();
        assert_eq!(r0.grid.counts(), [("minecraft:stone".to_string(), 2)]);
        let r1 = cantera_core::import::read_file(&summary.parts[1].path).unwrap();
        assert_eq!(r1.grid.counts(), [("minecraft:oak_planks".to_string(), 1)]);
    }

    fn nbt_parts(w: &World, tile: u32) -> (tempfile::TempDir, PartsSummary) {
        let dir = tempfile::tempdir().unwrap();
        let mc = find("1.21.4").unwrap();
        let s = w
            .save_nbt_parts(dir.path(), "casa", mc, tile, None, &NoReport)
            .unwrap();
        (dir, s)
    }

    #[test]
    fn nbt_parts_no_tile_exceeds_48() {
        let mut w = World::new();
        w.fill(
            &crate::shape::Cuboid(IBox::new(IVec3::ZERO, IVec3::new(99, 2, 49))),
            &crate::pattern::Pattern::Block(block("stone")),
        );
        let (_d, s) = nbt_parts(&w, 48);
        assert_eq!(s.parts.len(), 3 * 2);
        for p in &s.parts {
            let size = p.region.size();
            assert!(size.x <= 48 && size.y <= 48 && size.z <= 48, "{size:?}");
            let v = decode(&std::fs::read(&p.path).unwrap());
            let Value::List(sz) = &compound(&v)["size"] else {
                panic!("size is a list")
            };
            assert_eq!(sz.len(), 3);
        }
        assert_eq!(s.total_blocks, 100 * 3 * 50);
        let names: Vec<_> = s
            .parts
            .iter()
            .map(|p| p.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(names.contains(&"casa_0_0_0.nbt".to_string()));
        assert!(names.contains(&"casa_2_0_1.nbt".to_string()));
        let w2 = World::new();
        let dir = tempfile::tempdir().unwrap();
        let mc = find("1.21.4").unwrap();
        for bad in [0, 49] {
            let e = w
                .save_nbt_parts(dir.path(), "x", mc, bad, None, &NoReport)
                .unwrap_err()
                .to_string();
            assert!(e.contains("48"), "{e}");
        }
        assert!(matches!(
            w2.save_nbt_parts(dir.path(), "x", mc, 48, None, &NoReport),
            Err(CanteraError::EmptyWorld)
        ));
    }

    #[test]
    fn nbt_parts_skip_empty_tiles() {
        let mut w = World::new();
        w.set(IVec3::new(0, 0, 0), block("stone"));
        w.set(IVec3::new(130, 0, 0), block("stone"));
        let (_d, s) = nbt_parts(&w, 48);
        assert_eq!(s.parts.len(), 2, "the tiles between hold only air");
        assert!(s.parts.iter().all(|p| p.blocks == 1));
    }

    #[test]
    fn nbt_structure_has_vanilla_layout() {
        let mut w = World::new();
        w.set(IVec3::new(5, 3, 7), block("stone"));
        w.set(
            IVec3::new(6, 3, 7),
            block("oak_stairs[facing=north,half=bottom,shape=straight]"),
        );
        w.place_sign(
            IVec3::new(7, 3, 7),
            "oak_sign[rotation=4]",
            &["hola"],
            false,
            "black",
            find("1.21.4").unwrap().data_version,
        )
        .unwrap();
        let (_d, s) = nbt_parts(&w, 48);
        let v = decode(&std::fs::read(&s.parts[0].path).unwrap());
        let root = compound(&v);
        assert_eq!(
            root["DataVersion"],
            Value::Int(find("1.21.4").unwrap().data_version)
        );
        let Value::List(size) = &root["size"] else {
            panic!()
        };
        assert_eq!(size, &vec![Value::Int(3), Value::Int(1), Value::Int(1)]);
        let Value::List(palette) = &root["palette"] else {
            panic!()
        };
        assert_eq!(palette.len(), 3);
        let stairs = palette
            .iter()
            .map(compound)
            .find(|c| c["Name"] == Value::String("minecraft:oak_stairs".into()))
            .expect("stairs in the palette");
        assert_eq!(
            compound(&stairs["Properties"])["facing"],
            Value::String("north".into())
        );
        let Value::List(blocks) = &root["blocks"] else {
            panic!()
        };
        assert_eq!(blocks.len(), 3, "air is not listed");
        let with_nbt = blocks
            .iter()
            .map(compound)
            .filter(|b| b.contains_key("nbt"))
            .count();
        assert_eq!(with_nbt, 1, "the sign carries its block entity");
        assert!(
            compound(&blocks[0])["pos"]
                == Value::List(vec![Value::Int(0), Value::Int(0), Value::Int(0)])
        );
    }
}
