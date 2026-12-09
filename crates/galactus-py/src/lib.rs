//! Python extension entry point for Galactus.

#![deny(clippy::disallowed_methods, clippy::mem_forget, let_underscore_drop)]

use pyo3::prelude::*;

mod arrow;

#[pymodule]
fn _core(_module: &Bound<'_, PyModule>) -> PyResult<()> {
    Ok(())
}
