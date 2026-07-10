# W2Gate — Numeric release gate (PRODUCTION-READINESS.md §W2)

Lane: differential-testing engineer, wave 1. Status: **GREEN** (all acceptance items met; one language gap reported to Main).

## What landed (new files only)

| File | Purpose |
|---|---|
| `sema/crates/sema-runtime/tests/numeric_release_gate.rs` | W2 release gate: 50,000-case pinned-CPython differential + release-scale typed-key evidence + primitives/display/error-kind smokes |
| `sema/crates/sema-runtime/tests/fixtures/numeric_oracle.py` | Pinned-CPython JSON-lines batch oracle (one subprocess for all 50k cases) |
| `sema/.sema/wave1-reports/W2Gate.md` | this report |

No other files touched. Nothing committed.

## Toolchain / oracle pins

- cargo 1.92.0 (Homebrew), rustc 1.92.0 (ded5c06cf 2025-12-08), `RUSTC=/opt/homebrew/bin/rustc RUSTDOC=/opt/homebrew/bin/rustdoc`, `CARGO_TARGET_DIR=/tmp/sema-target-w2gate` (isolated).
- Python oracle: `/Users/xpitfire/workspace/cortex/.venv/bin/python3`, `sys.version` captured live: `3.12.12 | packaged by conda-forge | (main, Oct 22 2025, 23:34:53) [Clang 19.1.7]`. No pip installs needed (stdlib `int`/`fractions.Fraction` only).
- Evidence runs exported `SEMA_REQUIRE_PYTHON_PARITY=1` — the skip-with-cause path (other machines) cannot silently pass here; the pinned upstream actually executed.

## Design

- **Determinism**: splitmix64, seed `0x53454D41_57324731` ("SEMA""W2G1"); case `i` consumes exactly draws `4i..4i+3`. Three independent implementations of the shared spec (Rust driver, Python oracle, generated Sema program); the oracle asserts the transmitted draw stream, and per-case fold digests prove Sema's in-language regeneration case by case.
- **Efficiency contract**: ONE Python subprocess (JSON-lines: all 50k cases in, per-case encodings + parity classes + 50 chunk digests out); ONE Sema session per engine — the generated program regenerates the corpus in-language and returns 50 chunk digests (1,000 cases each). Divergence drill-down (only on digest mismatch) re-runs a single chunk in per-case mode. Zero per-case process spawns.
- **Encoding**: domain-tagged folds over M = 2^61−1 (int/bool/QQ/float-as-exact-ratio/error-class), so int-vs-QQ-vs-float domain drift and value drift are both caught; floats compare bit-exactly via `float.as_integer_ratio()` ⟷ Sema `QQ(f)` (no float-formatting dependence).
- **Error parity classes**: Sema `DivisionByZero`↔`ZeroDivisionError`(101), `ResourceLimit`↔oracle-modeled 16,384-bit ceiling (102: `*`, `<<`, `**` pre/post checks mirrored exactly), `OverflowError`↔`OverflowError` (103, `/` quotient > f64), `ValueError`↔`ValueError` (104, negative shifts). Error lanes run through `expect/except` in-language (batched, same session); hot lanes are `expect`-free so the bytecode VM compiles them (VM wall < tree-walker wall confirms engagement).
- **Bool** never enters the Python parity corpus: `true`/`1` distinctness is a Sema-domain contract, asserted in the typed-key evidence.

## Case-count breakdown (50,000; chunk = 1,000)

| Lane | Cases | Content |
|---|---|---|
| int | 24,000 | `+ - * // % & | ^ << >> **` + `< <= > >= == !=` over clusters: small, ±2^53, ±2^63, full 64-bit, 64–300-bit, 1000–8000-bit |
| divmod | 10,000 | `(a//b, a%b)` vs CPython `divmod` + exact `a == (a//b)*b + a%b` for every nonzero divisor (identity folded on both sides) |
| qq | 10,000 | QQ vs `Fraction`: `+ - * / // % **`(exp −8..32), ctor canonicalization (signed denominators), comparisons; patterns QQ⊕QQ / QQ⊕int / int⊕QQ |
| truediv | 3,000 | int `/` int exact-ratio rounding, bit-exact via integer-ratio encoding |
| negexp | 1,000 | `a ** -k` (|a| ≤ 4096, k ≤ 6) float parity |
| errz | 1,000 | `// % /` by 0, `QQ(a,0)`, `QQ(0,d) ** -k` → 101 |
| errr | 1,000 | 16,384-bit ceiling straddles (`* << **` → 102; 86 ok / 314 limit both outcomes exercised), `/` overflow → 103, negative shift → 104 |

Coverage independently validated from oracle echoes (not just digest agreement): clusters small=11,633 / near-2^53=11,538 / near-2^63=11,576 / word=32,277 / mid=12,639 / big=10,101; negatives=44,969; 77,300 operand echoes verified exactly (word-sized decimal-exact incl. the ±2^53/±2^63 belts; promoted values by exact bit-length).

## Typed-key release-scale evidence

Exactly 100,000 canonical slots (== documented `MAX_DICT_ENTRIES` ceiling) built in one Sema dict from mixed FIRST representations (rotating int/float/QQ first-forms; 40k small ints, 30k BigInt 2^64+t, 30k half-odd rationals), then:
- slot identity across forms (`d[7]==d[QQ(7,1)]==d[7.0]`, BigInt/QQ, QQ/float) — 4/4 checks;
- first-inserted representation preserved for all 100,000 slots (str-form check per slot, value-tag invertible; self-calibrating against same-form constructors);
- content hash: order-independent sum == independent Rust mirror (16276416605000); iteration-order digest identical tree-walker vs VM (418557164330895150) — stable canonical order;
- 100,001st distinct key → typed `ResourceLimit` (fail-closed), len unchanged, replacing existing slots still allowed;
- NaN key → typed `TypeError`; signed-zero collapse (`0.0`/`-0.0` one slot, first repr kept); `true`/`1`, `false`/`0` remain distinct slots with distinct hashes.

## Commands + exit codes (evidence)

```
$ export RUSTC=/opt/homebrew/bin/rustc RUSTDOC=/opt/homebrew/bin/rustdoc \
         CARGO_TARGET_DIR=/tmp/sema-target-w2gate SEMA_REQUIRE_PYTHON_PARITY=1
$ cargo test -q -p sema-runtime --test numeric_release_gate -- --test-threads=1 --nocapture
  test result: ok. 5 passed; 0 failed          -> test_exit=0
$ cargo build -q                                -> build_exit=0   (0 warnings)
```

Re-verification after sibling lane EqBigInt landed sema-core/sema-math changes
(equation exactness, `Tok::Float` source text) — current tree:

```
$ cargo test -q -p sema-runtime --test numeric_release_gate -- --test-threads=1
  test result: ok. 5 passed; 0 failed; finished in 34.02s   -> exit=0
```

Key emitted evidence lines:
```
W2-EVIDENCE: python-exe=/Users/xpitfire/workspace/cortex/.venv/bin/python3 python-version=3.12.12 | packaged by conda-forge | ...
W2-RESULT: 50000/50000 cases digest-identical in both engines
W2-TIMING: oracle=651.58ms tree-walker=9.33s vm=6.59s total=16.58s
W2-TIMING: typed-keys vm=false wall=8.24s ; vm=true wall=7.81s
full 5-test wall: 32.90s  (budget ~5min; VM < tree-walker => VM path engaged)
W2-DIVMOD-PROBE vm=false|true: divmod(9, 4) -> NameError
```

## Divergences / gaps (handed to Main via irc)

1. **`divmod` builtin absent** — `divmod(9, 4)` raises typed `NameError` in both engines (pinned by `w2_smoke_error_kinds_and_divmod_gap`, engine-consistent). Semantics are covered via `(a//b, a%b)` (10k cases green vs CPython `divmod`), but §W2's "define `/ // % divmod` together" needs the builtin registered. Kept OUT of the 50k parity corpus: it is a typed absence (no silent no-op), not a semantic divergence.
2. **Dict iteration order** is canonical-key order (BTreeMap), not insertion order. "First-inserted representation preserved" fully holds; flagged in case any spec wording assumes insertion-order iteration.
3. Zero arithmetic divergences in the 50,000-case corpus; both straddle outcomes (ok/limit) exercised at the ceiling.

## Honest limits

- `negexp`/float-pow parity relies on both runtimes calling the same macOS system libm; drill-down would localize any cross-platform drift to exact cases.
- The oracle's class-102 lane deliberately models Sema's documented ceiling (CPython has none) — it verifies the contract, not an upstream-native behavior.
- Sema-side wall times include per-session parse+load of the generated ~450-line program (one session per engine per contract).
- The one-time first build of the isolated target dir (~2 min) is excluded from gate wall times.
