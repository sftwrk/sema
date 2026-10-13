//! W2 numeric release gate: 50,000-case pinned-CPython differential evidence
//! plus release-scale canonical typed-key evidence (PRODUCTION-READINESS.md §W2).
//!
//! # Oracle pin
//! - Interpreter: named by `SEMA_W2_PYTHON`; there is no compiled-in default.
//!   Differential evidence only means something against an interpreter the
//!   operator names, and a developer-specific absolute path would make the gate
//!   unrunnable on every other machine. Expect CPython 3.12.x; `sys.version`
//!   and machine architecture are captured from the live subprocess and printed
//!   in `W2-EVIDENCE`. A cross-architecture oracle is rejected because platform
//!   libm may differ by an ULP even when each implementation matches native
//!   CPython.
//! - An unset or unusable oracle skips with an explicit cause unless
//!   `SEMA_REQUIRE_PYTHON_PARITY=1`, in which case the gate fails; release
//!   evidence runs export both variables.
//!
//! # Determinism
//! - Seed: splitmix64, `SEED = 0x53454D41_57324731` ("SEMA""W2G1"). Case `i`
//!   consumes exactly draws `4i..4i+3`. The Rust driver, the Python oracle
//!   (`tests/fixtures/numeric_oracle.py`), and the generated Sema program all
//!   re-derive the same stream; the oracle asserts the transmitted draws and
//!   the digest protocol proves the Sema-side regeneration case by case.
//!
//! # Case-count breakdown (50,000 total, chunked digests every 1,000)
//! - `int` lane, cases 0..24000: `+ - * // % & | ^ << >> **` and
//!   `< <= > >= == !=` round-robin over clusters around 0, ±2^53, ±2^63,
//!   full 64-bit words, 64..300-bit and 1000..8000-bit promoted integers.
//! - `divmod` lane, 24000..34000: `divmod` decomposition `(a//b, a%b)` plus
//!   the exact identity `a == (a//b)*b + a%b` for every nonzero divisor.
//! - `qq` lane, 34000..44000: exact `QQ` vs `fractions.Fraction` —
//!   `+ - * / // % **` (exponents −8..32), constructor canonicalization with
//!   signed denominators, comparisons; operand patterns QQ⊕QQ, QQ⊕int, int⊕QQ.
//! - `truediv` lane, 44000..47000: int `/` int with exact-ratio rounding,
//!   compared bit-exactly through `float.as_integer_ratio()` = Sema `QQ(f)`.
//! - `negexp` lane, 47000..48000: `a ** -k` (|a| ≤ 4096, k ≤ 6) float parity.
//! - `errz` lane, 48000..49000: `// % /` by zero, `QQ(a, 0)`, `QQ(0,d) ** -k`
//!   → Sema `DivisionByZero` ↔ CPython `ZeroDivisionError` (class 101).
//! - `errr` lane, 49000..50000: values straddling the 16,384-bit runtime
//!   ceiling (≈4,933 wire digits) for `* << **` → Sema `ResourceLimit` ↔
//!   modeled class 102; oversized `/` quotients → `OverflowError` ↔ 103;
//!   negative shift counts → `ValueError` ↔ 104.
//!
//! # Efficiency contract
//! ONE Python subprocess consumes all 50,000 cases over a JSON-lines pipe and
//! returns per-case encodings, parity classes, and chunk digests. ONE Sema
//! session per engine (tree-walker, then bytecode VM via
//! `sema_runtime::run_project_vm(.., true)`) evaluates the whole corpus by
//! regenerating it in-language and returning 50 chunk digests. Divergence
//! drill-down re-runs only the failing chunk in a per-case mode. Wall times
//! are recorded on the `W2-TIMING` lines; the gate never spawns per-case
//! processes.
//!
//! Bool never enters the Python parity corpus as a value: `true`/`1`
//! distinctness is a Sema-domain contract and is asserted in the typed-key
//! evidence instead.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Instant;

mod common;

const W2_PYTHON_ENV: &str = "SEMA_W2_PYTHON";
const SEED: u64 = 0x53454D41_57324731;
const GAMMA: u64 = 0x9E3779B97F4A7C15;
const MIX1: u64 = 0xBF58476D1CE4E5B9;
const MIX2: u64 = 0x94D049BB133111EB;
const M: u128 = (1 << 61) - 1;

const TOTAL: usize = 50_000;
const CHUNK: usize = 1_000;
const L_INT_END: usize = 24_000;
const L_DIVMOD_END: usize = 34_000;
const L_QQ_END: usize = 44_000;
const L_TRUEDIV_END: usize = 47_000;
const L_NEGEXP_END: usize = 48_000;
const L_ERRZ_END: usize = 49_000;

const OPS_INT: [&str; 17] = [
    "+", "-", "*", "//", "%", "&", "|", "^", "<<", ">>", "**", "<", "<=", ">", ">=", "==", "!=",
];
const OPS_QQ: [&str; 14] = [
    "+", "-", "*", "/", "//", "%", "**", "ctor", "<", "<=", "==", "!=", ">", ">=",
];

// ---------------------------------------------------------------------------
// Shared-spec mirror (PRNG, operands, encodings) used for protocol emission,
// coverage accounting, and independent expected values.
// ---------------------------------------------------------------------------

fn mix(mut z: u64) -> u64 {
    z ^= z >> 30;
    z = z.wrapping_mul(MIX1);
    z ^= z >> 27;
    z = z.wrapping_mul(MIX2);
    z ^ (z >> 31)
}

fn draw(j: u64) -> u64 {
    mix(SEED.wrapping_add((j + 1).wrapping_mul(GAMMA)))
}

fn signed64(d: u64) -> i128 {
    if d >= 1 << 63 {
        d as i128 - (1_i128 << 64)
    } else {
        d as i128
    }
}

/// Mirror of the shared operand spec. `Exact` carries values the driver can
/// hold natively; `Huge` carries the magnitude bit-length of promoted values.
#[derive(Clone, Copy, PartialEq, Debug)]
enum MirrorVal {
    Exact(i128),
    Huge { bits: u64, negative: bool },
}

fn build_int_mirror(r1: u64, r2: u64, cap: u8) -> (u8, MirrorVal) {
    let mut c = (r1 % 6) as u8;
    if cap == 1 && c == 5 {
        c = 4;
    }
    if cap == 2 && c >= 4 {
        c = 3;
    }
    let d = r2;
    let negative = (r1 >> 8) & 1 == 1;
    let value = match c {
        0 => return (0, MirrorVal::Exact((d % 129) as i128 - 64)),
        3 => return (3, MirrorVal::Exact(signed64(d))),
        1 => (1_i128 << 53) + ((d % 129) as i128 - 64),
        2 => (1_i128 << 63) + ((d % 129) as i128 - 64),
        4 => {
            let k = 64 + (d % 237);
            if k <= 126 {
                (1_i128 << k) + ((r1 >> 16) % 1_000_003) as i128
            } else {
                return (
                    4,
                    MirrorVal::Huge {
                        bits: k + 1,
                        negative,
                    },
                );
            }
        }
        _ => {
            let k = 1000 + (d % 7001);
            return (
                5,
                MirrorVal::Huge {
                    bits: k + 1,
                    negative,
                },
            );
        }
    };
    let signed = if negative { -value } else { value };
    (c, MirrorVal::Exact(signed))
}

fn emod_i(v: i128) -> u128 {
    v.rem_euclid(M as i128) as u128
}

fn enc_i_m(v: i128) -> u128 {
    (emod_i(v) * 2 + 3) % M
}

fn enc_q_m(n: i128, d: i128) -> u128 {
    (emod_i(n) * 7 + emod_i(d) * 11 + 13) % M
}

fn enc_pair_m(x: u128, y: u128) -> u128 {
    (x * 37 + y * 41 + 43) % M
}

fn fold_digest(dg: u128, e: u128) -> u128 {
    (dg * 61 + e + 1) % M
}

// ---------------------------------------------------------------------------
// Case schedule mirror (lane + op + which draws build which operand).
// ---------------------------------------------------------------------------

fn lane_of(i: usize) -> (&'static str, String) {
    if i < L_INT_END {
        ("int", OPS_INT[i % 17].to_string())
    } else if i < L_DIVMOD_END {
        ("divmod", "divmod".to_string())
    } else if i < L_QQ_END {
        ("qq", OPS_QQ[i % 14].to_string())
    } else if i < L_TRUEDIV_END {
        ("truediv", "/".to_string())
    } else if i < L_NEGEXP_END {
        ("negexp", "**".to_string())
    } else if i < L_ERRZ_END {
        ("errz", (i % 5).to_string())
    } else {
        ("errr", (i % 5).to_string())
    }
}

/// Operand mirrors for coverage accounting and echo cross-checking. Entries
/// are `(cluster, value)`; lanes without `build_int` operands contribute
/// synthetic cluster tags (word-sized exacts) or nothing.
fn case_operands(i: usize) -> Vec<(u8, MirrorVal)> {
    let (r1, r2, r3, r4) = (
        draw(4 * i as u64),
        draw(4 * i as u64 + 1),
        draw(4 * i as u64 + 2),
        draw(4 * i as u64 + 3),
    );
    // Nonzero-divisor fixup shared with the oracle and the Sema program.
    let fix_zero = |operand: (u8, MirrorVal)| match operand {
        (c, MirrorVal::Exact(0)) => (c, MirrorVal::Exact(1)),
        other => other,
    };
    if i < L_INT_END {
        let op = i % 17;
        match op {
            8 => vec![build_int_mirror(r1, r2, 2)],
            9 | 10 => vec![build_int_mirror(r1, r2, if op == 10 { 1 } else { 0 })],
            3 | 4 => vec![
                build_int_mirror(r1, r2, 0),
                fix_zero(build_int_mirror(r3, r4, 0)),
            ],
            _ => vec![build_int_mirror(r1, r2, 0), build_int_mirror(r3, r4, 0)],
        }
    } else if i < L_DIVMOD_END {
        vec![
            build_int_mirror(r1, r2, 0),
            fix_zero(build_int_mirror(r3, r4, 0)),
        ]
    } else if i < L_QQ_END {
        // Fraction-formatted echoes are skipped by the caller; only slots the
        // oracle echoes as plain integers must mirror exactly.
        let op = i % 14;
        let an = signed64(r1);
        let bn = signed64(r3);
        if op == 6 {
            return vec![
                (3, MirrorVal::Exact(an)),
                (3, MirrorVal::Exact((r3 % 41) as i128 - 8)),
            ];
        }
        if op == 7 {
            let sd = if bn == 0 { 1 } else { bn };
            return vec![(3, MirrorVal::Exact(an)), (3, MirrorVal::Exact(sd))];
        }
        let bn = if matches!(op, 3 | 4 | 5) && bn == 0 {
            1
        } else {
            bn
        };
        vec![(3, MirrorVal::Exact(an)), (3, MirrorVal::Exact(bn))]
    } else if i < L_TRUEDIV_END {
        vec![
            build_int_mirror(r1, r2, 1),
            fix_zero(build_int_mirror(r3, r4, 1)),
        ]
    } else {
        Vec::new()
    }
}

// ---------------------------------------------------------------------------
// Generated Sema program (shared spec, regenerated in-language).
// Operand cap/sign/zero fixups explicitly rebind mutable locals; loop digests
// keep no immutable per-iteration temporary in the shared runtime frame.
// ---------------------------------------------------------------------------

const GATE_TEMPLATE: &str = r#"def mix(z0: any) -> any !{}:
    z1 = (z0 ^ (z0 >> 30)) * 13787848793156543929
    z2 = z1 & 18446744073709551615
    z3 = (z2 ^ (z2 >> 27)) * 10723151780598845931
    z4 = z3 & 18446744073709551615
    return z4 ^ (z4 >> 31)

def draw(j: any) -> any !{}:
    return mix((@SEED@ + ((j + 1) * 11400714819323198485)) & 18446744073709551615)

def signed64(d: any) -> any !{}:
    if d >= 9223372036854775808:
        return d - 18446744073709551616
    return d

def build_int(r1: any, r2: any, cap: any) -> any !{}:
    mut c = r1 % 6
    if cap == 1 and c == 5:
        c = 4
    if cap == 2 and c >= 4:
        c = 3
    d = r2
    if c == 0:
        return (d % 129) - 64
    if c == 3:
        return signed64(d)
    if c == 1:
        v = 9007199254740992 + ((d % 129) - 64)
    elif c == 2:
        v = 9223372036854775808 + ((d % 129) - 64)
    elif c == 4:
        v = (1 << (64 + (d % 237))) + ((r1 >> 16) % 1000003)
    else:
        v = (1 << (1000 + (d % 7001))) + ((r1 >> 16) % 1000003)
    if ((r1 >> 8) & 1) == 1:
        return 0 - v
    return v

def enc_i(v: any) -> any !{}:
    return ((v % 2305843009213693951) * 2 + 3) % 2305843009213693951

def enc_b(v: any) -> any !{}:
    if v:
        return 10
    return 5

def enc_q(v: any) -> any !{}:
    return (((v.numerator % 2305843009213693951) * 7) + ((v.denominator % 2305843009213693951) * 11) + 13) % 2305843009213693951

def enc_f(v: any) -> any !{}:
    q = QQ(v)
    return (((q.numerator % 2305843009213693951) * 17) + ((q.denominator % 2305843009213693951) * 19) + 23) % 2305843009213693951

def enc_e(code: any) -> any !{}:
    return ((code * 29) + 31) % 2305843009213693951

def enc_pair(x: any, y: any) -> any !{}:
    return ((x * 37) + (y * 41) + 43) % 2305843009213693951

def fold_case(i: any, ae: any, be: any, rv: any) -> any !{}:
    return ((ae * 47) + (be * 53) + (rv * 59) + (i + 1)) % 2305843009213693951

def case_int(i: any) -> any !{}:
    r1 = draw(4 * i)
    r2 = draw((4 * i) + 1)
    r3 = draw((4 * i) + 2)
    r4 = draw((4 * i) + 3)
    op = i % 17
    if op == 8:
        a = build_int(r1, r2, 2)
        b = r3 % 15873
    elif op == 9:
        a = build_int(r1, r2, 0)
        b = r3 % 20000
    elif op == 10:
        a = build_int(r1, r2, 1)
        if (0 - 18446744073709551616) < a and a < 18446744073709551616:
            b = r3 % 65
        else:
            b = r3 % 54
    else:
        a = build_int(r1, r2, 0)
        mut b = build_int(r3, r4, 0)
        if (op == 3 or op == 4) and b == 0:
            b = 1
    if op == 0:
        rv = enc_i(a + b)
    elif op == 1:
        rv = enc_i(a - b)
    elif op == 2:
        rv = enc_i(a * b)
    elif op == 3:
        rv = enc_i(a // b)
    elif op == 4:
        rv = enc_i(a % b)
    elif op == 5:
        rv = enc_i(a & b)
    elif op == 6:
        rv = enc_i(a | b)
    elif op == 7:
        rv = enc_i(a ^ b)
    elif op == 8:
        rv = enc_i(a << b)
    elif op == 9:
        rv = enc_i(a >> b)
    elif op == 10:
        rv = enc_i(a ** b)
    elif op == 11:
        rv = enc_b(a < b)
    elif op == 12:
        rv = enc_b(a <= b)
    elif op == 13:
        rv = enc_b(a > b)
    elif op == 14:
        rv = enc_b(a >= b)
    elif op == 15:
        rv = enc_b(a == b)
    else:
        rv = enc_b(a != b)
    return fold_case(i, enc_i(a), enc_i(b), rv)

def case_divmod(i: any) -> any !{}:
    r1 = draw(4 * i)
    r2 = draw((4 * i) + 1)
    r3 = draw((4 * i) + 2)
    r4 = draw((4 * i) + 3)
    a = build_int(r1, r2, 0)
    mut b = build_int(r3, r4, 0)
    if b == 0:
        b = 1
    q = a // b
    r = a % b
    ok = a == ((q * b) + r)
    return fold_case(i, enc_i(a), enc_i(b), enc_pair(enc_pair(enc_i(q), enc_i(r)), enc_b(ok)))

def qq_apply(op: any, x: any, y: any) -> any !{}:
    if op == 0:
        return enc_q(x + y)
    if op == 1:
        return enc_q(x - y)
    if op == 2:
        return enc_q(x * y)
    if op == 3:
        return enc_q(x / y)
    if op == 4:
        return enc_i(x // y)
    if op == 5:
        return enc_q(x % y)
    if op == 8:
        return enc_b(x < y)
    if op == 9:
        return enc_b(x <= y)
    if op == 10:
        return enc_b(x == y)
    if op == 11:
        return enc_b(x != y)
    if op == 12:
        return enc_b(x > y)
    return enc_b(x >= y)

def case_qq(i: any) -> any !{}:
    r1 = draw(4 * i)
    r2 = draw((4 * i) + 1)
    r3 = draw((4 * i) + 2)
    r4 = draw((4 * i) + 3)
    op = i % 14
    pat = (i // 14) % 3
    mut an = signed64(r1)
    ad = 1 + (r2 % 4294967296)
    mut bn = signed64(r3)
    bd = 1 + (r4 % 4294967296)
    if op == 6:
        if an == 0:
            an = 1
        base = QQ(an, ad)
        e = (r3 % 41) - 8
        return fold_case(i, enc_q(base), enc_i(e), enc_q(base ** e))
    if op == 7:
        mut sd = signed64(r3)
        if sd == 0:
            sd = 1
        return fold_case(i, enc_i(an), enc_i(sd), enc_q(QQ(an, sd)))
    if (op == 3 or op == 4 or op == 5) and bn == 0:
        bn = 1
    if pat == 0:
        return fold_case(i, enc_q(QQ(an, ad)), enc_q(QQ(bn, bd)), qq_apply(op, QQ(an, ad), QQ(bn, bd)))
    if pat == 1:
        return fold_case(i, enc_q(QQ(an, ad)), enc_i(bn), qq_apply(op, QQ(an, ad), bn))
    return fold_case(i, enc_i(an), enc_q(QQ(bn, bd)), qq_apply(op, an, QQ(bn, bd)))

def case_truediv(i: any) -> any !{}:
    r1 = draw(4 * i)
    r2 = draw((4 * i) + 1)
    r3 = draw((4 * i) + 2)
    r4 = draw((4 * i) + 3)
    a = build_int(r1, r2, 1)
    mut b = build_int(r3, r4, 1)
    if b == 0:
        b = 1
    return fold_case(i, enc_i(a), enc_i(b), enc_f(a / b))

def case_negexp(i: any) -> any !{}:
    r1 = draw(4 * i)
    r2 = draw((4 * i) + 1)
    r4 = draw((4 * i) + 3)
    mut a = 1 + (r2 % 4096)
    if ((r1 >> 8) & 1) == 1:
        a = 0 - a
    e = 0 - (1 + (r4 % 6))
    return fold_case(i, enc_i(a), enc_i(e), enc_f(a ** e))

def err_op(sub: any, a: any, b: any, e: any) -> any !{}:
    if sub == 0:
        return a * b
    if sub == 1:
        return a << b
    if sub == 2:
        return a ** e
    if sub == 3:
        return a / b
    if sub == 4:
        return a << b
    if sub == 10:
        return a // b
    if sub == 11:
        return a % b
    if sub == 12:
        return a / b
    if sub == 13:
        return QQ(a, 0)
    return QQ(0, b) ** e

def err_enc_ok(sub: any, v: any) -> any !{}:
    if sub == 3 or sub == 12:
        return enc_f(v)
    if sub == 13 or sub == 14:
        return enc_q(v)
    return enc_i(v)

def err_case(sub: any, a: any, b: any, e: any) -> any !{}:
    expect v = err_op(sub, a, b, e):
        return err_enc_ok(sub, v)
    except DivisionByZero as x:
        return enc_e(101)
    except ResourceLimit as x:
        return enc_e(102)
    except OverflowError as x:
        return enc_e(103)
    except ValueError as x:
        return enc_e(104)
    except DomainError as x:
        return enc_e(105)
    except Error as x:
        return enc_e(199)

def case_errz(i: any) -> any !{}:
    r1 = draw(4 * i)
    r2 = draw((4 * i) + 1)
    r4 = draw((4 * i) + 3)
    sub = i % 5
    if sub == 3:
        av = signed64(r2)
        return fold_case(i, enc_i(av), enc_i(0), err_case(13, av, 0, 0))
    if sub == 4:
        d = 1 + (r2 % 4294967296)
        e = 0 - (1 + (r4 % 8))
        return fold_case(i, enc_q(QQ(0, d)), enc_i(e), err_case(14, 0, d, e))
    a = build_int(r1, r2, 0)
    if sub == 0:
        return fold_case(i, enc_i(a), enc_i(0), err_case(10, a, 0, 0))
    if sub == 1:
        return fold_case(i, enc_i(a), enc_i(0), err_case(11, a, 0, 0))
    return fold_case(i, enc_i(a), enc_i(0), err_case(12, a, 0, 0))

def case_errr(i: any) -> any !{}:
    r1 = draw(4 * i)
    r2 = draw((4 * i) + 1)
    r3 = draw((4 * i) + 2)
    r4 = draw((4 * i) + 3)
    sub = i % 5
    if sub == 0:
        a = (1 << (8000 + (r2 % 601))) + ((r1 >> 16) % 1000003)
        b = (1 << (8000 + (r4 % 601))) + ((r3 >> 16) % 1000003)
        return fold_case(i, enc_i(a), enc_i(b), err_case(0, a, b, 0))
    if sub == 1:
        a = signed64(r2)
        s = 16250 + (r4 % 301)
        return fold_case(i, enc_i(a), enc_i(s), err_case(1, a, s, 0))
    if sub == 2:
        mut a = (1 << (65 + (r2 % 236))) + ((r1 >> 16) % 1000003)
        if ((r1 >> 8) & 1) == 1:
            a = 0 - a
        e = 2000 + (r4 % 6000)
        return fold_case(i, enc_i(a), enc_i(e), err_case(2, a, 0, e))
    if sub == 3:
        mut a = (1 << (1200 + (r2 % 201))) + ((r1 >> 16) % 1000003)
        if ((r1 >> 8) & 1) == 1:
            a = 0 - a
        mut b = signed64(r4)
        if b == 0:
            b = 1
        return fold_case(i, enc_i(a), enc_i(b), err_case(3, a, b, 0))
    a = signed64(r2)
    s = 0 - (1 + (r4 % 64))
    return fold_case(i, enc_i(a), enc_i(s), err_case(4, a, s, 0))

def case_of(i: any) -> any !{}:
    if i < 24000:
        return case_int(i)
    if i < 34000:
        return case_divmod(i)
    if i < 44000:
        return case_qq(i)
    if i < 47000:
        return case_truediv(i)
    if i < 48000:
        return case_negexp(i)
    if i < 49000:
        return case_errz(i)
    return case_errr(i)

@MAIN@
"#;

const MAIN_DIGEST: &str = r#"def main() -> any !{}:
    mut out = []
    mut dg = 0
    mut i = @START@
    while i < @END@:
        dg = ((dg * 61) + case_of(i) + 1) % 2305843009213693951
        i = i + 1
        if (i % 1000) == 0:
            out.append(dg)
            dg = 0
    return out
"#;

const MAIN_DRILL: &str = r#"def main() -> any !{}:
    mut out = []
    mut i = @START@
    while i < @END@:
        out.append(case_of(i))
        i = i + 1
    return out
"#;

fn gate_source(start: usize, end: usize, drill: bool) -> String {
    let main = if drill { MAIN_DRILL } else { MAIN_DIGEST };
    GATE_TEMPLATE
        .replace("@MAIN@", main)
        .replace("@SEED@", &SEED.to_string())
        .replace("@START@", &start.to_string())
        .replace("@END@", &end.to_string())
}

// ---------------------------------------------------------------------------
// Harness plumbing.
// ---------------------------------------------------------------------------

fn project(name: &str, source: &str) -> PathBuf {
    let root = common::fixture_root("numeric-release-gate").join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn run_sema(name: &str, source: &str, vm: bool) -> String {
    let root = project(&format!("{name}-vm{vm}"), source);
    match sema_runtime::run_project_vm(&root, vm) {
        Ok(outcome) => outcome.main_result.display(),
        Err(error) => panic!("Sema run '{name}' (vm={vm}) failed: {error}"),
    }
}

/// Parse a displayed Sema list of integers, e.g. `[1, 2, 3]`.
fn parse_int_list(display: &str) -> Vec<u128> {
    let inner = display
        .trim()
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or_else(|| panic!("expected a list display, got: {display}"));
    if inner.trim().is_empty() {
        return Vec::new();
    }
    inner
        .split(',')
        .map(|item| {
            item.trim()
                .parse::<u128>()
                .unwrap_or_else(|error| panic!("non-integer list item '{item}': {error}"))
        })
        .collect()
}

/// Minimal extractor for the oracle's flat JSON lines: returns the raw text
/// of `"key":<value>` where value is a string or an integer. The oracle
/// asserts its echoes contain no quotes or escapes, so no unescaping is
/// needed.
fn jfield<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":");
    let at = line.find(&needle)? + needle.len();
    let rest = &line[at..];
    if let Some(stripped) = rest.strip_prefix('"') {
        let end = stripped.find('"')?;
        Some(&stripped[..end])
    } else {
        let end = rest
            .find([',', '}'])
            .unwrap_or_else(|| panic!("unterminated JSON field '{key}' in: {line}"));
        Some(rest[..end].trim())
    }
}

fn normalized_arch(arch: &str) -> String {
    match arch.trim().to_ascii_lowercase().as_str() {
        "aarch64" | "arm64" => "aarch64".to_string(),
        "amd64" | "x86_64" => "x86_64".to_string(),
        other => other.to_string(),
    }
}

fn python_binary() -> Option<(String, String)> {
    // No compiled-in interpreter path: an unset variable is "no oracle
    // configured", which flows into the same explicit-cause skip as a broken
    // one, so the lane can never quietly measure against an arbitrary Python.
    let Some(candidate) = std::env::var(W2_PYTHON_ENV).ok() else {
        assert_ne!(
            std::env::var("SEMA_REQUIRE_PYTHON_PARITY").as_deref(),
            Ok("1"),
            "{W2_PYTHON_ENV} is unset but the Python parity lane is required"
        );
        eprintln!(
            "W2-SKIP: no Python oracle configured; set {W2_PYTHON_ENV} to a CPython 3.12 \
             interpreter of this machine's architecture (NOT green evidence)"
        );
        return None;
    };
    let present = Command::new(&candidate)
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if present {
        let output = Command::new(&candidate)
            .args(["-c", "import platform; print(platform.machine())"])
            .output()
            .expect("query pinned Python oracle architecture");
        assert!(
            output.status.success(),
            "Python oracle architecture query failed"
        );
        let machine = String::from_utf8(output.stdout)
            .expect("Python oracle architecture must be UTF-8")
            .trim()
            .to_string();
        assert_eq!(
            normalized_arch(&machine),
            normalized_arch(std::env::consts::ARCH),
            "Python oracle architecture '{machine}' does not match the Sema test binary architecture '{}'; cross-architecture floating-point evidence is invalid",
            std::env::consts::ARCH
        );
        return Some((candidate, machine));
    }
    assert_ne!(
        std::env::var("SEMA_REQUIRE_PYTHON_PARITY").as_deref(),
        Ok("1"),
        "pinned Python oracle '{candidate}' is unavailable but required"
    );
    eprintln!(
        "W2-SKIP: pinned Python oracle '{candidate}' unavailable; \
         differential lane skipped with explicit cause (NOT green evidence)"
    );
    None
}

struct OracleRun {
    version: String,
    executable: String,
    encodings: Vec<u128>,
    classes: Vec<String>,
    echo_a: Vec<String>,
    echo_b: Vec<String>,
    echo_r: Vec<String>,
    digests: Vec<u128>,
    child: Child,
}

fn run_oracle(python: &str) -> OracleRun {
    let oracle = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("numeric_oracle.py");
    let mut child = Command::new(python)
        .arg(&oracle)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn pinned Python oracle");
    let mut stdin = child.stdin.take().expect("oracle stdin");
    let writer = std::thread::spawn(move || {
        let mut lines = String::with_capacity(TOTAL * 96 + 64);
        lines.push_str(&format!(
            "{{\"total\":{TOTAL},\"chunk\":{CHUNK},\"seed\":\"{SEED:x}\"}}\n"
        ));
        for i in 0..TOTAL {
            let (lane, op) = lane_of(i);
            let (r1, r2, r3, r4) = (
                draw(4 * i as u64),
                draw(4 * i as u64 + 1),
                draw(4 * i as u64 + 2),
                draw(4 * i as u64 + 3),
            );
            lines.push_str(&format!(
                "{{\"i\":{i},\"lane\":\"{lane}\",\"op\":\"{op}\",\
                 \"r1\":\"{r1}\",\"r2\":\"{r2}\",\"r3\":\"{r3}\",\"r4\":\"{r4}\"}}\n"
            ));
        }
        stdin.write_all(lines.as_bytes()).expect("write cases");
        drop(stdin);
    });
    let stdout = child.stdout.take().expect("oracle stdout");
    let mut reader = BufReader::new(stdout);
    let mut preamble = String::new();
    reader.read_line(&mut preamble).expect("oracle preamble");
    let version = jfield(&preamble, "version")
        .unwrap_or_else(|| panic!("oracle preamble missing version: {preamble}"))
        .to_string();
    let executable = jfield(&preamble, "executable")
        .unwrap_or_default()
        .to_string();
    let mut encodings = Vec::with_capacity(TOTAL);
    let mut classes = Vec::with_capacity(TOTAL);
    let mut echo_a = Vec::with_capacity(TOTAL);
    let mut echo_b = Vec::with_capacity(TOTAL);
    let mut echo_r = Vec::with_capacity(TOTAL);
    let mut digests = Vec::new();
    for line in reader.lines() {
        let line = line.expect("oracle line");
        if let Some(done) = jfield(&line, "done") {
            assert_eq!(done.parse::<usize>().unwrap(), TOTAL, "oracle truncated");
            let list_start = line.find('[').expect("digest list");
            let list_end = line.rfind(']').expect("digest list end");
            digests = line[list_start + 1..list_end]
                .split(',')
                .map(|d| d.trim().trim_matches('"').parse::<u128>().unwrap())
                .collect();
            break;
        }
        let i = jfield(&line, "i").unwrap().parse::<usize>().unwrap();
        assert_eq!(i, encodings.len(), "oracle case stream out of order");
        encodings.push(jfield(&line, "e").unwrap().parse::<u128>().unwrap());
        classes.push(jfield(&line, "cls").unwrap().to_string());
        echo_a.push(jfield(&line, "a").unwrap().to_string());
        echo_b.push(jfield(&line, "b").unwrap().to_string());
        echo_r.push(jfield(&line, "r").unwrap().to_string());
    }
    writer.join().expect("case writer thread");
    assert_eq!(
        encodings.len(),
        TOTAL,
        "oracle emitted {} cases",
        encodings.len()
    );
    OracleRun {
        version,
        executable,
        encodings,
        classes,
        echo_a,
        echo_b,
        echo_r,
        digests,
        child,
    }
}

/// Validate that the seeded corpus actually covers the W2-required clusters,
/// independently of the digest agreement: exact echoes for word-sized
/// operands (including the ±2^53 / ±2^63 belts) and bit-length echoes for
/// promoted operands.
fn validate_coverage(oracle: &OracleRun) {
    let mut counts = [0_usize; 6];
    let mut negatives = 0_usize;
    let mut verified = 0_usize;
    let mut skipped = 0_usize;
    for i in 0..TOTAL {
        let operands = case_operands(i);
        let echoes = [&oracle.echo_a[i], &oracle.echo_b[i]];
        for (slot, (cluster, value)) in operands.iter().enumerate() {
            counts[*cluster as usize] += 1;
            let echo = echoes[slot].as_str();
            match value {
                MirrorVal::Exact(v) => {
                    if *v < 0 {
                        negatives += 1;
                    }
                    // QQ-lane operand echoes are fraction- or int-formatted
                    // depending on the pattern; verify plain integers only.
                    if echo.contains('/') || echo.contains(':') {
                        skipped += 1;
                    } else {
                        assert_eq!(echo, v.to_string(), "case {i} operand {slot} echo mismatch");
                        verified += 1;
                    }
                }
                MirrorVal::Huge { bits, negative } => {
                    if *negative {
                        negatives += 1;
                    }
                    if let Some(rest) = echo.strip_prefix("int:") {
                        assert_eq!(
                            rest,
                            format!("{bits}b"),
                            "case {i} operand {slot} bit-length echo mismatch"
                        );
                        verified += 1;
                    } else {
                        skipped += 1;
                    }
                }
            }
        }
    }
    assert!(counts[0] >= 4000, "small cluster undersampled: {counts:?}");
    assert!(counts[1] >= 4000, "±2^53 cluster undersampled: {counts:?}");
    assert!(counts[2] >= 4000, "±2^63 cluster undersampled: {counts:?}");
    assert!(counts[3] >= 4000, "word cluster undersampled: {counts:?}");
    assert!(
        counts[4] >= 4000,
        "64..300-bit cluster undersampled: {counts:?}"
    );
    assert!(
        counts[5] >= 800,
        "1000..8000-bit cluster undersampled: {counts:?}"
    );
    assert!(
        negatives >= 8000,
        "negative operands undersampled: {negatives}"
    );
    assert!(verified >= 60_000, "too few verified echoes: {verified}");
    assert!(skipped <= 40_000, "echo verification degraded: {skipped}");
    // The ceiling-straddling error lanes must exercise BOTH outcomes.
    let mut straddle_ok = 0_usize;
    let mut straddle_limit = 0_usize;
    for i in L_ERRZ_END..TOTAL {
        if i % 5 <= 1 {
            match oracle.classes[i].as_str() {
                "ok" => straddle_ok += 1,
                "102" => straddle_limit += 1,
                other => panic!("unexpected straddle class {other} at case {i}"),
            }
        }
    }
    assert!(
        straddle_ok >= 10,
        "no successes near the ceiling: {straddle_ok}"
    );
    assert!(
        straddle_limit >= 10,
        "no limits near the ceiling: {straddle_limit}"
    );
    eprintln!(
        "W2-COVERAGE: clusters small={} near2^53={} near2^63={} word={} \
         mid={} big={} negatives={} echo-verified={} echo-skipped={} \
         ceiling-straddle ok={} limit={}",
        counts[0],
        counts[1],
        counts[2],
        counts[3],
        counts[4],
        counts[5],
        negatives,
        verified,
        skipped,
        straddle_ok,
        straddle_limit
    );
}

/// Drill into a divergent chunk with a per-case Sema run and report the exact
/// divergent cases with the oracle's operand/result echoes.
fn drill_divergences(oracle: &OracleRun, vm: bool, chunk: usize) -> Vec<String> {
    let start = chunk * CHUNK;
    let end = start + CHUNK;
    let display = run_sema(
        &format!("drill-{chunk}"),
        &gate_source(start, end, true),
        vm,
    );
    let sema_cases = parse_int_list(&display);
    assert_eq!(sema_cases.len(), CHUNK, "drill run returned a short list");
    let mut divergences = Vec::new();
    for (offset, sema_e) in sema_cases.iter().enumerate() {
        let i = start + offset;
        if *sema_e != oracle.encodings[i] {
            let (lane, op) = lane_of(i);
            divergences.push(format!(
                "case {i} lane={lane} op={op} a={} b={} python[{}]={} sema-enc={sema_e} python-enc={}",
                oracle.echo_a[i], oracle.echo_b[i], oracle.classes[i],
                oracle.echo_r[i], oracle.encodings[i]
            ));
        }
    }
    assert!(
        !divergences.is_empty(),
        "chunk {chunk} digest diverged but no case-level divergence found (vm={vm})"
    );
    divergences
}

// ---------------------------------------------------------------------------
// Tests.
// ---------------------------------------------------------------------------

/// Cross-implementation pin of the shared PRNG and encoding primitives. If
/// this fails, fix the primitives before reading anything into the 50k gate.
#[test]
fn w2_smoke_shared_primitives() {
    let source = format!(
        "{}\n{}",
        gate_source(0, 0, false),
        "def probe() -> any !{}:\n    return [draw(0), draw(1), draw(2), draw(3), enc_i(0 - 7), enc_q(QQ(2, 4)), enc_f(3 / 2), fold_case(0, 1, 2, 3)]\n"
    );
    // Replace main with a probe-forwarding main.
    let source = source.replace(
        "def main() -> any !{}:\n    mut out = []\n    mut dg = 0\n    mut i = 0\n    while i < 0:",
        "def unused_main_stub() -> any !{}:\n    mut out = []\n    mut dg = 0\n    mut i = 0\n    while i < 0:",
    ) + "\ndef main() -> any !{}:\n    return probe()\n";
    let expected = vec![
        draw(0) as u128,
        draw(1) as u128,
        draw(2) as u128,
        draw(3) as u128,
        enc_i_m(-7),
        enc_q_m(1, 2),
        (emod_i(3) * 17 + emod_i(2) * 19 + 23) % M,
        (47 + 2 * 53 + 3 * 59 + 1) % M,
    ];
    for vm in [false, true] {
        let display = run_sema("smoke-primitives", &source, vm);
        assert_eq!(parse_int_list(&display), expected, "vm={vm}");
    }
}

/// Pin the display forms the typed-key evidence relies on: int, float,
/// rational, and signed-zero renderings must be distinguishable.
#[test]
fn w2_smoke_display_forms() {
    let source = "def main() -> any !{}:\n    return [str(7), str(7.0), str(QQ(15, 2)), str(15 / 2), str(0.0), str(-0.0)]\n";
    for vm in [false, true] {
        let display = run_sema("smoke-display", source, vm);
        let inner = display
            .trim()
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or_else(|| panic!("expected list display: {display}"));
        let items: Vec<String> = inner
            .split(", ")
            .map(|item| item.trim_matches('"').to_string())
            .collect();
        assert_eq!(items.len(), 6, "vm={vm}: {display}");
        assert_eq!(items[0], "7", "vm={vm}");
        assert_ne!(
            items[1], items[0],
            "float display must differ from int (vm={vm})"
        );
        assert_eq!(items[2], "15/2", "vm={vm}");
        assert_eq!(items[3], "7.5", "vm={vm}");
        eprintln!(
            "W2-DISPLAY vm={vm}: int={} float={} rational={} half={} zero={} negzero={}",
            items[0], items[1], items[2], items[3], items[4], items[5]
        );
    }
}

/// Typed-error kinds the batched error lanes rely on, pinned in-language, and
/// the `divmod` builtin parity probe (Python `divmod(9, 4) == (2, 1)`).
#[test]
fn w2_smoke_error_kinds_and_divmod_gap() {
    let source = r#"def boom(mode: any) -> any !{}:
    if mode == 0:
        return 1 // 0
    if mode == 1:
        return 1 << 20000
    if mode == 2:
        return (1 << 1300) / 3
    if mode == 3:
        return 1 << (0 - 1)
    if mode == 4:
        return QQ(1, 0)
    return divmod(9, 4) == (2, 1) and divmod(-9, 4) == (-3, 3) and divmod(QQ(7, 2), 2) == (1, QQ(3, 2))

def kind_of(mode: any) -> any !{}:
    expect v = boom(mode):
        return "ok:" + str(v)
    except Error as e:
        return e.kind

def main() -> any !{}:
    return [kind_of(0), kind_of(1), kind_of(2), kind_of(3), kind_of(4), kind_of(5)]
"#;
    let mut divmod_outcomes = Vec::new();
    for vm in [false, true] {
        let display = run_sema("smoke-errors", source, vm);
        let inner = display
            .trim()
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or_else(|| panic!("expected list display: {display}"));
        let items: Vec<String> = inner
            .split(", ")
            .map(|item| item.trim_matches('"').to_string())
            .collect();
        assert_eq!(items[0], "DivisionByZero", "vm={vm}");
        assert_eq!(items[1], "ResourceLimit", "vm={vm}");
        assert_eq!(items[2], "OverflowError", "vm={vm}");
        assert_eq!(items[3], "ValueError", "vm={vm}");
        assert_eq!(items[4], "DivisionByZero", "vm={vm}");
        assert_eq!(items[5], "ok:true", "divmod parity probe (vm={vm})");
        divmod_outcomes.push(items[5].clone());
    }
    assert_eq!(
        divmod_outcomes[0], divmod_outcomes[1],
        "divmod probe diverged between engines"
    );
}

/// The W2 release gate: 50,000 seeded cases, one Python subprocess, one Sema
/// session per engine, chunked digest comparison, zero divergences required.
#[test]
fn w2_release_gate_50k_differential() {
    let Some((python, machine)) = python_binary() else {
        return;
    };
    let total_started = Instant::now();
    let oracle_started = Instant::now();
    let mut oracle = run_oracle(&python);
    let oracle_wall = oracle_started.elapsed();
    assert!(
        oracle.version.starts_with("3.12."),
        "unexpected oracle interpreter version: {}",
        oracle.version
    );
    eprintln!(
        "W2-EVIDENCE: python-exe={} python-version={} oracle-machine={} runtime-arch={}",
        oracle.executable,
        oracle.version,
        machine,
        std::env::consts::ARCH
    );

    // Independent fold of the oracle's per-case encodings must reproduce the
    // oracle's own chunk digests (protocol and fold integrity).
    let mut folded = Vec::with_capacity(TOTAL / CHUNK);
    let mut dg: u128 = 0;
    for (i, e) in oracle.encodings.iter().enumerate() {
        dg = fold_digest(dg, *e);
        if (i + 1) % CHUNK == 0 {
            folded.push(dg);
            dg = 0;
        }
    }
    assert_eq!(folded, oracle.digests, "oracle digest fold mismatch");
    assert_eq!(folded.len(), TOTAL / CHUNK);

    validate_coverage(&oracle);

    let source = gate_source(0, TOTAL, false);
    let mut engine_walls = Vec::new();
    let mut all_divergences = Vec::new();
    for vm in [false, true] {
        let engine_started = Instant::now();
        let display = run_sema("gate", &source, vm);
        let engine_wall = engine_started.elapsed();
        engine_walls.push((vm, engine_wall));
        let sema_digests = parse_int_list(&display);
        assert_eq!(
            sema_digests.len(),
            TOTAL / CHUNK,
            "engine vm={vm} returned {} chunk digests",
            sema_digests.len()
        );
        for (chunk, (sema_digest, oracle_digest)) in
            sema_digests.iter().zip(folded.iter()).enumerate()
        {
            if sema_digest != oracle_digest {
                let mut found = drill_divergences(&oracle, vm, chunk);
                for divergence in &mut found {
                    divergence.insert_str(0, &format!("[vm={vm}] "));
                }
                all_divergences.extend(found);
            }
        }
    }
    let status = oracle.child.wait().expect("oracle exit status");
    assert!(status.success(), "oracle exited nonzero: {status}");

    let total_wall = total_started.elapsed();
    eprintln!(
        "W2-TIMING: oracle={:.2?} tree-walker={:.2?} vm={:.2?} total={:.2?}",
        oracle_wall, engine_walls[0].1, engine_walls[1].1, total_wall
    );
    eprintln!(
        "W2-BREAKDOWN: int={L_INT_END} divmod={} qq={} truediv={} negexp={} \
         errz={} errr={} total={TOTAL} chunks={}",
        L_DIVMOD_END - L_INT_END,
        L_QQ_END - L_DIVMOD_END,
        L_TRUEDIV_END - L_QQ_END,
        L_NEGEXP_END - L_TRUEDIV_END,
        L_ERRZ_END - L_NEGEXP_END,
        TOTAL - L_ERRZ_END,
        TOTAL / CHUNK
    );
    if !all_divergences.is_empty() {
        for divergence in &all_divergences {
            eprintln!("W2-DIVERGENCE: {divergence}");
        }
        panic!(
            "W2 gate found {} divergent cases (full list above); first: {}",
            all_divergences.len(),
            all_divergences[0]
        );
    }
    eprintln!("W2-RESULT: 50000/50000 cases digest-identical in both engines");
}

// ---------------------------------------------------------------------------
// Release-scale typed-key evidence.
// ---------------------------------------------------------------------------

const DICT_SOURCE: &str = r#"import math

def enc_key(k: any) -> any !{}:
    q = QQ(k)
    return (((q.numerator % 2305843009213693951) * 7) + ((q.denominator % 2305843009213693951) * 11) + 13) % 2305843009213693951

def enc_i(v: any) -> any !{}:
    return ((v % 2305843009213693951) * 2 + 3) % 2305843009213693951

def enc_pair(x: any, y: any) -> any !{}:
    return ((x * 37) + (y * 41) + 43) % 2305843009213693951

def build_big(d0: any) -> any !{}:
    mut i = 0
    while i < 40000:
        f = i % 3
        if f == 0:
            d0[i] = i
            d0[1.0 * i] = i + 1
            d0[QQ(i, 1)] = 1000000 + i
        elif f == 1:
            d0[1.0 * i] = i
            d0[QQ(i, 1)] = i + 1
            d0[i] = 1000000 + i
        else:
            d0[QQ(i, 1)] = i
            d0[i] = i + 1
            d0[1.0 * i] = 1000000 + i
        i = i + 1
    mut i = 0
    while i < 30000:
        k = 18446744073709551616 + i
        if (i % 2) == 0:
            d0[k] = i
            d0[QQ(k, 1)] = i + 1
            d0[(k << 5) >> 5] = 2000000 + i
        else:
            d0[QQ(k, 1)] = i
            d0[(k << 5) >> 5] = i + 1
            d0[k] = 2000000 + i
        i = i + 1
    mut i = 0
    while i < 30000:
        n = (2 * i) + 1
        if (i % 2) == 0:
            d0[QQ(n, 2)] = i
            d0[n / 2] = 3000000 + i
        else:
            d0[n / 2] = i
            d0[QQ(n, 2)] = 3000000 + i
        i = i + 1
    return 1

def repr_expected(v: any) -> any !{}:
    if v >= 3000000:
        t = v - 3000000
        n = (2 * t) + 1
        if (t % 2) == 0:
            return str(QQ(n, 2))
        return str(n / 2)
    if v >= 2000000:
        t = v - 2000000
        k = 18446744073709551616 + t
        if (t % 2) == 0:
            return str(k)
        return str(QQ(k, 1))
    mut i = v - 1000000
    f = i % 3
    if f == 0:
        return str(i)
    if f == 1:
        return str(1.0 * i)
    return str(QQ(i, 1))

def nan_insert() -> any !{}:
    d1 = {}
    d1[math.nan] = 1
    return d1

def nan_probe() -> any !{}:
    expect v = nan_insert():
        return 0
    except TypeError as e:
        return 106
    except Error as e:
        return 199

def over_insert(d0: any) -> any !{}:
    d0[QQ(1, 3)] = 1
    return 1

def over_probe(d0: any) -> any !{}:
    expect v = over_insert(d0):
        return 0
    except ResourceLimit as e:
        return 102
    except Error as e:
        return 199

def edge_checks() -> any !{}:
    z = {}
    z[0.0] = 1
    z[-0.0] = 2
    mut zs = 0
    for k in z:
        if str(k) == str(0.0):
            zs = zs + 1
    mut zok = 0
    if len(z) == 1 and z[0.0] == 2 and z[-0.0] == 2 and zs == 1:
        zok = 1
    b = {}
    b[1] = 10
    b[true] = 20
    b[0] = 30
    b[false] = 40
    mut bok = 0
    if len(b) == 4 and b[1] == 10 and b[true] == 20 and b[0] == 30 and b[false] == 40 and (true in b) and (1 in b) and hash(true) != hash(1):
        bok = 1
    return zok + (2 * bok)

def main() -> any !{}:
    d0 = {}
    build_big(d0)
    n1 = len(d0)
    mut sok = 0
    if d0[7] == 1000007 and d0[QQ(7, 1)] == 1000007 and d0[7.0] == 1000007:
        sok = sok + 1
    if d0[18446744073709551623] == 2000007 and d0[QQ(18446744073709551623, 1)] == 2000007:
        sok = sok + 1
    if d0[QQ(15, 2)] == 3000007 and d0[7.5] == 3000007:
        sok = sok + 1
    if (7 in d0) and (7.0 in d0) and (QQ(15, 2) in d0) and (7.5 in d0):
        sok = sok + 1
    mut okr = 0
    mut dgs = 0
    mut dgo = 0
    mut j = 0
    for k in d0:
        if str(k) == repr_expected(d0[k]):
            okr = okr + 1
        entry = enc_pair(enc_key(k), enc_i(d0[k]))
        dgs = (dgs + entry) % 2305843009213693951
        dgo = ((dgo * 61) + entry + 1) % 2305843009213693951
        j = j + 1
    over = over_probe(d0)
    n2 = len(d0)
    d0[5] = 555
    mut rok = 0
    if len(d0) == n2 and d0[5] == 555 and d0[QQ(5, 1)] == 555:
        rok = 1
    return [n1, sok, okr, dgs, over, n2, rok, nan_probe(), edge_checks(), j, dgo]
"#;

/// Rust mirror of the order-independent typed-key content sum: keys fold in
/// value-canonical (representation-blind) form with their final value tags.
/// Iteration ORDER stability is asserted separately by comparing the ordered
/// digest across engines (canonical key order is a runtime detail the mirror
/// does not re-derive).
fn expected_dict_sum() -> u128 {
    let mut sum: u128 = 0;
    let mut fold = |num: i128, den: i128, value: i128| {
        let entry = enc_pair_m(enc_q_m(num, den), enc_i_m(value));
        sum = (sum + entry) % M;
    };
    for i in 0..40_000_i128 {
        fold(i, 1, 1_000_000 + i);
    }
    for t in 0..30_000_i128 {
        fold((1_i128 << 64) + t, 1, 2_000_000 + t);
    }
    for t in 0..30_000_i128 {
        fold(2 * t + 1, 2, 3_000_000 + t);
    }
    sum
}

/// Release-scale typed-key evidence: exactly 100,000 canonical slots (the
/// documented `MAX_DICT_ENTRIES` ceiling) built from mixed first
/// representations, slot identity across Int/BigInt/QQ/Float forms,
/// first-inserted representation preserved at scale, NaN rejection, the
/// 100,001st-entry typed failure, signed-zero collapse, Bool/Int domain
/// separation, and a stable content hash over iteration order (tree-walker ==
/// VM == independent Rust mirror).
#[test]
fn w2_typed_key_release_scale() {
    let expected = vec![
        100_000,             // len after canonical collapse
        4,                   // slot-identity checks
        100_000,             // first-representation matches during iteration
        expected_dict_sum(), // order-independent content sum (Rust mirror)
        102,                 // 100,001st entry -> typed ResourceLimit
        100_000,             // len unchanged after rejected insert
        1,                   // replacing an existing slot still allowed
        106,                 // NaN key -> typed TypeError
        3,                   // signed-zero collapse + Bool domain checks
        100_000,             // iteration count
    ];
    let started = Instant::now();
    let mut ordered_digests = Vec::new();
    for vm in [false, true] {
        let engine_started = Instant::now();
        let display = run_sema("typed-keys", DICT_SOURCE, vm);
        let outcome = parse_int_list(&display);
        assert_eq!(outcome.len(), 11, "typed-key outcome arity (vm={vm})");
        assert_eq!(
            outcome[..10],
            expected,
            "typed-key evidence mismatch (vm={vm})"
        );
        ordered_digests.push(outcome[10]);
        eprintln!(
            "W2-TIMING: typed-keys vm={vm} wall={:.2?}",
            engine_started.elapsed()
        );
    }
    assert_eq!(
        ordered_digests[0], ordered_digests[1],
        "iteration-order digest diverged between engines"
    );
    eprintln!(
        "W2-TYPED-KEYS: 100000 slots, mixed first representations, content sum {} \
         (Rust mirror) and iteration-order digest {} identical across engines \
         (total {:.2?})",
        expected[3],
        ordered_digests[0],
        started.elapsed()
    );
}
