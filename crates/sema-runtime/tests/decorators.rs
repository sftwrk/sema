//! User-defined decorators (§5.53): any Sema function is a decorator; `@name` /
//! `@name(args)` wraps a def, `call(fn, args)` proceeds, decorators stack
//! bottom-up, and a decorator can short-circuit.

use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn run(src: &str) -> Result<String, String> {
    // Content-hash the dir name so same-length sources don't collide in parallel.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("deco{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    sema_runtime::run_project(&root).map(|o| o.main_result.display())
}

#[test]
fn wrapping_decorator() {
    let out = run(
        "def shout(fn, args) -> any !{}:\n    return \"<<\" + call(fn, args) + \">>\"\n\n@shout\ndef greet(name: str) -> str !{}:\n    return \"hi \" + name\n\ndef main() -> str !{}:\n    return greet(\"sema\")\n",
    )
    .unwrap();
    assert_eq!(out, "<<hi sema>>");
}

#[test]
fn decorator_with_arguments() {
    let out = run(
        "def prefix(fn, args, tag: str) -> any !{}:\n    return tag + \": \" + call(fn, args)\n\n@prefix(\"LOG\")\ndef status() -> str !{}:\n    return \"ok\"\n\ndef main() -> str !{}:\n    return status()\n",
    )
    .unwrap();
    assert_eq!(out, "LOG: ok");
}

#[test]
fn decorator_keyword_arguments_fail_loudly() {
    let error = run(
        "def prefix(fn, args, tag: str) -> any !{}:\n    return tag + call(fn, args)\n\n@prefix(tag=\"LOG\")\ndef status() -> str !{}:\n    return \"ok\"\n\ndef main() -> str !{}:\n    return status()\n",
    )
    .unwrap_err();
    assert!(
        error.contains("does not support keyword arguments"),
        "{error}"
    );
}

#[test]
fn stacked_decorators_nest_bottom_up() {
    let out = run(
        "def shout(fn, args) -> any !{}:\n    return \"<<\" + call(fn, args) + \">>\"\ndef prefix(fn, args, t: str) -> any !{}:\n    return t + \":\" + call(fn, args)\n\n@shout\n@prefix(\"A\")\ndef f() -> str !{}:\n    return \"core\"\n\ndef main() -> str !{}:\n    return f()\n",
    )
    .unwrap();
    assert_eq!(out, "<<A:core>>");
}

#[test]
fn decorator_can_short_circuit() {
    let out = run(
        "def guard(fn, args) -> any !{}:\n    if len(args) == 0:\n        return \"DENIED\"\n    return call(fn, args)\n\n@guard\ndef needs(x: str) -> str !{}:\n    return \"got \" + x\n\ndef main() -> str !{}:\n    return needs(\"hi\")\n",
    )
    .unwrap();
    assert_eq!(out, "got hi");
}

#[test]
fn short_circuiting_decorator_cannot_bypass_function_contracts() {
    let out = run(
        "def ShortCircuit(fn, args) -> any !{}:\n    return 0\n\n@ShortCircuit\ndef identity(value: int) -> int !{}:\n    require value > 0\n    ensure result == value\n    check result == value\n    return value\n\ndef main() -> str !{}:\n    expect first = identity(-1):\n        return \"require bypassed\"\n    except ContractViolation as e:\n        expect second = identity(2):\n            return \"ensure bypassed\"\n        except ContractViolation as e:\n            return \"enforced\"\n",
    )
    .unwrap();
    assert_eq!(out, "enforced");
}

#[test]
fn stacked_short_circuiting_method_cannot_bypass_contracts() {
    let out = run(
        "def PassThrough(fn, args) -> any !{}:\n    return call(fn, args)\n\ndef ShortCircuit(fn, args) -> any !{}:\n    return 0\n\nstruct Box:\n    value: int\n    @ShortCircuit\n    @PassThrough\n    def identity(self, input: int) -> int !{}:\n        require input > 0\n        ensure result == self.value + input\n        check result == self.value + input\n        return self.value + input\n\ndef main() -> str !{}:\n    box = Box(value=5)\n    expect first = box.identity(-1):\n        return \"require bypassed\"\n    except ContractViolation as e:\n        expect second = box.identity(2):\n            return \"ensure bypassed\"\n        except ContractViolation as e:\n            return \"enforced\"\n",
    )
    .unwrap();
    assert_eq!(out, "enforced");
}

#[test]
fn short_circuiting_decorator_executes_public_check() {
    let error = run(
        "def ShortCircuit(fn, args) -> any !{}:\n    return 0\n\n@ShortCircuit\ndef checked() -> int !{}:\n    ensure result == 0\n    check 1 / 0 == 0\n    return 1\n\ndef main() -> int !{}:\n    return checked()\n",
    )
    .unwrap_err();
    assert!(error.contains("division by zero"), "{error}");
}

#[test]
fn decorator_execution_does_not_suppress_unrelated_contracts() {
    let error = run(
        "def fail() -> int !{}:\n    ensure false\n    return 1\n\ndef ShortCircuit(fn, args) -> any !{}:\n    return fail()\n\n@ShortCircuit\ndef wrapped() -> int !{}:\n    ensure result == 1\n    return 1\n\ndef main() -> int !{}:\n    return wrapped()\n",
    )
    .unwrap_err();
    assert!(error.contains("ensure failed in fail()"), "{error}");
}

#[test]
fn decorated_generic_uses_ordinary_runtime_annotation_coercion() {
    let out = run(
        "def Replace(fn, args) -> any !{}:\n    return args[0]\n\n@Replace\ndef identity[T](value: T) -> T !{}:\n    ensure result == value\n    return value\n\ndef main() -> str !{}:\n    return identity(\"ok\")\n",
    )
    .unwrap();
    assert_eq!(out, "ok");
}

#[test]
fn nested_def_decorator() {
    let out = run(
        "def shout(fn, args) -> any !{}:\n    return \"<<\" + call(fn, args) + \">>\"\n\ndef outer() -> str !{}:\n    @shout\n    def inner(v: str) -> str !{}:\n        return \"n-\" + v\n    return inner(\"x\")\n\ndef main() -> str !{}:\n    return outer()\n",
    )
    .unwrap();
    assert_eq!(out, "<<n-x>>");
}

#[test]
fn method_decorator_sees_self_and_args() {
    // A decorated struct method: decorator arg + explicit arg + self field.
    let out = run(
        "def prefix(fn, args, tag: str) -> any !{}:\n    return tag + \":\" + call(fn, args)\n\nstruct G:\n    name: str\n    @prefix(\"M\")\n    def tag(self, x: str) -> str !{}:\n        return x + \"/\" + self.name\n\ndef main() -> str !{}:\n    g = G(name=\"s\")\n    return g.tag(\"a\")\n",
    )
    .unwrap();
    assert_eq!(out, "M:a/s");
}

#[test]
fn decorator_forwards_kwargs() {
    // Keyword args on a decorated call must be normalized to positional and
    // forwarded (the (fn, args) protocol is positional; kwargs were being lost).
    let out = run(
        "def passthru(fn, args) -> any !{}:\n    return call(fn, args)\n\n@passthru\ndef g(a: str, sep: str = \"-\", b: str = \"z\") -> str !{}:\n    return a + sep + b\n\ndef main() -> str !{}:\n    return g(\"x\", b=\"y\")\n",
    )
    .unwrap();
    assert_eq!(out, "x-y");
}

#[test]
fn component_method_decorator() {
    // A user decorator on a DI component method wraps it, and the injected
    // dependency remains visible in the body.
    let out = run(
        "def shout(fn, args) -> any !{}:\n    return \"<<\" + call(fn, args) + \">>\"\n\nconfig Settings:\n    prefix: str = \"P-\"\n\ncomponent Printer:\n    inject:\n        cfg: Settings\n    @shout\n    def emit(self, msg: str) -> str !{}:\n        return cfg.prefix + msg\n\ncontainer App:\n    config Settings\n    bind Printer\n\ndef main() -> str !{}:\n    with App:\n        p = inject Printer\n        return p.emit(\"hi\")\n",
    )
    .unwrap();
    assert_eq!(out, "<<P-hi>>");
}

#[test]
fn aspect_and_user_decorator_on_method_coexist() {
    // A policy (aspect) decorator alongside a user decorator on a method must
    // still enforce — the wrapper path must not drop aspect decorators.
    let out = run(
        "policy NoExec:\n    forbid:\n        code.exec\n\ndef logged(fn, args) -> any !{}:\n    return call(fn, args)\n\nstruct W:\n    id: str\n    @logged\n    @NoExec\n    def run(self) -> None !{code.exec}:\n        pass\n\ndef main() -> str !{}:\n    w = W(id=\"a\")\n    expect w.run():\n        return \"reached\"\n    except Denied as e:\n        return \"denied\"\n",
    )
    .unwrap();
    assert_eq!(out, "denied");
}

#[test]
fn method_decorator_mutation_propagates() {
    // A decorated method that mutates self must persist the change (self is the
    // same receiver, not a copy).
    let out = run(
        "def id_dec(fn, args) -> any !{}:\n    return call(fn, args)\n\nstruct Acc:\n    n: int\n    @id_dec\n    def bump(self) -> int !{}:\n        self.n = self.n + 1\n        return self.n\n\ndef main() -> str !{}:\n    a = Acc(n=5)\n    r = a.bump()\n    return str(r) + \"/\" + str(a.n)\n",
    )
    .unwrap();
    assert_eq!(out, "6/6");
}
