use std::fmt;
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
    BlockEntitiesDropped { count: usize },
    BlockNewerThanVersion { id: String, added: String },
    NoBedrockEquivalent { id: String },
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Warning::MissingTexture { path } => write!(
                f,
                "texture {} not found; using the material color",
                path.display()
            ),
            Warning::NoUvs => {
                f.write_str("the model has a texture but no UV coordinates; ignoring the texture")
            }
            Warning::MeshLeaks => f.write_str(
                "the mesh has holes, so the interior could not be filled; exporting it hollow",
            ),
            Warning::UnknownPaletteBlock { id } => {
                write!(
                    f,
                    "palette block {id} is not in the color table; ignoring it"
                )
            }
            Warning::ExceedsWorldHeight { height } => write!(
                f,
                "the model is {height} blocks tall, above Minecraft's build height of 384"
            ),
            Warning::BlockFilteredByVersion { id } => {
                write!(f, "{id} does not exist in the target version; skipping it")
            }
            Warning::InteriorIgnored => {
                f.write_str("--interior has no effect without --fill solid")
            }
            Warning::BlockEntitiesDropped { count } => write!(
                f,
                "{count} blocks with extra data (chests, signs...) are not kept"
            ),
            Warning::NoBedrockEquivalent { id } => write!(
                f,
                "{id} has no Bedrock equivalent in the table; left as air in the .mcstructure"
            ),
            Warning::BlockNewerThanVersion { id, added } => write!(
                f,
                "{id} was added in {added}; it may not exist in the target version"
            ),
        }
    }
}

/// Progress and warning sink; the core never prints anything itself.
pub trait Report: Sync {
    fn progress(&self, stage: Stage, done: u64, total: u64);
    fn warn(&self, w: Warning);
    /// Polled during long stages; `true` makes them stop with `Cancelled`.
    fn is_cancelled(&self) -> bool {
        false
    }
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

const STACK: u64 = 64;

/// `12840` -> `"12840 (200 stacks + 40)"`; counts under one stack stay plain.
pub fn format_count(n: u64) -> String {
    if n < STACK {
        return n.to_string();
    }
    let (stacks, rest) = (n / STACK, n % STACK);
    let unit = if stacks == 1 { "stack" } else { "stacks" };
    if rest == 0 {
        format!("{n} ({stacks} {unit})")
    } else {
        format!("{n} ({stacks} {unit} + {rest})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_count_unit() {
        assert_eq!(format_count(12840), "12840 (200 stacks + 40)");
        assert_eq!(format_count(10), "10");
    }

    #[test]
    fn format_count_edges() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(63), "63");
        assert_eq!(format_count(64), "64 (1 stack)");
        assert_eq!(format_count(65), "65 (1 stack + 1)");
        assert_eq!(format_count(128), "128 (2 stacks)");
    }

    #[test]
    fn warning_text_is_unchanged() {
        assert_eq!(
            Warning::InteriorIgnored.to_string(),
            "--interior has no effect without --fill solid"
        );
        assert_eq!(
            Warning::ExceedsWorldHeight { height: 400 }.to_string(),
            "the model is 400 blocks tall, above Minecraft's build height of 384"
        );
    }
}
