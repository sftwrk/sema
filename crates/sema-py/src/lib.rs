//! `sema` — a CPython extension embedding the Sema runtime in-process
//! (INTEROP.md §4.1). `import sema` in Python, load a Sema project once, and call
//! its exported functions directly — no subprocess, no socket. This is the
//! native transport that sits under the same `SemaModule` surface as the
//! serve-mode bridge.

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use sema_runtime::Session;

/// A loaded Sema project. `unsendable` because the interpreter uses `Rc`
/// internally (single-threaded) — safe to hold in Python, not to share across
/// threads without the GIL, which PyO3 enforces.
#[pyclass(unsendable)]
struct SemaProject {
    session: Session,
}

#[pymethods]
impl SemaProject {
    #[new]
    fn new(path: &str) -> PyResult<Self> {
        let session = Session::load(std::path::Path::new(path)).map_err(PyRuntimeError::new_err)?;
        Ok(SemaProject { session })
    }

    /// Call `module.func(arg)` where `arg` and the result are strings (JSON is
    /// carried as a string). Defaults to the `main` module.
    #[pyo3(signature = (func, arg="", module="main"))]
    fn call(&mut self, func: &str, arg: &str, module: &str) -> PyResult<String> {
        self.session.call_str(module, func, arg).map_err(PyRuntimeError::new_err)
    }
}

#[pymodule]
fn sema(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<SemaProject>()?;
    m.add("__doc__", "In-process Sema runtime for Python (INTEROP.md §4.1).")?;
    Ok(())
}
