//! Gzip that compresses fixed-size blocks in parallel, each as its own
//! gzip member (readers must use `MultiGzDecoder`).

use flate2::{write::GzEncoder, Compression};
use rayon::prelude::*;
use std::io::{self, Write};

const BLOCK: usize = 4 << 20;

pub(crate) struct ParGzWriter<W: Write> {
    out: W,
    current: Vec<u8>,
    /// Full blocks waiting to be compressed together.
    pending: Vec<Vec<u8>>,
    /// Whether any member was written yet.
    wrote: bool,
}

fn gzip(block: &[u8]) -> io::Result<Vec<u8>> {
    let mut gz = GzEncoder::new(Vec::with_capacity(block.len() / 2), Compression::default());
    gz.write_all(block)?;
    gz.finish()
}

impl<W: Write> ParGzWriter<W> {
    pub(crate) fn new(out: W) -> Self {
        ParGzWriter {
            out,
            current: Vec::with_capacity(BLOCK),
            pending: Vec::new(),
            wrote: false,
        }
    }

    /// Compresses the pending blocks in parallel and writes them in order.
    fn flush_pending(&mut self) -> io::Result<()> {
        let members: Vec<io::Result<Vec<u8>>> = self.pending.par_iter().map(|b| gzip(b)).collect();
        for member in members {
            self.out.write_all(&member?)?;
            self.wrote = true;
        }
        self.pending.clear();
        Ok(())
    }

    pub(crate) fn finish(mut self) -> io::Result<W> {
        if !self.current.is_empty() || !self.wrote && self.pending.is_empty() {
            self.pending.push(std::mem::take(&mut self.current));
        }
        self.flush_pending()?;
        self.out.flush()?;
        Ok(self.out)
    }
}

impl<W: Write> Write for ParGzWriter<W> {
    fn write(&mut self, mut buf: &[u8]) -> io::Result<usize> {
        let n = buf.len();
        while !buf.is_empty() {
            let take = (BLOCK - self.current.len()).min(buf.len());
            self.current.extend_from_slice(&buf[..take]);
            buf = &buf[take..];
            if self.current.len() == BLOCK {
                let full = std::mem::replace(&mut self.current, Vec::with_capacity(BLOCK));
                self.pending.push(full);
                // At most two blocks per thread in flight.
                if self.pending.len() >= 2 * rayon::current_num_threads() {
                    self.flush_pending()?;
                }
            }
        }
        Ok(n)
    }

    /// Blocks are only written when full or on [`ParGzWriter::finish`].
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::{GzDecoder, MultiGzDecoder};
    use std::io::{Read, Write};

    fn data(n: usize) -> Vec<u8> {
        let mut x = 0x2545_F491_4F6C_DD1Du64;
        (0..n)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                // Half random, half runs, so it compresses somewhat.
                if (i / 4096) % 2 == 0 {
                    x as u8
                } else {
                    (i / 4096) as u8
                }
            })
            .collect()
    }

    #[test]
    fn pargz_roundtrip() {
        let input = data(20 << 20);
        let mut w = ParGzWriter::new(Vec::new());
        for chunk in input.chunks(1_000_003) {
            w.write_all(chunk).unwrap();
        }
        let out = w.finish().unwrap();
        let mut back = Vec::new();
        MultiGzDecoder::new(&out[..])
            .read_to_end(&mut back)
            .unwrap();
        assert!(back == input, "roundtrip differs");
        let mut first = Vec::new();
        GzDecoder::new(&out[..]).read_to_end(&mut first).unwrap();
        assert!(first.len() < input.len(), "a single gzip member");
    }

    #[test]
    fn empty_input_is_valid_gzip() {
        let out = ParGzWriter::new(Vec::new()).finish().unwrap();
        let mut back = Vec::new();
        MultiGzDecoder::new(&out[..])
            .read_to_end(&mut back)
            .unwrap();
        assert!(back.is_empty());
    }
}
