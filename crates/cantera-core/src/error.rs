use thiserror::Error;

#[derive(Debug, Error)]
pub enum CanteraError {
    #[error("unsupported format: .{0}")]
    UnsupportedFormat(String),
    #[error("could not parse {format}: {msg}")]
    Parse { format: String, msg: String },
    #[error("the model contains no triangles")]
    EmptyMesh,
    #[error("the block grid would have {cells} cells (limit {limit}); lower --size, --height or --scale")]
    TooLarge { cells: u64, limit: u64 },
    #[error("unknown Minecraft version {given:?}; known versions: {}", known.join(", "))]
    UnknownVersion { given: String, known: Vec<String> },
    #[error("there are no blocks to save")]
    EmptyWorld,
    #[error("the palette has no usable blocks")]
    EmptyPalette,
    #[error("unknown block: {0}")]
    UnknownBlock(String),
    #[error(
        "invalid block \"{given}\": {reason}{}",
        suggestion.as_ref().map(|s| format!("; did you mean {s}?")).unwrap_or_default()
    )]
    InvalidBlock {
        given: String,
        reason: String,
        suggestion: Option<String>,
    },
    #[error("{count} distinct block states; a schematic holds at most 65535")]
    TooManyBlockStates { count: usize },
    #[error("invalid pattern: {0}")]
    InvalidPattern(String),
    /// A bad argument of a world operation (an arch between two heights, a
    /// road with no route...): the message is already complete.
    #[error("{0}")]
    InvalidArgument(String),
    #[error("color table error: {0}")]
    ColorTable(String),
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, CanteraError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn too_large_suggests_lowering_size() {
        let msg = CanteraError::TooLarge { cells: 5, limit: 4 }.to_string();
        assert!(msg.contains("--size"), "{msg}");
    }

    #[test]
    fn unknown_version_lists_known() {
        let e = CanteraError::UnknownVersion {
            given: "1.8".into(),
            known: vec!["1.20".into(), "1.21".into()],
        };
        assert!(e.to_string().contains("1.20, 1.21"));
    }
}
