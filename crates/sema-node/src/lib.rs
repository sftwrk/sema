//! `sema` — a Node-API (napi) addon embedding the Sema runtime in-process
//! (INTEROP.md §5). `require('./sema.node')` in Node/TypeScript, load a Sema
//! project once, and call its exported functions directly — the same `Session`
//! surface as the Python extension, no subprocess, no socket.

use napi::bindgen_prelude::*;
use napi_derive::napi;
use sema_runtime::Session;

/// A loaded Sema project, callable from Node/TypeScript.
#[napi]
pub struct SemaProject {
    session: Option<Session>,
}

#[napi]
impl SemaProject {
    #[napi(constructor)]
    pub fn new(path: String) -> Result<Self> {
        let session =
            Session::load(std::path::Path::new(&path)).map_err(|e| Error::from_reason(e))?;
        Ok(SemaProject {
            session: Some(session),
        })
    }

    /// Call `module.func(arg)` where `arg` and the result are strings (JSON is
    /// carried as a string). `module` defaults to "main".
    #[napi]
    pub fn call(
        &mut self,
        func: String,
        arg: Option<String>,
        module: Option<String>,
    ) -> Result<String> {
        let arg = arg.unwrap_or_default();
        let module = module.unwrap_or_else(|| "main".to_string());
        self.session
            .as_mut()
            .ok_or_else(|| Error::from_reason("Sema project is closed"))?
            .call_str(&module, &func, &arg)
            .map_err(Error::from_reason)
    }

    #[napi]
    pub fn call_json(&mut self, func: String, arg: Option<String>, module: Option<String>) -> Result<String> {
        self.session.as_mut()
            .ok_or_else(|| Error::from_reason("Sema project is closed"))?
            .call_json(&module.unwrap_or_else(|| "main".to_string()), &func,
                       &arg.unwrap_or_else(|| "null".to_string()))
            .map(|outcome| outcome.value_json)
            .map_err(Error::from_reason)
    }

    /// Flush and verify the terminal run evidence. Idempotent.
    #[napi]
    pub fn close(&mut self) -> Result<()> {
        match self.session.take() {
            Some(session) => session.close().map_err(Error::from_reason),
            None => Ok(()),
        }
    }
}
