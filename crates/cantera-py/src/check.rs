//! `World.check()`: what is wrong with a build, with exact coordinates.

use cantera_world::{CheckReport, Issue};
use pyo3::prelude::*;
use pyo3::types::PyDict;

/// One problem found by `World.check()`.
#[pyclass(frozen, name = "Issue", module = "cantera")]
#[derive(Clone)]
pub struct PyIssue {
    kind: &'static str,
    pos: Option<(i32, i32, i32)>,
    block: Option<String>,
    message: String,
}

impl From<&Issue> for PyIssue {
    fn from(i: &Issue) -> Self {
        PyIssue {
            kind: i.kind.name(),
            pos: i.pos.map(|p| (p.x, p.y, p.z)),
            block: i.block.map(|b| b.name().to_string()),
            message: i.message.clone(),
        }
    }
}

#[pymethods]
impl PyIssue {
    /// What kind of problem: `"unsupported"`, `"broken_door"`, `"broken_bed"`,
    /// `"broken_plant"`, `"loose_fluid"`, `"floating"` or `"too_new"`.
    #[getter]
    fn kind(&self) -> &'static str {
        self.kind
    }

    /// Where it is, `(x, y, z)`: the block itself, or for `"floating"` the
    /// lowest corner of the loose group.
    #[getter]
    fn pos(&self) -> Option<(i32, i32, i32)> {
        self.pos
    }

    /// The block there (its full name with state), if it has one.
    #[getter]
    fn block(&self) -> Option<String> {
        self.block.clone()
    }

    /// A sentence saying what is wrong and where.
    #[getter]
    fn message(&self) -> String {
        self.message.clone()
    }

    fn __str__(&self) -> String {
        self.message.clone()
    }

    fn __repr__(&self) -> String {
        format!("Issue({}, {})", self.kind, self.message)
    }
}

/// The result of `World.check()`: `report.ok`, `report.issues`, `str(report)`.
#[pyclass(frozen, name = "CheckReport", module = "cantera")]
pub struct PyCheckReport {
    issues: Vec<PyIssue>,
    totals: Vec<(&'static str, usize)>,
    notes: Vec<String>,
}

impl From<CheckReport> for PyCheckReport {
    fn from(r: CheckReport) -> Self {
        PyCheckReport {
            issues: r.issues.iter().map(PyIssue::from).collect(),
            totals: r.totals.iter().map(|(k, n)| (k.name(), *n)).collect(),
            notes: r.notes,
        }
    }
}

#[pymethods]
impl PyCheckReport {
    /// `True` when nothing was found (skipped checks are in `notes`).
    #[getter]
    fn ok(&self) -> bool {
        self.totals.is_empty()
    }

    /// The problems found, sorted by kind and position; at most `limit` of
    /// each kind (`totals` counts all of them).
    #[getter]
    fn issues(&self) -> Vec<PyIssue> {
        self.issues.clone()
    }

    /// How many problems there are of each kind: `{"unsupported": 3}`.
    #[getter]
    fn totals<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        for (k, n) in &self.totals {
            d.set_item(k, n)?;
        }
        Ok(d)
    }

    /// Checks that were skipped and why.
    #[getter]
    fn notes(&self) -> Vec<String> {
        self.notes.clone()
    }

    /// How many problems were found in total.
    fn __len__(&self) -> usize {
        self.totals.iter().map(|(_, n)| n).sum()
    }

    fn __iter__(slf: PyRef<'_, Self>) -> PyResult<Py<PyAny>> {
        let list = pyo3::types::PyList::new(slf.py(), slf.issues.clone())?;
        Ok(list.try_iter()?.into_any().unbind())
    }

    fn __str__(&self) -> String {
        let mut out = if self.totals.is_empty() {
            "check: nothing found".to_string()
        } else {
            let all: usize = self.totals.iter().map(|(_, n)| n).sum();
            format!("check: {all} problem{}", if all == 1 { "" } else { "s" })
        };
        for (kind, total) in &self.totals {
            out += &format!("\n  {kind}: {total}");
            let listed: Vec<&PyIssue> = self.issues.iter().filter(|i| i.kind == *kind).collect();
            for i in &listed {
                out += &format!("\n    {}", i.message);
            }
            if listed.len() < *total {
                out += &format!(
                    "\n    ... and {} more (raise limit= to list them)",
                    total - listed.len()
                );
            }
        }
        for n in &self.notes {
            out += &format!("\n  note: {n}");
        }
        out
    }

    fn __repr__(&self) -> String {
        format!(
            "CheckReport(ok={}, problems={})",
            if self.ok() { "True" } else { "False" },
            self.__len__()
        )
    }
}
