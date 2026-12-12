//! A 16³ cube of blocks: a single block, or a palette plus bit-packed
//! indices whose width is a power of two (no value straddles two `u64`s).

use crate::block::BlockId;
use cantera_core::{CanteraError, Result};

pub(crate) const SIDE: i32 = 16;
pub(crate) const VOLUME: usize = 4096;

#[derive(Clone, Debug)]
pub(crate) enum Section {
    Uniform(BlockId),
    Paletted {
        /// May hold entries no cell uses any more, until [`Section::compact`].
        palette: Vec<BlockId>,
        bits: u8,
        data: Box<[u64]>,
    },
}

/// Index width for a palette of `len` entries.
fn bits_for(len: usize) -> u8 {
    match len {
        0..=2 => 1,
        3..=4 => 2,
        5..=16 => 4,
        17..=256 => 8,
        _ => 16,
    }
}

fn read(data: &[u64], bits: u8, i: usize) -> usize {
    let per = 64 / bits as usize;
    let shift = (i % per) * bits as usize;
    ((data[i / per] >> shift) & ((1u64 << bits) - 1)) as usize
}

fn write(data: &mut [u64], bits: u8, i: usize, v: usize) {
    let per = 64 / bits as usize;
    let shift = (i % per) * bits as usize;
    let mask = ((1u64 << bits) - 1) << shift;
    let word = &mut data[i / per];
    *word = (*word & !mask) | ((v as u64) << shift);
}

/// Packs `indices` (one per cell) at `bits` per cell.
fn pack(bits: u8, indices: impl Iterator<Item = usize>) -> Box<[u64]> {
    let mut data = vec![0u64; VOLUME * bits as usize / 64].into_boxed_slice();
    for (i, v) in indices.enumerate() {
        write(&mut data, bits, i, v);
    }
    data
}

impl Section {
    /// Cell index of local coordinates `0..16`.
    pub(crate) fn index(x: i32, y: i32, z: i32) -> usize {
        (x + z * SIDE + y * SIDE * SIDE) as usize
    }

    /// Palette index of cell `i` (always 0 for a uniform section).
    pub(crate) fn palette_index(&self, i: usize) -> usize {
        match self {
            Section::Uniform(_) => 0,
            Section::Paletted { bits, data, .. } => read(data, *bits, i),
        }
    }

    pub(crate) fn get(&self, i: usize) -> BlockId {
        match self {
            Section::Uniform(b) => *b,
            Section::Paletted {
                palette,
                bits,
                data,
            } => palette[read(data, *bits, i)],
        }
    }

    pub(crate) fn set(&mut self, i: usize, b: BlockId) {
        match self {
            Section::Uniform(u) => {
                if *u == b {
                    return;
                }
                let mut data = vec![0u64; VOLUME / 64].into_boxed_slice();
                write(&mut data, 1, i, 1);
                *self = Section::Paletted {
                    palette: vec![*u, b],
                    bits: 1,
                    data,
                };
            }
            Section::Paletted {
                palette,
                bits,
                data,
            } => {
                let v = match palette.iter().position(|&p| p == b) {
                    Some(v) => v,
                    None => {
                        // Stale entries pile up when one cell is rewritten
                        // with many different blocks; 16 bits hold 65536.
                        if palette.len() >= 1 << 16 {
                            self.compact();
                            return self.set(i, b);
                        }
                        palette.push(b);
                        let want = bits_for(palette.len());
                        if want != *bits {
                            *data = pack(want, (0..VOLUME).map(|j| read(data, *bits, j)));
                            *bits = want;
                        }
                        palette.len() - 1
                    }
                };
                write(data, *bits, i, v);
            }
        }
    }

    /// How many cells use each palette index.
    fn index_counts(&self) -> Vec<u32> {
        match self {
            Section::Uniform(_) => vec![VOLUME as u32],
            Section::Paletted {
                palette,
                bits,
                data,
            } => {
                let mut counts = vec![0u32; palette.len()];
                for i in 0..VOLUME {
                    counts[read(data, *bits, i)] += 1;
                }
                counts
            }
        }
    }

    /// Cells per block, from the data (stale palette entries are skipped).
    pub(crate) fn counts(&self) -> Vec<(BlockId, u32)> {
        match self {
            Section::Uniform(b) => vec![(*b, VOLUME as u32)],
            Section::Paletted { palette, .. } => palette
                .iter()
                .zip(self.index_counts())
                .filter(|(_, n)| *n > 0)
                .map(|(b, n)| (*b, n))
                .collect(),
        }
    }

    /// `true` when every cell is `minecraft:air`.
    pub(crate) fn is_air(&self) -> bool {
        self.all(|b| b == BlockId::AIR)
    }

    /// `true` when `f` holds for the block of every cell; stops at the
    /// first cell where it does not.
    pub(crate) fn all(&self, f: impl Fn(BlockId) -> bool) -> bool {
        match self {
            Section::Uniform(b) => f(*b),
            Section::Paletted {
                palette,
                bits,
                data,
            } => {
                let ok: Vec<bool> = palette.iter().map(|&b| f(b)).collect();
                ok.iter().all(|&o| o) || (0..VOLUME).all(|i| ok[read(data, *bits, i)])
            }
        }
    }

    /// Builds a section from a palette, an index width and packed indices,
    /// as a [`crate::Delta`] carries them: `bits == 0` is a uniform section
    /// of one block, otherwise 2 or more distinct entries at 1, 2, 4, 8 or
    /// 16 bits. Content that is all air (any air variant) comes back as
    /// `Uniform(AIR)`; anything else keeps the given representation.
    pub(crate) fn from_raw(palette: Vec<BlockId>, bits: u8, data: Box<[u64]>) -> Result<Section> {
        let bad = |msg: String| CanteraError::Parse {
            format: "section delta".into(),
            msg,
        };
        if bits == 0 {
            if palette.len() != 1 || !data.is_empty() {
                return Err(bad(format!(
                    "a uniform section needs 1 palette entry and no data, got {} and {} words",
                    palette.len(),
                    data.len()
                )));
            }
            return Ok(Section::Uniform(palette[0]));
        }
        if ![1, 2, 4, 8, 16].contains(&bits) {
            return Err(bad(format!(
                "{bits} bits per cell (want 0, 1, 2, 4, 8 or 16)"
            )));
        }
        if palette.len() < 2 || palette.len() > 1 << bits {
            return Err(bad(format!(
                "{} palette entries do not fit {bits} bits",
                palette.len()
            )));
        }
        let words = VOLUME * bits as usize / 64;
        if data.len() != words {
            return Err(bad(format!("{} data words (want {words})", data.len())));
        }
        let mut sorted = palette.clone();
        sorted.sort_unstable();
        if sorted.windows(2).any(|w| w[0] == w[1]) {
            return Err(bad("the palette repeats a block".into()));
        }
        let air: Vec<bool> = palette.iter().map(|b| b.is_air()).collect();
        if palette.len() < 1 << bits || air.contains(&true) {
            let mut used = vec![false; palette.len()];
            for i in 0..VOLUME {
                let v = read(&data, bits, i);
                if v >= palette.len() {
                    return Err(bad(format!(
                        "cell {i} uses palette entry {v} of {}",
                        palette.len()
                    )));
                }
                used[v] = true;
            }
            if used.iter().zip(&air).all(|(&u, &a)| !u || a) {
                return Ok(Section::Uniform(BlockId::AIR));
            }
        }
        Ok(Section::Paletted {
            palette,
            bits,
            data,
        })
    }

    /// Drops palette entries no cell uses; a single remaining block
    /// becomes [`Section::Uniform`].
    pub(crate) fn compact(&mut self) {
        let counts = self.index_counts();
        let Section::Paletted {
            palette,
            bits,
            data,
        } = self
        else {
            return;
        };
        let mut remap = vec![0usize; palette.len()];
        let mut kept = Vec::new();
        for (j, (&b, &n)) in palette.iter().zip(&counts).enumerate() {
            if n > 0 {
                remap[j] = kept.len();
                kept.push(b);
            }
        }
        if kept.len() == 1 {
            *self = Section::Uniform(kept[0]);
            return;
        }
        if kept.len() == palette.len() {
            return;
        }
        let want = bits_for(kept.len());
        let new_data = pack(want, (0..VOLUME).map(|i| remap[read(data, *bits, i)]));
        *data = new_data;
        *bits = want;
        *palette = kept;
    }

    /// Every `from` cell becomes `to`. Only the palette changes, unless `to`
    /// is already in it; then the two entries merge.
    pub(crate) fn replace_all(&mut self, from: BlockId, to: BlockId) {
        if from == to {
            return;
        }
        match self {
            Section::Uniform(b) => {
                if *b == from {
                    *b = to;
                }
            }
            Section::Paletted {
                palette,
                bits,
                data,
            } => {
                let Some(f) = palette.iter().position(|&p| p == from) else {
                    return;
                };
                match palette.iter().position(|&p| p == to) {
                    None => palette[f] = to,
                    Some(t) => {
                        for i in 0..VOLUME {
                            if read(data, *bits, i) == f {
                                write(data, *bits, i, t);
                            }
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn memory_bytes(&self) -> usize {
        std::mem::size_of::<Section>()
            + match self {
                Section::Uniform(_) => 0,
                Section::Paletted { palette, data, .. } => {
                    palette.capacity() * std::mem::size_of::<BlockId>()
                        + std::mem::size_of_val(&**data)
                }
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(i: u32) -> BlockId {
        BlockId(i)
    }

    fn bits(s: &Section) -> u8 {
        match s {
            Section::Uniform(_) => 0,
            Section::Paletted { bits, .. } => *bits,
        }
    }

    struct XorShift(u64);
    impl XorShift {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    #[test]
    fn uniform_becomes_paletted_on_first_different_set() {
        let mut s = Section::Uniform(b(5));
        s.set(Section::index(1, 2, 3), b(5));
        assert!(matches!(s, Section::Uniform(_)));
        let i = Section::index(1, 2, 3);
        s.set(i, b(7));
        assert_eq!(bits(&s), 1);
        assert_eq!(s.get(i), b(7));
        for j in (0..VOLUME).filter(|&j| j != i) {
            assert_eq!(s.get(j), b(5));
        }
        assert_eq!(Section::index(15, 15, 15), VOLUME - 1);
        assert_eq!(Section::index(1, 0, 0), 1);
        assert_eq!(Section::index(0, 0, 1), 16);
        assert_eq!(Section::index(0, 1, 0), 256);
    }

    #[test]
    fn bits_grow_at_3_5_17_257_entries() {
        let mut s = Section::Uniform(b(0));
        let mut expect = vec![];
        for n in 1..=300u32 {
            s.set(n as usize, b(n));
            expect.push(bits(&s));
        }
        // After `n` sets the palette has n + 1 entries.
        for (n, &got) in (1..=300usize).zip(&expect) {
            let want = match n + 1 {
                2 => 1,
                3..=4 => 2,
                5..=16 => 4,
                17..=256 => 8,
                _ => 16,
            };
            assert_eq!(got, want, "{} entries", n + 1);
        }
        for n in 1..=300u32 {
            assert_eq!(s.get(n as usize), b(n));
        }
    }

    #[test]
    fn matches_a_dense_model() {
        let mut model = [b(0); VOLUME];
        let mut s = Section::Uniform(b(0));
        let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
        for _ in 0..20_000 {
            let i = (rng.next() % VOLUME as u64) as usize;
            let v = b((rng.next() % 300) as u32);
            model[i] = v;
            s.set(i, v);
        }
        for (i, &want) in model.iter().enumerate() {
            assert_eq!(s.get(i), want, "cell {i}");
        }
        s.compact();
        for (i, &want) in model.iter().enumerate() {
            assert_eq!(s.get(i), want, "cell {i} after compact");
        }
    }

    #[test]
    fn compact_drops_stale_entries_and_returns_to_uniform() {
        let mut s = Section::Uniform(BlockId::AIR);
        s.set(10, b(3));
        s.set(10, BlockId::AIR);
        assert_eq!(s.counts(), vec![(BlockId::AIR, VOLUME as u32)]);
        assert!(s.is_air());
        s.compact();
        assert!(matches!(s, Section::Uniform(BlockId::AIR)));
    }

    #[test]
    fn replace_all_rewrites_palette_without_touching_data() {
        let mut u = Section::Uniform(b(1));
        u.replace_all(b(1), b(2));
        assert!(matches!(u, Section::Uniform(x) if x == b(2)));
        u.replace_all(b(9), b(3));
        assert!(matches!(u, Section::Uniform(x) if x == b(2)));

        let mut p = Section::Uniform(b(1));
        p.set(0, b(2));
        p.set(1, b(3));
        let data_before = match &p {
            Section::Paletted { data, .. } => data.clone(),
            _ => unreachable!(),
        };
        p.replace_all(b(1), b(4));
        match &p {
            Section::Paletted { data, palette, .. } => {
                assert_eq!(data, &data_before);
                assert_eq!(palette, &[b(4), b(2), b(3)]);
            }
            _ => unreachable!(),
        }
        // `to` already present: the entries merge.
        p.replace_all(b(2), b(3));
        assert_eq!(p.get(0), b(3));
        assert_eq!(p.get(1), b(3));
        assert_eq!(p.get(2), b(4));
        let mut counts = p.counts();
        counts.sort();
        assert_eq!(counts, vec![(b(3), 2), (b(4), VOLUME as u32 - 2)]);
    }

    #[test]
    fn rewriting_a_cell_with_many_blocks_keeps_the_indices_valid() {
        let mut s = Section::Uniform(b(0));
        s.set(1, b(5));
        for n in 1..=70_000u32 {
            s.set(0, b(100 + n));
        }
        assert_eq!(s.get(0), b(70_100));
        assert_eq!(s.get(1), b(5));
        assert_eq!(s.get(2), b(0));
        assert_eq!(s.counts().iter().map(|c| c.1).sum::<u32>(), VOLUME as u32);
    }

    #[test]
    fn uniform_is_tiny() {
        assert!(Section::Uniform(b(1)).memory_bytes() <= 64);
        let mut s = Section::Uniform(b(1));
        s.set(0, b(2));
        assert!(s.memory_bytes() <= 1024, "{}", s.memory_bytes());
    }
}
