//! Python exceptions, and the context every message carries: which call
//! failed, which argument, and why, so an agent can fix its own script.

use cantera_core::CanteraError as CoreError;
use pyo3::create_exception;
use pyo3::exceptions::{PyOSError, PyUserWarning, PyValueError};
use pyo3::prelude::*;

create_exception!(
    _cantera,
    CanteraError,
    PyValueError,
    "Base class of every error cantera raises on purpose."
);
create_exception!(
    _cantera,
    BlockError,
    CanteraError,
    "A block name or block state that does not exist."
);
create_exception!(
    _cantera,
    PatternError,
    CanteraError,
    "A pattern (mix) that cannot be built."
);
create_exception!(
    _cantera,
    VersionError,
    CanteraError,
    "A Minecraft version cantera does not know."
);
create_exception!(
    _cantera,
    EmptyWorldError,
    CanteraError,
    "There is nothing to save: the world (or the region) has no blocks."
);
create_exception!(
    _cantera,
    CanteraWarning,
    PyUserWarning,
    "Something may not work in the target Minecraft version."
);

/// A cantera error as the Python exception that fits it, prefixed with the
/// call that failed (`World.fill(pattern): ...`).
pub fn from_core(call: &str, e: CoreError) -> PyErr {
    let msg = format!("{call}: {e}");
    match e {
        CoreError::InvalidBlock { .. } | CoreError::UnknownBlock(_) => BlockError::new_err(msg),
        CoreError::InvalidPattern(_) => PatternError::new_err(msg),
        CoreError::InvalidArgument(_) => pyo3::exceptions::PyValueError::new_err(msg),
        CoreError::UnknownVersion { .. } => VersionError::new_err(msg),
        CoreError::EmptyWorld => EmptyWorldError::new_err(format!(
            "{msg} (the world is empty, or `region` holds only air); build something first or check region="
        )),
        CoreError::UnsupportedFormat(_) => {
            CanteraError::new_err(format!("{msg}; name the file *.litematic or *.schem"))
        }
        // The core message talks about CLI flags; say what a script can do.
        CoreError::TooLarge { cells, limit } => CanteraError::new_err(format!(
            "{call}: {cells} blocks (or blocks along one axis) is over the limit of {limit}; a .schem axis holds at most 65535 blocks and a file at most 2147483647 in total. Save a smaller part with region=, or split the build into several files"
        )),
        CoreError::Io(io) => PyOSError::new_err(format!("{call}: {io}")),
        _ => CanteraError::new_err(msg),
    }
}

/// The same exception type with `call` and `arg` in front of the message.
/// `arg` is the argument that was being read, or empty.
pub fn with_call(py: Python<'_>, call: &str, arg: &str, e: PyErr) -> PyErr {
    let place = if arg.is_empty() {
        call.to_string()
    } else {
        format!("{call}({arg})")
    };
    let msg = format!("{place}: {}", e.value(py));
    PyErr::from_type(e.get_type(py), msg)
}

/// A short, quoted description of what the caller passed, for messages.
pub fn describe(obj: &Bound<'_, PyAny>) -> String {
    let ty = obj
        .get_type()
        .name()
        .map(|n| n.to_string())
        .unwrap_or_else(|_| "object".into());
    let mut repr = obj.repr().map(|r| r.to_string()).unwrap_or_default();
    if repr.chars().count() > 60 {
        repr = repr.chars().take(57).collect::<String>() + "...";
    }
    format!("{repr} ({ty})")
}
