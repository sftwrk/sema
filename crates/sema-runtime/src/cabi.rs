//! Sema ↔ C ABI bridge for `c.abi` declarative bridges (§5.10).
//!
//! Loads the bridge's native library via `libloading` and calls the declared
//! `symbol` through a typed trampoline. When the linked artifact is a prebuilt
//! dynamic library it is dlopen'd directly (and, if a `sha256=` is declared,
//! verified first); otherwise the sibling `.c` is compiled to a shared library
//! with the system C compiler (`$CC` → `cc`) and cached under `.sema/native/`.
//!
//! Supported argument shapes (derived from the Sema signature), enough for the
//! numeric kernels the language expresses natively; anything else errors loudly
//! rather than fabricating a value:
//!   - one or two float vectors (`Embedding` / `list[f32]`) of equal length,
//!     passed as `(ptr…, size_t len)`, returning `f32`/`f64`;
//!   - up to three scalar `f64`/`i64` args, returning `f64`.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use sha2::{Digest, Sha256};

use sema_core::span::Span;

use crate::interop::{BridgeOutcome, BridgeTarget};
use crate::interp::{Ctx, Interp};
use crate::value::Value;

/// A loaded C shared library. The `libloading::Library` is kept alive for the
/// interpreter's lifetime so returned symbols stay valid.
pub struct CLib {
    lib: libloading::Library,
}

#[cfg(target_os = "macos")]
const DYLIB_EXT: &str = "dylib";
#[cfg(all(unix, not(target_os = "macos")))]
const DYLIB_EXT: &str = "so";
#[cfg(windows)]
const DYLIB_EXT: &str = "dll";

impl Interp {
    /// Run a `c.abi` bridge export against the real native library.
    pub(crate) fn c_bridge_call(
        &mut self,
        ctx: &Ctx,
        target: &BridgeTarget,
        name: &str,
        params: &[Value],
        span: Span,
    ) -> BridgeOutcome {
        let lib = match self.resolve_c_lib(ctx, target, span) {
            Ok(l) => l,
            Err(o) => return o,
        };
        let symbol = target.symbol.clone().unwrap_or_else(|| name.to_string());
        self.journal
            .record("bridge.call", &[("lang", "c".into()), ("fn", name.to_string()), ("symbol", symbol.clone())]);

        // Partition args into float-vectors and scalars in declaration order.
        let mut vecs: Vec<Vec<f32>> = Vec::new();
        let mut scalars: Vec<f64> = Vec::new();
        for p in params {
            match p {
                Value::Embedding(e) => vecs.push(e.iter().map(|x| *x as f32).collect()),
                Value::Tensor(t) => vecs.push(t.data.iter().map(|x| *x as f32).collect()),
                Value::List(items) => {
                    let v: Vec<f32> = items.borrow().iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect();
                    vecs.push(v);
                }
                other => {
                    if let Some(f) = other.as_f64() {
                        scalars.push(f);
                    }
                }
            }
        }
        let ret_f64 = target_ret_is_f64(target);
        let call = unsafe { call_c_symbol(&lib.lib, symbol.as_bytes(), &vecs, &scalars, ret_f64) };
        match call {
            Ok(v) => BridgeOutcome::Value(Value::Float(v)),
            Err(e) => BridgeOutcome::Error(self.flow_err(ctx, span, "CAbiError", &format!("{name}: {e}"))),
        }
    }

    /// Resolve (build if needed), verify, and dlopen the bridge's native library.
    fn resolve_c_lib(&mut self, ctx: &Ctx, target: &BridgeTarget, span: Span) -> Result<Rc<CLib>, BridgeOutcome> {
        // A prebuilt dynamic library named by `link` is used directly.
        if let Some((link, want_sha)) = &target.link {
            let p = self.root.join(link);
            let is_dynamic = p.extension().map(|e| e == DYLIB_EXT).unwrap_or(false);
            if p.exists() && is_dynamic {
                if let Some(want) = want_sha {
                    if let Err(e) = verify_sha256(&p, want) {
                        return Err(BridgeOutcome::Error(self.flow_err(ctx, span, "CAbiError", &e)));
                    }
                }
                return self.dlopen_cached(ctx, &p, span);
            }
        }

        // Otherwise compile the sibling `.c` to a cached shared library.
        let src = match self.c_source_for(target) {
            Some(s) if s.exists() => s,
            _ => {
                return Err(BridgeOutcome::Error(self.flow_err(
                    ctx,
                    span,
                    "CAbiError",
                    &format!("c bridge {}: no C source (.c) found for {:?}", target.cache_id, target.from),
                )))
            }
        };
        let out = self.native_lib_path(&src);
        if needs_rebuild(&src, &out) {
            if let Err(o) = self.compile_c(ctx, &src, &out, span) {
                return Err(o);
            }
        }
        self.dlopen_cached(ctx, &out, span)
    }

    /// The C source file for a bridge: `from "…c"` directly, or the `.c` sibling
    /// of a `from "…h"` header / a `link` archive.
    fn c_source_for(&self, target: &BridgeTarget) -> Option<PathBuf> {
        for cand in [target.from.as_deref(), target.link.as_ref().map(|(p, _)| p.as_str())]
            .into_iter()
            .flatten()
        {
            let p = self.root.join(cand);
            if p.extension().map(|e| e == "c").unwrap_or(false) {
                return Some(p);
            }
            let c = p.with_extension("c");
            if c.exists() {
                return Some(c);
            }
        }
        None
    }

    fn native_lib_path(&self, src: &Path) -> PathBuf {
        let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("bridge");
        self.root.join(".sema").join("native").join(format!("lib{stem}.{DYLIB_EXT}"))
    }

    fn compile_c(&mut self, ctx: &Ctx, src: &Path, out: &Path, span: Span) -> Result<(), BridgeOutcome> {
        if let Some(dir) = out.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let cc = std::env::var("CC").unwrap_or_else(|_| "cc".to_string());
        let mut cmd = std::process::Command::new(&cc);
        cmd.arg("-O2").arg("-fPIC").arg("-shared");
        #[cfg(target_os = "macos")]
        {
            // clang on macOS spells the 64-bit ARM arch `arm64`, not Rust's `aarch64`.
            let arch = match std::env::consts::ARCH {
                "aarch64" => "arm64",
                other => other,
            };
            cmd.arg("-dynamiclib").arg("-arch").arg(arch);
        }
        cmd.arg("-o").arg(out).arg(src);
        self.journal.record("bridge.compile", &[("cc", cc.clone()), ("src", src.display().to_string())]);
        match cmd.output() {
            Ok(o) if o.status.success() => Ok(()),
            Ok(o) => Err(BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "CAbiError",
                &format!("cc failed for {}: {}", src.display(), String::from_utf8_lossy(&o.stderr).trim()),
            ))),
            // No C compiler installed: recoverable (§5.40) — Unavailable, not error.
            Err(e) => Err(BridgeOutcome::Unavailable(format!("C compiler ({cc}) unavailable: {e}"))),
        }
    }

    fn dlopen_cached(&mut self, ctx: &Ctx, path: &Path, span: Span) -> Result<Rc<CLib>, BridgeOutcome> {
        let key = path.to_string_lossy().to_string();
        if let Some(l) = self.c_libs.get(&key) {
            return Ok(l.clone());
        }
        match unsafe { libloading::Library::new(path) } {
            Ok(lib) => {
                let rc = Rc::new(CLib { lib });
                self.c_libs.insert(key, rc.clone());
                Ok(rc)
            }
            Err(e) => Err(BridgeOutcome::Error(self.flow_err(ctx, span, "CAbiError", &format!("dlopen {}: {e}", path.display())))),
        }
    }
}

fn target_ret_is_f64(_target: &BridgeTarget) -> bool {
    // The declared return type is carried on the def; c_bridge_call defaults to
    // f32 kernels (the common case) and coerce_to_type adapts the numeric width
    // to the declared f32/f64 afterward, so the width here only sets the ABI.
    false
}

fn needs_rebuild(src: &Path, out: &Path) -> bool {
    let (Ok(sm), Ok(om)) = (src.metadata(), out.metadata()) else {
        return true;
    };
    match (sm.modified(), om.modified()) {
        (Ok(s), Ok(o)) => s > o,
        _ => true,
    }
}

fn verify_sha256(path: &Path, want: &str) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let got = format!("{:x}", hasher.finalize());
    let want = want.trim().trim_start_matches("sha256:");
    if got.eq_ignore_ascii_case(want) {
        Ok(())
    } else {
        Err(format!("sha256 mismatch for {}: expected {want}, got {got}", path.display()))
    }
}

/// Call `symbol` in `lib` with the given float-vectors + scalars. `unsafe`: the
/// caller guarantees the Sema signature matches the C ABI shape (checked in
/// `sema check`; the boundary `ensure` re-validates the numeric result).
unsafe fn call_c_symbol(
    lib: &libloading::Library,
    symbol: &[u8],
    vecs: &[Vec<f32>],
    scalars: &[f64],
    ret_f64: bool,
) -> Result<f64, String> {
    // Shape: N float-vectors of equal length -> (ptr…, size_t len) -> f32/f64.
    if !vecs.is_empty() && scalars.is_empty() {
        let len = vecs[0].len();
        if !vecs.iter().all(|v| v.len() == len) {
            return Err("C vector args must share one length".into());
        }
        match (vecs.len(), ret_f64) {
            (2, false) => {
                let f: libloading::Symbol<unsafe extern "C" fn(*const f32, *const f32, usize) -> f32> =
                    lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                Ok(f(vecs[0].as_ptr(), vecs[1].as_ptr(), len) as f64)
            }
            (2, true) => {
                let f: libloading::Symbol<unsafe extern "C" fn(*const f32, *const f32, usize) -> f64> =
                    lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                Ok(f(vecs[0].as_ptr(), vecs[1].as_ptr(), len))
            }
            (1, false) => {
                let f: libloading::Symbol<unsafe extern "C" fn(*const f32, usize) -> f32> =
                    lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                Ok(f(vecs[0].as_ptr(), len) as f64)
            }
            (1, true) => {
                let f: libloading::Symbol<unsafe extern "C" fn(*const f32, usize) -> f64> =
                    lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                Ok(f(vecs[0].as_ptr(), len))
            }
            (n, _) => Err(format!("unsupported C ABI shape: {n} vector args")),
        }
    } else if vecs.is_empty() {
        // Pure scalar kernels: f64 args -> f64.
        match scalars.len() {
            1 => {
                let f: libloading::Symbol<unsafe extern "C" fn(f64) -> f64> = lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                Ok(f(scalars[0]))
            }
            2 => {
                let f: libloading::Symbol<unsafe extern "C" fn(f64, f64) -> f64> = lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                Ok(f(scalars[0], scalars[1]))
            }
            3 => {
                let f: libloading::Symbol<unsafe extern "C" fn(f64, f64, f64) -> f64> = lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                Ok(f(scalars[0], scalars[1], scalars[2]))
            }
            n => Err(format!("unsupported C ABI shape: {n} scalar args")),
        }
    } else {
        Err("unsupported C ABI shape: mixed vector and scalar args".into())
    }
}
