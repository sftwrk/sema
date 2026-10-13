//! User-defined decorators (§5.53): any Sema function is a decorator; `@name` /
//! `@name(args)` wraps a def, `call(fn, args)` proceeds, decorators stack
//! bottom-up, and a decorator can short-circuit.

use std::fs;

use tempfile::TempDir;

mod common;

fn run(src: &str) -> Result<String, String> {
    // Content-hash the dir name so same-length sources don't collide in parallel.
    let root = common::fixture_root("deco");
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

fn cache_project(source: &str) -> TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("src")).unwrap();
    fs::write(root.path().join("src/main.sema"), source).unwrap();
    fs::write(root.path().join("sema.toml"), "[journal]\nlevel = 'off'\n").unwrap();
    root
}

#[test]
fn std_cache_forwards_authorized_effects_and_reuses_real_results() {
    let source = r#"from std.cache import memoize, memoize_disk
@memoize
def in_memory(text: str) -> int !{fs.write}:
    fs.append("memory-calls.txt", text)
    return len(text)
@memoize_disk
def on_disk(text: str) -> int !{fs.write}:
    fs.append("disk-calls.txt", text)
    return len(text)
def main() -> list[int] !{memory.read, memory.write, fs.read, fs.write}:
    return [in_memory("alpha"), in_memory("alpha"), on_disk("alpha"), on_disk("alpha")]
"#;
    for vm in [false, true] {
        let root = cache_project(source);
        let diagnostics = sema_runtime::check::check_project(root.path()).unwrap();
        assert!(
            diagnostics.is_empty(),
            "{:?}",
            diagnostics
                .iter()
                .map(|diagnostic| &diagnostic.message)
                .collect::<Vec<_>>()
        );
        for iteration in 1..=2 {
            let outcome = sema_runtime::run_project_vm(root.path(), vm).unwrap();
            assert_eq!(outcome.main_result.display(), "[5, 5, 5, 5]");
            assert_eq!(
                fs::read_to_string(root.path().join("memory-calls.txt")).unwrap(),
                "alpha".repeat(iteration)
            );
            assert_eq!(
                fs::read_to_string(root.path().join("disk-calls.txt")).unwrap(),
                "alpha"
            );
        }
    }
}

#[test]
fn std_cache_cannot_widen_caller_or_policy_authority() {
    let sources = [
        r#"from std.cache import memoize
@memoize
def effectful() -> int !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 7
def main() -> int !{memory.read, memory.write}:
    return effectful()
"#,
        r#"from std.cache import memoize
policy NoWrites:
    forbid:
        fs.write
@NoWrites
@memoize
def effectful() -> int !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 7
def main() -> int !{memory.read, memory.write, fs.write}:
    return effectful()
"#,
    ];
    for vm in [false, true] {
        for source in sources {
            let root = cache_project(source);
            let error = match sema_runtime::run_project_vm(root.path(), vm) {
                Ok(_) => panic!("memoization widened the caller or policy authority"),
                Err(error) => error,
            };
            assert!(
                error.contains("EffectViolation") || error.contains("Denied"),
                "{error}"
            );
            assert!(!root.path().join("unexpected.txt").exists());
        }
    }
}

#[test]
fn decorator_proceed_composes_stacked_and_decorated_wrappers() {
    let source = r#"from std.cache import memoize
def Pass(fn, args) -> any !{}:
    return call(fn, args)
@Pass
def WrappedPass(fn, args) -> any !{}:
    return call(fn, args)
@WrappedPass
@memoize
def effectful() -> int !{fs.write}:
    fs.append("calls.txt", "x")
    return 7
def main() -> list[int] !{memory.read, memory.write, fs.write}:
    return [effectful(), effectful()]
"#;
    for vm in [false, true] {
        let root = cache_project(source);
        let outcome = sema_runtime::run_project_vm(root.path(), vm).unwrap();
        assert_eq!(outcome.main_result.display(), "[7, 7]");
        assert_eq!(
            fs::read_to_string(root.path().join("calls.txt")).unwrap(),
            "x"
        );
    }
}

#[test]
fn decorator_proceed_does_not_grant_wrapper_or_helper_ambient_effects() {
    let sources = [
        r#"def Wrap(fn, args) -> any !{}:
    value = call(fn, args)
    expect fs.append("unexpected.txt", "x"):
        return -1
    except Denied as error:
        return value
@Wrap
def effectful() -> int !{fs.write}:
    fs.append("calls.txt", "x")
    return 7
def main() -> int !{fs.write}:
    return effectful()
"#,
        r#"def Wrap(fn, args) -> any !{}:
    expect value = call(fn, args):
        return -1
    except Error as error:
        expect fs.append("unexpected.txt", "x"):
            return -2
        except Denied as denied:
            return 7
@Wrap
def effectful() -> int !{fs.write}:
    fs.append("calls.txt", "x")
    return 1 // 0
def main() -> int !{fs.write}:
    return effectful()
"#,
    ];
    for vm in [false, true] {
        for source in sources {
            let root = cache_project(source);
            let outcome = sema_runtime::run_project_vm(root.path(), vm).unwrap();
            assert_eq!(outcome.main_result.display(), "7");
            assert_eq!(
                fs::read_to_string(root.path().join("calls.txt")).unwrap(),
                "x"
            );
            assert!(!root.path().join("unexpected.txt").exists());
        }
        let root = cache_project(
            r#"def narrow(fn, args) -> any !{}:
    return call(fn, args)
def Wrap(fn, args) -> any !{}:
    return narrow(fn, args)
@Wrap
def effectful() -> int !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 7
def main() -> str !{fs.write}:
    expect value = effectful():
        return "wrong"
    except Denied as error:
        return "denied"
"#,
        );
        let outcome = sema_runtime::run_project_vm(root.path(), vm).unwrap();
        assert_eq!(outcome.main_result.display(), "denied");
        assert!(!root.path().join("unexpected.txt").exists());
    }
}

#[test]
fn memory_cache_hits_recheck_caller_and_policy_authority() {
    let source = r#"from std.cache import memoize
policy NoWrites:
    forbid fs.write
@memoize
def effectful() -> int !{fs.write}:
    fs.append("calls.txt", "x")
    return 7
def narrow() -> int !{memory.read, memory.write}:
    return effectful()
def main() -> list[str] !{memory.read, memory.write, fs.write}:
    first = effectful()
    mut caller = "wrong"
    expect second = narrow():
        pass
    except Denied as error:
        caller = "denied"
    mut policy_verdict = "wrong"
    with policy(NoWrites):
        expect third = effectful():
            pass
        except Denied as error:
            policy_verdict = "denied"
    return [caller, policy_verdict]
"#;
    for vm in [false, true] {
        let root = cache_project(source);
        let outcome = sema_runtime::run_project_vm(root.path(), vm).unwrap();
        assert_eq!(outcome.main_result.display(), "[\"denied\", \"denied\"]");
        assert_eq!(
            fs::read_to_string(root.path().join("calls.txt")).unwrap(),
            "x"
        );
    }
}

#[test]
fn disk_cache_hits_recheck_authority_and_contracts_across_runs() {
    let definitions = r#"from std.cache import memoize_disk
policy NoWrites:
    forbid fs.write
@memoize_disk
def effectful() -> int !{fs.write, cache.permission}:
    ensure result == 7
    fs.append("calls.txt", "x")
    return 7
"#;
    let authorized =
        "def main() -> int !{fs.read, fs.write, cache.permission}:\n    return effectful()\n";
    for vm in [false, true] {
        let root = cache_project(&format!("{definitions}{authorized}"));
        assert_eq!(
            sema_runtime::run_project_vm(root.path(), vm)
                .unwrap()
                .main_result
                .display(),
            "7"
        );
        for (source, kind) in [
            (format!("{definitions}def main() -> int !{{fs.read, fs.write}}:\n    return effectful()\n"), "Denied"),
            (format!("{definitions}def main() -> int !{{fs.read, fs.write, cache.permission}}:\n    with policy(NoWrites):\n        return effectful()\n"), "Denied"),
            (format!("{}{authorized}", definitions.replace("ensure result == 7", "ensure result == 8")), "ContractViolation"),
            (format!("{}{authorized}", definitions.replace("ensure result == 7", "require false")), "ContractViolation"),
        ] {
            fs::write(root.path().join("src/main.sema"), source).unwrap();
            let error = match sema_runtime::run_project_vm(root.path(), vm) {
                Ok(_) => panic!("disk cache bypassed {kind}"),
                Err(error) => error,
            };
            assert!(error.contains(kind), "{error}");
            assert_eq!(fs::read_to_string(root.path().join("calls.txt")).unwrap(), "x");
        }
    }
}

#[test]
fn decorated_cache_still_requires_wrapper_storage_effects() {
    let source = r#"from std.cache import memoize
@memoize
def effectful() -> int !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 7
def main() -> int !{fs.write}:
    return effectful()
"#;
    for vm in [false, true] {
        let root = cache_project(source);
        let error = match sema_runtime::run_project_vm(root.path(), vm) {
            Ok(_) => panic!("wrapper storage effects were not admitted"),
            Err(error) => error,
        };
        assert!(error.contains("Denied"), "{error}");
        assert!(!root.path().join("unexpected.txt").exists());
    }
}

#[test]
fn decorator_proceed_expires_and_cannot_escape_through_tasks() {
    let sources = [
        r#"def Escape(fn, args) -> any !{}:
    return fn
@Escape
def effectful() -> any !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 7
def main() -> str !{fs.write}:
    saved = effectful()
    expect value = call(saved, []):
        return "wrong"
    except Denied as error:
        return "denied"
"#,
        r#"def Escape(fn, args) -> any !{memory.write}:
    memory.set("saved", fn)
    return 1 // 0
@Escape
def effectful() -> any !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 7
def main() -> str !{fs.write, memory.read, memory.write}:
    expect value = effectful():
        return "wrong"
    except Error as error:
        expect value = call(memory.get("saved"), []):
            return "wrong"
        except Denied as denied:
            return "denied"
"#,
        r#"def Deferred(fn, args) -> any !{agent.spawn}:
    task = spawn call(fn, args)
    return task
@Deferred
def effectful() -> any !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 7
def main() -> str !{fs.write, agent.spawn}:
    expect value = effectful():
        return "wrong"
    except TaskError as error:
        return error.cause.kind
"#,
    ];
    for vm in [false, true] {
        for (index, source) in sources.iter().enumerate() {
            let root = cache_project(source);
            let outcome = sema_runtime::run_project_vm(root.path(), vm).unwrap();
            assert_eq!(
                outcome.main_result.display(),
                if index == 2 { "Denied" } else { "denied" }
            );
            assert!(!root.path().join("unexpected.txt").exists());
        }
    }
}

#[test]
fn decorator_proceed_retry_retains_only_live_invocation_authority() {
    let source = r#"def Retry(fn, args) -> any !{}:
    expect value = call(fn, [true]):
        return -1
    except Error as error:
        return call(fn, [false])
@Retry
def effectful(fail: bool) -> int !{fs.write}:
    fs.append("calls.txt", "x")
    if fail:
        return 1 // 0
    return 7
def main() -> int !{fs.write}:
    return effectful(false)
"#;
    for vm in [false, true] {
        let root = cache_project(source);
        let outcome = sema_runtime::run_project_vm(root.path(), vm).unwrap();
        assert_eq!(outcome.main_result.display(), "7");
        assert_eq!(
            fs::read_to_string(root.path().join("calls.txt")).unwrap(),
            "xx"
        );
    }
}

#[test]
fn decorator_short_circuit_and_proceed_preserve_wrapper_policy_meet() {
    let sources = [
        r#"policy NoWrites:
    forbid fs.write
@NoWrites
def Restricted(fn, args) -> any !{}:
    return call(fn, args)
def Hit(fn, args) -> any !{}:
    return 7
@Hit
@Restricted
def effectful() -> int !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 7
def main() -> int !{fs.write}:
    return effectful()
"#,
        r#"policy NoWrites:
    forbid fs.write
def Restricted(fn, args) -> any !{}:
    with policy(NoWrites):
        return call(fn, args)
@Restricted
def effectful() -> int !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 7
def main() -> int !{fs.write}:
    return effectful()
"#,
    ];
    for vm in [false, true] {
        for source in sources {
            let root = cache_project(source);
            let error = match sema_runtime::run_project_vm(root.path(), vm) {
                Ok(_) => panic!("wrapper policy was bypassed"),
                Err(error) => error,
            };
            assert!(
                error.contains("Denied") && error.contains("NoWrites"),
                "{error}"
            );
            assert!(!root.path().join("unexpected.txt").exists());
        }
        let root = cache_project(
            r#"from guards import Restricted
def Hit(fn, args) -> any !{}:
    return 7
@Hit
@Restricted
def effectful() -> int !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 7
def main() -> int !{fs.write}:
    return effectful()
"#,
        );
        fs::write(
            root.path().join("src/guards.sema"),
            r#"policy NoWrites:
    forbid fs.write
policy attach NoWrites
pub def Restricted(fn, args) -> any !{}:
    return call(fn, args)
"#,
        )
        .unwrap();
        let error = match sema_runtime::run_project_vm(root.path(), vm) {
            Ok(_) => panic!("wrapper module policy was bypassed"),
            Err(error) => error,
        };
        assert!(
            error.contains("Denied") && error.contains("NoWrites"),
            "{error}"
        );
        assert!(!root.path().join("unexpected.txt").exists());
    }
}

#[test]
fn decorator_wildcard_still_requires_wildcard_caller_admission() {
    let source = r#"def Wide(fn, args) -> any !{*}:
    return call(fn, args)
@Wide
def effectful() -> int !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 7
def main() -> int !{fs.write}:
    return effectful()
"#;
    for vm in [false, true] {
        let root = cache_project(source);
        let error = match sema_runtime::run_project_vm(root.path(), vm) {
            Ok(_) => panic!("wildcard wrapper was treated as inferred forwarding"),
            Err(error) => error,
        };
        assert!(error.contains("Denied"), "{error}");
        assert!(!root.path().join("unexpected.txt").exists());
    }
}

#[test]
fn decorator_defaults_proceed_under_the_live_call_owner() {
    let source = r#"def Default(fn, args, value = call(fn, args)) -> any !{}:
    return value
@Default
def effectful() -> int !{fs.write}:
    fs.append("calls.txt", "x")
    return 7
def main() -> int !{fs.write}:
    return effectful()
"#;
    for vm in [false, true] {
        let root = cache_project(source);
        let outcome = sema_runtime::run_project_vm(root.path(), vm).unwrap();
        assert_eq!(outcome.main_result.display(), "7");
        assert_eq!(
            fs::read_to_string(root.path().join("calls.txt")).unwrap(),
            "x"
        );
    }
}

#[test]
fn decorator_proceed_is_revoked_after_circuit_suspension_in_a_live_session() {
    let root = cache_project(
        r#"def Remember(fn, args) -> any !{memory.write}:
    memory.set("saved", fn)
    return call(fn, args)
@Remember
def paused(text: str) -> str !{fs.write}:
    ready = signal[bool]("ready").wait()
    fs.append("unexpected.txt", text)
    return text
circuit owner(text: str) -> str !{memory.write, fs.write}:
    return paused(text)
pub def start(text: str) -> str !{memory.write, fs.write}:
    return owner(text)
pub def probe(text: str) -> str !{memory.read, fs.write}:
    expect value = call(memory.get("saved"), [text]):
        return "wrong"
    except Denied as error:
        return "denied"
"#,
    );
    let mut session = sema_runtime::Session::load(root.path()).unwrap();
    let error = session.call_str("main", "start", "x").unwrap_err();
    assert!(error.contains("NeedsSignal"), "{error}");
    assert_eq!(session.call_str("main", "probe", "x").unwrap(), "denied");
    assert!(!root.path().join("unexpected.txt").exists());
    session.close().unwrap();
}

#[test]
fn decorated_decorator_repeated_calls_get_fresh_nonreviving_proceed_lifetimes() {
    let source = r#"def Twice(inner, args) -> any !{}:
    first = call(inner, args)
    second = call(inner, args)
    return [first, second]
@Twice
def Remember(inner, args) -> any !{memory.read, memory.write}:
    if memory.has("previous"):
        expect value = call(memory.get("previous"), args):
            return -1
        except Denied as error:
            pass
    memory.set("previous", inner)
    return call(inner, args)
@Remember
def effectful() -> any !{fs.write}:
    fs.append("calls.txt", "x")
    return 7
def main() -> any !{memory.read, memory.write, fs.write}:
    values = effectful()
    expect value = call(memory.get("previous"), []):
        return -2
    except Denied as error:
        return values
"#;
    let keyword_source =
        source.replacen("call(inner, args)", "inner(inner=args[0], args=args[1])", 2);
    let variadic_source = source.replace(
        "def Remember(inner, args) -> any !{memory.read, memory.write}:",
        "def Remember(*packed) -> any !{memory.read, memory.write}:\n    inner = packed[0]\n    args = packed[1]",
    );
    for source in [source, &keyword_source, &variadic_source] {
        for vm in [false, true] {
            let root = cache_project(source);
            let outcome = sema_runtime::run_project_vm(root.path(), vm).unwrap();
            assert_eq!(outcome.main_result.display(), "[7, 7]");
            assert_eq!(
                fs::read_to_string(root.path().join("calls.txt")).unwrap(),
                "xx"
            );
        }
    }
}

#[test]
fn decorated_decorator_retry_gets_fresh_proceed_after_failed_invocation() {
    let source = r#"def Retry(inner, args) -> any !{}:
    expect value = call(inner, args):
        return value
    except Error as error:
        return call(inner, args)
@Retry
def Remember(inner, args) -> any !{memory.read, memory.write}:
    if memory.has("previous"):
        expect value = call(memory.get("previous"), args):
            return -1
        except Denied as error:
            pass
    memory.set("previous", inner)
    return call(inner, args)
@Remember
def effectful() -> int !{memory.read, memory.write, fs.write}:
    fs.append("calls.txt", "x")
    if not memory.has("attempted"):
        memory.set("attempted", true)
        return 1 // 0
    return 7
def main() -> int !{memory.read, memory.write, fs.write}:
    result = effectful()
    expect value = call(memory.get("previous"), []):
        return -2
    except Denied as error:
        return result
"#;
    let keyword_source =
        source.replacen("call(inner, args)", "inner(inner=args[0], args=args[1])", 2);
    for source in [source, &keyword_source] {
        for vm in [false, true] {
            let root = cache_project(source);
            let outcome = sema_runtime::run_project_vm(root.path(), vm).unwrap();
            assert_eq!(outcome.main_result.display(), "7");
            assert_eq!(
                fs::read_to_string(root.path().join("calls.txt")).unwrap(),
                "xx"
            );
        }
    }
}

#[test]
fn decorator_proceed_preserves_the_inner_callable_runtime_type() {
    let source = r#"def Classify(inner, args) -> any !{}:
    return inner is fn
def Pass(inner, args) -> any !{}:
    return call(inner, args)
@Classify
def ordinary() -> any !{}:
    return 7
@Classify
@Pass
def stacked() -> any !{}:
    return 7
def main() -> list[bool] !{}:
    return [ordinary(), stacked()]
"#;
    for vm in [false, true] {
        let root = cache_project(source);
        let outcome = sema_runtime::run_project_vm(root.path(), vm).unwrap();
        assert_eq!(outcome.main_result.display(), "[true, false]");
    }
}

#[test]
fn keyword_bound_proceed_is_revoked_when_a_later_default_fails() {
    let source = r#"def save_and_fail(inner) -> int !{memory.write}:
    memory.set("failed", inner)
    return 1 // 0
def Retry(wrapper, args) -> any !{memory.read, fs.write}:
    expect value = wrapper(inner=args[0], args=args[1]):
        return -1
    except Error as error:
        expect value = call(memory.get("failed"), []):
            return -2
        except Denied as denied:
            return wrapper(args=args[1], ready=0, inner=args[0])
@Retry
def Remember(inner, args, ready = save_and_fail(inner)) -> any !{memory.write}:
    return call(inner, args)
@Remember(0)
def effectful() -> int !{fs.write}:
    fs.append("calls.txt", "x")
    return 7
def main() -> int !{memory.read, memory.write, fs.write}:
    result = effectful()
    expect value = call(memory.get("failed"), []):
        return -3
    except Denied as error:
        return result
"#;
    for vm in [false, true] {
        let root = cache_project(source);
        let outcome = sema_runtime::run_project_vm(root.path(), vm).unwrap();
        assert_eq!(outcome.main_result.display(), "7");
        assert_eq!(
            fs::read_to_string(root.path().join("calls.txt")).unwrap(),
            "x"
        );
    }
}

#[test]
fn keyword_wrapper_calls_validate_arguments_before_defaults_or_body() {
    for (invocation, syntax_rejection) in [
        ("wrapper(inner=args[0], args=args[1], unknown=7)", false),
        ("wrapper(args[0], inner=args[0], args=args[1])", false),
        ("wrapper(inner=args[0], inner=args[0], args=args[1])", true),
    ] {
        let source = format!(
            r#"def default_value(inner) -> int !{{fs.write}}:
    fs.append("default.txt", "x")
    return 0
def Invoke(wrapper, args) -> any !{{}}:
    return {invocation}
@Invoke
def Remember(inner, args, ready = default_value(inner)) -> any !{{fs.write}}:
    return call(inner, args)
@Remember(0)
def effectful() -> int !{{fs.write}}:
    fs.append("body.txt", "x")
    return 7
def main() -> str !{{fs.write}}:
    expect value = effectful():
        return "wrong"
    except TypeError as error:
        return "rejected"
"#
        );
        // Syntax admission precedes engine selection; exercise it once.
        for vm in [false, true]
            .into_iter()
            .take(if syntax_rejection { 1 } else { 2 })
        {
            let root = cache_project(&source);
            let outcome = sema_runtime::run_project_vm(root.path(), vm);
            if syntax_rejection {
                let error = outcome
                    .err()
                    .expect("duplicate keywords must fail before execution");
                assert!(
                    error.contains("parse error") && error.contains("duplicate keyword argument"),
                    "{error}"
                );
            } else {
                assert_eq!(outcome.unwrap().main_result.display(), "rejected");
            }
            assert!(!root.path().join("default.txt").exists());
            assert!(!root.path().join("body.txt").exists());
        }
    }
}

#[test]
fn keyword_meta_decorator_preserves_bound_method_receiver_and_effects() {
    let source = r#"def Twice(wrapper, args) -> any !{}:
    first = wrapper(args=args[1], inner=args[0])
    second = wrapper(inner=args[0], args=args[1])
    return [first, second]
@Twice
def Pass(inner, args, *extra, **named) -> any !{}:
    return call(inner, args)
struct Counter:
    n: int
    @Pass
    def step(self) -> any !{fs.write}:
        self.n = self.n + 1
        fs.append("calls.txt", str(self.n))
        return self.n
def main() -> any !{fs.write}:
    counter = Counter(n=0)
    values = counter.step()
    return [values, counter.n]
"#;
    for vm in [false, true] {
        let root = cache_project(source);
        let outcome = sema_runtime::run_project_vm(root.path(), vm).unwrap();
        assert_eq!(outcome.main_result.display(), "[[1, 2], 2]");
        assert_eq!(
            fs::read_to_string(root.path().join("calls.txt")).unwrap(),
            "12"
        );
    }
}
