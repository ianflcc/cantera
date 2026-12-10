use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Load,
    Sample,
    Fill,
    Match,
    Export,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Warning {
    MissingTexture { path: PathBuf },
    NoUvs,
    MeshLeaks,
    UnknownPaletteBlock { id: String },
    ExceedsWorldHeight { height: u32 },
    BlockFilteredByVersion { id: String },
    InteriorIgnored,
}

/// Progress and warning sink; the core never prints anything itself.
pub trait Report: Sync {
    fn progress(&self, stage: Stage, done: u64, total: u64);
    fn warn(&self, w: Warning);
}

/// Report that discards everything.
pub struct NoReport;

impl Report for NoReport {
    fn progress(&self, _stage: Stage, _done: u64, _total: u64) {}
    fn warn(&self, _w: Warning) {}
}

/// Report that records warnings; handy in tests.
#[derive(Default)]
pub struct CollectReport(pub Mutex<Vec<Warning>>);

impl Report for CollectReport {
    fn progress(&self, _stage: Stage, _done: u64, _total: u64) {}
    fn warn(&self, w: Warning) {
        self.0.lock().unwrap().push(w);
    }
}

impl CollectReport {
    pub fn warnings(&self) -> Vec<Warning> {
        self.0.lock().unwrap().clone()
    }
}
