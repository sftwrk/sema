//! `sema_lang_native` — a CPython extension embedding the Sema runtime
//! in-process (INTEROP.md §4.1). Load a Sema project once and call its exported
//! functions directly — no subprocess, no socket. This is the native transport
//! that sits under the same `SemaModule` surface as the serve-mode bridge.

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use sema_runtime::Session;

/// A loaded Sema project. `unsendable` because the interpreter uses `Rc`
/// internally (single-threaded) — safe to hold in Python, not to share across
/// threads without the GIL, which PyO3 enforces.
#[pyclass(unsendable)]
struct SemaProject {
    session: Option<Session>,
}

#[pymethods]
impl SemaProject {
    #[new]
    fn new(path: &str) -> PyResult<Self> {
        let session = Session::load(std::path::Path::new(path)).map_err(PyRuntimeError::new_err)?;
        Ok(SemaProject {
            session: Some(session),
        })
    }

    /// Call `module.func(arg)` where `arg` and the result are strings (JSON is
    /// carried as a string). Defaults to the `main` module.
    #[pyo3(signature = (func, arg="", module="main"))]
    fn call(&mut self, func: &str, arg: &str, module: &str) -> PyResult<String> {
        self.session
            .as_mut()
            .ok_or_else(|| PyRuntimeError::new_err("Sema project is closed"))?
            .call_str(module, func, arg)
            .map_err(PyRuntimeError::new_err)
    }

    #[pyo3(signature = (func, arg="null", module="main"))]
    fn call_json(&mut self, func: &str, arg: &str, module: &str) -> PyResult<String> {
        self.session.as_mut()
            .ok_or_else(|| PyRuntimeError::new_err("Sema project is closed"))?
            .call_json(module, func, arg)
            .map(|outcome| outcome.value_json)
            .map_err(PyRuntimeError::new_err)
    }

    fn close(&mut self) -> PyResult<()> {
        match self.session.take() {
            Some(session) => session.close().map_err(PyRuntimeError::new_err),
            None => Ok(()),
        }
    }

    fn __enter__(slf: PyRefMut<'_, Self>) -> PyRefMut<'_, Self> {
        slf
    }

    #[pyo3(signature = (_exception_type=None, _exception=None, _traceback=None))]
    fn __exit__(
        &mut self,
        _exception_type: Option<&Bound<'_, PyAny>>,
        _exception: Option<&Bound<'_, PyAny>>,
        _traceback: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        self.close()?;
        Ok(false)
    }
}

#[pymodule]
fn sema_lang_native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<SemaProject>()?;
    m.add(
        "__doc__",
        "In-process Sema runtime for Python (INTEROP.md §4.1).",
    )?;
    Ok(())
}
