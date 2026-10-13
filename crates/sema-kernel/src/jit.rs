//! Cranelift JIT backend.
//!
//! Each kernel compiles to `extern "C" fn(scalars: *const f64, vectors: *const
//! *const f64, out: *mut f64)`: one straight-line block that loads the
//! parameters it reads, evaluates the IR nodes in order, and stores the
//! outputs. Arithmetic uses Cranelift's IEEE-754 `fadd`/`fsub`/`fmul`/`fdiv`/
//! `fneg` (no contraction into FMA), `sqrt`/`fabs`/`floor`/`ceil`/`trunc`/
//! `nearest` are exact IEEE operations, and every library function is called
//! through a trampoline that invokes the interpreter's own Rust function
//! pointer — so compiled and interpreted results agree bit-for-bit.
//!
//! One process-wide `JITModule` owns all kernel code. Compiled code is never
//! freed: kernels are cached by semantic hash, so the code size is bounded by
//! the number of distinct kernels a process compiles.

use std::sync::{LazyLock, Mutex};

use cranelift_codegen::ir::{types, AbiParam, InstBuilder, MemFlagsData, UserFuncName, Value};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_codegen::Context;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{FuncId, Linkage, Module};

use crate::ir::{Node, Program};
use crate::KernelError;

/// The native kernel ABI.
pub(crate) type RawKernel = unsafe extern "C" fn(*const f64, *const *const f64, *mut f64);

/// Calls the interpreter's `fn(f64) -> f64` pointer (passed as an integer).
extern "C" fn trampoline_unary(f: usize, x: f64) -> f64 {
    // SAFETY: the JIT only ever passes the address of a `fn(f64) -> f64`
    // taken from the IR (`Fn1::f`), which outlives the process.
    let f: fn(f64) -> f64 = unsafe { std::mem::transmute::<usize, fn(f64) -> f64>(f) };
    f(x)
}

/// Calls the interpreter's `fn(f64, f64) -> f64` pointer.
extern "C" fn trampoline_binary(f: usize, a: f64, b: f64) -> f64 {
    // SAFETY: as above, for `Fn2::f`.
    let f: fn(f64, f64) -> f64 = unsafe { std::mem::transmute::<usize, fn(f64, f64) -> f64>(f) };
    f(a, b)
}

struct Jit {
    module: JITModule,
    ctx: Context,
    fctx: FunctionBuilderContext,
    unary: FuncId,
    binary: FuncId,
    next: u64,
}

// SAFETY: `JITModule` holds raw code pointers and boxed lookup closures that
// are not `Send` by type. Every access goes through the `Mutex` below, so the
// module is only ever used by one thread at a time; finalized code it hands
// out is immutable and safe to call from any thread.
unsafe impl Send for Jit {}

static JIT: LazyLock<Result<Mutex<Jit>, String>> = LazyLock::new(init);

/// Whether the host ISA has a Cranelift backend.
pub(crate) fn host_supported() -> bool {
    cranelift_native::builder().is_ok()
}

fn init() -> Result<Mutex<Jit>, String> {
    let mut flags = settings::builder();
    flags
        .set("opt_level", "speed")
        .map_err(|e| format!("cranelift flag opt_level: {e}"))?;
    let isa = cranelift_native::builder()
        .map_err(|e| format!("no Cranelift backend for this host: {e}"))?
        .finish(settings::Flags::new(flags))
        .map_err(|e| format!("cranelift ISA: {e}"))?;
    let mut jb = JITBuilder::with_isa(isa, cranelift_module::default_libcall_names());
    jb.symbol("sema_kernel_unary", trampoline_unary as *const u8);
    jb.symbol("sema_kernel_binary", trampoline_binary as *const u8);
    let mut module = JITModule::new(jb);
    let ptr = module.target_config().pointer_type();
    let mut unary_sig = module.make_signature();
    unary_sig.params.push(AbiParam::new(ptr));
    unary_sig.params.push(AbiParam::new(types::F64));
    unary_sig.returns.push(AbiParam::new(types::F64));
    let unary = module
        .declare_function("sema_kernel_unary", Linkage::Import, &unary_sig)
        .map_err(|e| e.to_string())?;
    let mut binary_sig = module.make_signature();
    binary_sig.params.push(AbiParam::new(ptr));
    binary_sig.params.push(AbiParam::new(types::F64));
    binary_sig.params.push(AbiParam::new(types::F64));
    binary_sig.returns.push(AbiParam::new(types::F64));
    let binary = module
        .declare_function("sema_kernel_binary", Linkage::Import, &binary_sig)
        .map_err(|e| e.to_string())?;
    let ctx = module.make_context();
    Ok(Mutex::new(Jit {
        module,
        ctx,
        fctx: FunctionBuilderContext::new(),
        unary,
        binary,
        next: 0,
    }))
}

/// Compile a program to native code.
pub(crate) fn compile(program: &Program) -> Result<RawKernel, KernelError> {
    let jit = JIT
        .as_ref()
        .map_err(|msg| KernelError::Backend { msg: msg.clone() })?;
    let mut guard = jit.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let jit = &mut *guard;
    let codegen = |msg: String| KernelError::Codegen {
        equation: program.name.clone(),
        msg,
    };

    let ptr = jit.module.target_config().pointer_type();
    jit.module.clear_context(&mut jit.ctx);
    let sig = &mut jit.ctx.func.signature;
    sig.params.push(AbiParam::new(ptr));
    sig.params.push(AbiParam::new(ptr));
    sig.params.push(AbiParam::new(ptr));
    let id_number = jit.next;
    jit.next += 1;
    jit.ctx.func.name = UserFuncName::user(0, id_number as u32);
    let unary_ref = jit
        .module
        .declare_func_in_func(jit.unary, &mut jit.ctx.func);
    let binary_ref = jit
        .module
        .declare_func_in_func(jit.binary, &mut jit.ctx.func);
    {
        let mut b = FunctionBuilder::new(&mut jit.ctx.func, &mut jit.fctx);
        let block = b.create_block();
        b.append_block_params_for_function_params(block);
        b.switch_to_block(block);
        b.seal_block(block);
        let scalars = b.block_params(block)[0];
        let vectors = b.block_params(block)[1];
        let out = b.block_params(block)[2];
        let flags = MemFlagsData::trusted();
        let mut bases: Vec<Option<Value>> = vec![None; program.min_vector_lens.len()];
        let mut values: Vec<Value> = Vec::with_capacity(program.nodes.len());
        for node in &program.nodes {
            let v = |id: u32| values[id as usize];
            let value = match *node {
                Node::Const(x) => b.ins().f64const(x),
                Node::Scalar(i) => b.ins().load(types::F64, flags, scalars, offset(i)?),
                Node::Elem { vector, index } => {
                    let base = match bases[vector as usize] {
                        Some(base) => base,
                        None => {
                            let base =
                                b.ins()
                                    .load(ptr, flags, vectors, offset_ptr(vector, ptr.bytes())?);
                            bases[vector as usize] = Some(base);
                            base
                        }
                    };
                    b.ins().load(types::F64, flags, base, offset(index)?)
                }
                Node::Neg(a) => b.ins().fneg(v(a)),
                Node::Add(x, y) => b.ins().fadd(v(x), v(y)),
                Node::Sub(x, y) => b.ins().fsub(v(x), v(y)),
                Node::Mul(x, y) => b.ins().fmul(v(x), v(y)),
                Node::Div(x, y) => b.ins().fdiv(v(x), v(y)),
                Node::Sqrt(a) => b.ins().sqrt(v(a)),
                Node::Abs(a) => b.ins().fabs(v(a)),
                Node::Floor(a) => b.ins().floor(v(a)),
                Node::Ceil(a) => b.ins().ceil(v(a)),
                Node::Trunc(a) => b.ins().trunc(v(a)),
                Node::Nearest(a) => b.ins().nearest(v(a)),
                Node::Call1(f, a) => {
                    let fp = b.ins().iconst(ptr, f.f as usize as i64);
                    let arg = v(a);
                    let call = b.ins().call(unary_ref, &[fp, arg]);
                    b.inst_results(call)[0]
                }
                Node::Call2(f, x, y) => {
                    let fp = b.ins().iconst(ptr, f.f as usize as i64);
                    let (xa, ya) = (v(x), v(y));
                    let call = b.ins().call(binary_ref, &[fp, xa, ya]);
                    b.inst_results(call)[0]
                }
            };
            values.push(value);
        }
        for (slot, &id) in program.outputs.iter().enumerate() {
            b.ins()
                .store(flags, values[id as usize], out, offset(slot as u32)?);
        }
        b.ins().return_(&[]);
        b.finalize(jit.module.target_config());
    }
    let name = format!("sema_kernel_{id_number}");
    let func_id = jit
        .module
        .declare_function(&name, Linkage::Local, &jit.ctx.func.signature)
        .map_err(|e| codegen(e.to_string()))?;
    jit.module
        .define_function(func_id, &mut jit.ctx)
        .map_err(|e| codegen(format!("{e:?}")))?;
    jit.module.clear_context(&mut jit.ctx);
    jit.module
        .finalize_definitions()
        .map_err(|e| codegen(e.to_string()))?;
    let code = jit.module.get_finalized_function(func_id);
    // SAFETY: `code` is the finalized entry of a function declared with the
    // `RawKernel` signature (three pointer parameters, no returns) under the
    // host's default C calling convention.
    Ok(unsafe { std::mem::transmute::<*const u8, RawKernel>(code) })
}

fn offset(slot: u32) -> Result<i32, KernelError> {
    i32::try_from(u64::from(slot) * 8).map_err(|_| KernelError::Codegen {
        equation: String::new(),
        msg: format!("slot {slot} exceeds the addressable kernel frame"),
    })
}

fn offset_ptr(slot: u32, bytes: u32) -> Result<i32, KernelError> {
    i32::try_from(u64::from(slot) * u64::from(bytes)).map_err(|_| KernelError::Codegen {
        equation: String::new(),
        msg: format!("vector slot {slot} exceeds the addressable kernel frame"),
    })
}
