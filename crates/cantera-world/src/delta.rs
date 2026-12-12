//! Sending a world to another process section by section: each side keeps
//! an xxh3 hash per section of what it holds, and a [`Delta`] carries only
//! the sections whose hash differs. Blocks travel by name, since ids are
//! only meaningful inside one process.

use crate::block::{self, BlockId};
use crate::section::Section;
use crate::world::World;
use cantera_core::blockstate::is_air;
use cantera_core::{CanteraError, Result};
use glam::IVec3;
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::borrow::Cow;
use std::sync::Arc;
use xxhash_rust::xxh3::xxh3_64;

/// One section as sent: a uniform section is one palette name with
/// `bits = 0` and no data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawSection {
    pub key: IVec3,
    /// Hash of `bits`, `palette` and `data` (see [`World::section_hashes`]).
    pub hash: u64,
    pub palette: Vec<Arc<str>>,
    pub bits: u8,
    pub data: Vec<u64>,
}

/// The sections that changed since a [`Known`], and the ones that are gone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Delta {
    pub changed: Vec<RawSection>,
    pub removed: Vec<IVec3>,
}

/// Section hashes one side holds, by section key.
pub type Known = FxHashMap<IVec3, u64>;

/// Interned names and their air flags, read under one lock.
struct Names {
    names: Vec<Arc<str>>,
    air: Vec<bool>,
}

impl Names {
    fn new() -> Self {
        let names = block::names();
        let air = names.iter().map(|n| is_air(n)).collect();
        Names { names, air }
    }

    fn empty(&self, s: &Section) -> bool {
        s.all(|b| self.air[b.0 as usize])
    }

    fn name(&self, b: BlockId) -> &Arc<str> {
        &self.names[b.0 as usize]
    }
}

/// `s` in a form whose palette length fits a `u16`: stale entries can
/// push a palette to 65536, and compacting leaves at most 4096.
fn sendable(s: &Section) -> Cow<'_, Section> {
    match s {
        Section::Paletted { palette, .. } if palette.len() > u16::MAX as usize => {
            let mut c = s.clone();
            c.compact();
            Cow::Owned(c)
        }
        _ => Cow::Borrowed(s),
    }
}

/// `(bits, palette, data)` of a section, uniform as 0 bits and no data.
fn parts(s: &Section) -> (u8, &[BlockId], &[u64]) {
    match s {
        Section::Uniform(b) => (0, std::slice::from_ref(b), &[]),
        Section::Paletted {
            palette,
            bits,
            data,
        } => (*bits, palette, data),
    }
}

/// xxh3 of `bits` (u8), the palette count (u16 LE), each name as its
/// length (u16 LE) and bytes, then the data words (LE).
fn hash<'a>(
    bits: u8,
    names: impl ExactSizeIterator<Item = &'a str>,
    data: &[u64],
    buf: &mut Vec<u8>,
) -> u64 {
    buf.clear();
    buf.push(bits);
    buf.extend((names.len() as u16).to_le_bytes());
    for n in names {
        buf.extend((n.len() as u16).to_le_bytes());
        buf.extend(n.as_bytes());
    }
    for w in data {
        buf.extend(w.to_le_bytes());
    }
    xxh3_64(buf)
}

fn section_hash(names: &Names, s: &Section, buf: &mut Vec<u8>) -> u64 {
    let s = sendable(s);
    let (bits, palette, data) = parts(&s);
    hash(bits, palette.iter().map(|&b| &**names.name(b)), data, buf)
}

impl World {
    /// The hash of every section that holds a non-air block. Equal
    /// hashes mean equal sections; the reverse need not hold, since the
    /// hash covers the representation (palette order, stale entries).
    pub fn section_hashes(&self) -> Known {
        let names = Names::new();
        self.sections
            .par_iter()
            .filter(|(_, s)| !names.empty(s))
            .map_init(Vec::new, |buf, (&k, s)| (k, section_hash(&names, s, buf)))
            .collect()
    }

    /// What a side holding `known` lacks: the sections it does not have
    /// or has with another hash, and its keys that are now empty.
    pub fn delta_since(&self, known: &Known) -> Delta {
        let names = Names::new();
        let changed = self
            .sections
            .par_iter()
            .filter(|(_, s)| !names.empty(s))
            .map_init(Vec::new, |buf, (&key, s)| {
                let s = sendable(s);
                let h = section_hash(&names, &s, buf);
                if known.get(&key) == Some(&h) {
                    return None;
                }
                let (bits, palette, data) = parts(&s);
                Some(RawSection {
                    key,
                    hash: h,
                    palette: palette.iter().map(|&b| names.name(b).clone()).collect(),
                    bits,
                    data: data.to_vec(),
                })
            })
            .flatten()
            .collect();
        let mut removed: Vec<IVec3> = known
            .par_iter()
            .map(|(&k, _)| k)
            .filter(|k| self.sections.get(k).is_none_or(|s| names.empty(s)))
            .collect();
        removed.sort_unstable_by_key(|k| k.to_array());
        Delta { changed, removed }
    }

    /// Applies `d`: checks and translates every section first (names
    /// through [`BlockId::parse`]), and only then changes the world, so on
    /// an error it is left as it was. Returns the keys it touched.
    pub fn apply_delta(&mut self, d: &Delta) -> Result<Vec<IVec3>> {
        let mut ids: FxHashMap<&str, BlockId> = FxHashMap::default();
        for raw in &d.changed {
            for n in &raw.palette {
                if !ids.contains_key(&**n) {
                    ids.insert(n, BlockId::parse(n)?);
                }
            }
        }
        let built = d
            .changed
            .par_iter()
            .map(|raw| {
                let palette = raw.palette.iter().map(|n| ids[&**n]).collect();
                let data = raw.data.clone().into_boxed_slice();
                Section::from_raw(palette, raw.bits, data)
                    .map(|s| (raw.key, s))
                    .map_err(|e| bad(format!("section {}: {e}", raw.key)))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut touched = Vec::with_capacity(d.removed.len() + built.len());
        for &k in &d.removed {
            self.insert_raw_section(k, Section::Uniform(BlockId::AIR));
            touched.push(k);
        }
        for (k, s) in built {
            self.insert_raw_section(k, s);
            touched.push(k);
        }
        touched.sort_unstable_by_key(|k| k.to_array());
        touched.dedup();
        Ok(touched)
    }
}

fn bad(msg: String) -> CanteraError {
    CanteraError::Parse {
        format: "section delta".into(),
        msg,
    }
}

fn put_key(out: &mut Vec<u8>, k: IVec3) {
    for c in k.to_array() {
        out.extend(c.to_le_bytes());
    }
}

/// Writes `d` as: `u32 n; n × [i32 x, i32 y, i32 z, u64 hash, u8 bits,
/// u16 npal, npal × (u16 len, utf8), u32 nwords, nwords × u64];
/// u32 nremoved; nremoved × [i32 x, i32 y, i32 z]`, all little-endian.
pub fn encode_delta(d: &Delta, out: &mut Vec<u8>) {
    let size: usize = d
        .changed
        .iter()
        .map(|r| 27 + r.palette.iter().map(|n| 2 + n.len()).sum::<usize>() + 8 * r.data.len())
        .sum();
    out.reserve(8 + size + 12 * d.removed.len());
    out.extend((d.changed.len() as u32).to_le_bytes());
    for r in &d.changed {
        put_key(out, r.key);
        out.extend(r.hash.to_le_bytes());
        out.push(r.bits);
        out.extend((r.palette.len() as u16).to_le_bytes());
        for n in &r.palette {
            out.extend((n.len() as u16).to_le_bytes());
            out.extend(n.as_bytes());
        }
        out.extend((r.data.len() as u32).to_le_bytes());
        for w in &r.data {
            out.extend(w.to_le_bytes());
        }
    }
    out.extend((d.removed.len() as u32).to_le_bytes());
    for &k in &d.removed {
        put_key(out, k);
    }
}

/// Writes `k` as `u32 n; n × [i32 x, i32 y, i32 z, u64 hash]` (LE).
pub fn encode_known(k: &Known, out: &mut Vec<u8>) {
    out.reserve(4 + 20 * k.len());
    out.extend((k.len() as u32).to_le_bytes());
    for (&key, &h) in k {
        put_key(out, key);
        out.extend(h.to_le_bytes());
    }
}

/// Little-endian reads that fail instead of running past the end.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.0.len() < n {
            return Err(bad(format!("{} bytes missing", n - self.0.len())));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into().unwrap())
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn key(&mut self) -> Result<IVec3> {
        let mut c = [0i32; 3];
        for v in &mut c {
            *v = i32::from_le_bytes(self.array()?);
        }
        Ok(IVec3::from_array(c))
    }

    /// A `u32` count of items at least `min` bytes each, refused when
    /// the bytes left cannot hold that many.
    fn count(&mut self, min: usize) -> Result<usize> {
        let n = self.u32()? as usize;
        if n.saturating_mul(min) > self.0.len() {
            return Err(bad(format!("{n} items do not fit {} bytes", self.0.len())));
        }
        Ok(n)
    }

    fn finish(&self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(bad(format!("{} trailing bytes", self.0.len())))
        }
    }
}

/// Reads what [`encode_delta`] wrote. Names repeated across sections
/// share one allocation.
pub fn decode_delta(b: &[u8]) -> Result<Delta> {
    let mut r = Reader(b);
    let mut shared: FxHashMap<&[u8], Arc<str>> = FxHashMap::default();
    let n = r.count(27)?;
    let mut changed = Vec::with_capacity(n);
    for _ in 0..n {
        let key = r.key()?;
        let hash = r.u64()?;
        let [bits] = r.array()?;
        let npal = r.u16()? as usize;
        let mut palette = Vec::with_capacity(npal.min(r.0.len() / 2));
        for _ in 0..npal {
            let len = r.u16()? as usize;
            let bytes = r.take(len)?;
            let name = match shared.get(bytes) {
                Some(n) => n.clone(),
                None => {
                    let s = std::str::from_utf8(bytes)
                        .map_err(|_| bad("a block name is not UTF-8".into()))?;
                    let n: Arc<str> = Arc::from(s);
                    shared.insert(bytes, n.clone());
                    n
                }
            };
            palette.push(name);
        }
        let nwords = r.count(8)?;
        let data = r
            .take(nwords * 8)?
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| u64::from_le_bytes(*c))
            .collect();
        changed.push(RawSection {
            key,
            hash,
            palette,
            bits,
            data,
        });
    }
    let n = r.count(12)?;
    let removed = (0..n).map(|_| r.key()).collect::<Result<_>>()?;
    r.finish()?;
    Ok(Delta { changed, removed })
}

/// Reads what [`encode_known`] wrote.
pub fn decode_known(b: &[u8]) -> Result<Known> {
    let mut r = Reader(b);
    let n = r.count(20)?;
    let mut known = Known::with_capacity_and_hasher(n, Default::default());
    for _ in 0..n {
        let key = r.key()?;
        known.insert(key, r.u64()?);
    }
    r.finish()?;
    Ok(known)
}
