# FuzzHarness — deterministic fuzz gate (W7)

Toolchain: cargo 1.92.0 / rustc 1.92.0 (ded5c06cf 2025-12-08), Homebrew; `CARGO_TARGET_DIR=/tmp/sema-target-fuzz`.

## Deliverables
- `crates/sema-core/tests/fuzz_parser.rs` — lexer/parser fuzz (mutation of ≤10 harvested example files, grammar-aware generator, indentation lane, ceiling boundary set, parse-twice AST-digest round-trip).
- `crates/sema-runtime/tests/fuzz_gate.rs` — JSON (public `parse_json_with_limits`/`encode_json`), YAML via `yaml.decode` through one `Session` wrapper, `sema.toml` via `Session::load` temp projects.
- Seeds documented in-file: SplitMix64, core `0x53454D41_00010001`, runtime `0x53454D41_00020001`, per-lane `seed ^ LANE_TAG`.

## Acceptance evidence (exit codes explicit)
| Command | Result | Wall |
|---|---|---|
| `cargo build -q` (workspace) | exit=0, 0 warnings | — |
| `cargo test -q -p sema-core --test fuzz_parser` | 4 passed, exit=0 | 3.28s |
| `cargo test -q -p sema-runtime --test fuzz_gate` | 6 passed, exit=0 | 21.30s |
| `cargo test -q -p sema-runtime --lib yaml` | 8 passed, exit=0 | 0.00s |
| `cargo test -q -p sema-runtime --test examples_run --test config_typed_map` (yaml-adjacent) | 3 passed, exit=0 | 1.03s |

Note: `cargo test -q` captures passing-test stdout; metrics below from the same code with `-- --nocapture`.

## Case counts (printed by the gates)
| Lane | Cases | ok / typed_err | round_trips | max_err_bytes | Elapsed |
|---|---|---|---|---|---|
| core mutation | 60,010 | 5,577 / 54,433 | 10 (harvest, enforced) | 194 | 2.72s |
| core grammar | 45,000 | 26,501 / 18,499 | 9,071 | 69 | 3.14s |
| core indent | 8,000 | 16 / 7,984 | — | 60 | 0.03s |
| core ceilings | 7 | exact-boundary asserts | — | — | 0.09s |
| json-gen | 30,000 | 12,996 / 17,004 | 12,996 encode fixpoints | 61 | 0.18s |
| json-mut | 12,000 | 504 / 11,496 | — | 71 | 0.09s |
| json-boundary | 12 | 4 / 8 (exact limits) | — | 51 | 0.21s |
| yaml (Session) | 4,000 | 1,264 / 2,736 | — | 119 | 16.1s |
| yaml-reject | 21 | 7 / 14 | — | 80 | 0.26s |
| toml | 409 | 11 / 398 | — | 107 | 3.11s |
| **Total** | **159,459** | | | | **≈24s wall** |

Invariants per case: no unwind (catch_unwind = failure), Ok or typed error, error non-empty and ≤16 KiB, ceilings reject with the documented message (lexer 8 MiB/250k-token/4300-digit, parser 256-frame; JSON 8 MiB/depth-128/100k-member/1 MiB-string exact ±1; sema.toml 256 KiB/1024-entry/depth-8/64 KiB-string). Byte-limit rejections asserted to be the entry-guard error (rejection before parse-proportional work). Panics are bisection-minimized before reporting.

## Found defects
1. **FIXED — yaml.rs unbounded recursion → stack overflow (SIGABRT).** `yaml.decode("a: " + "["*65536 + "1" + "]"*65536)` aborted the process (flow `value→seq→value` recursion; block `parse_block→parse_mapping` similarly unguarded). Fix: `MAX_NESTING_DEPTH = 128` (parity with JSON depth limit) threaded through block + flow parsing; error `yaml: nesting exceeds the 128-level limit (line N)`. Guard validated in-gate at depths 64/512/4096/65536.
2. **FIXED — yaml.rs silent acceptance of unsupported constructs at key position.** `&a: 1`, `<<: base` parsed as plain string keys despite the documented loud-rejection contract (value/item positions already rejected). Fix: `reject_unsupported` on unquoted keys in `split_key`; quoted keys stay ordinary strings. Both fixes in `crates/sema-runtime/src/yaml.rs` (unowned, small); all 8 yaml unit tests + examples_run/config_typed_map still green.
3. **RECORDED, NOT FIXED — yaml/json duplicate-key divergence.** yaml.rs silently last-wins on duplicate mapping keys (block + flow); json.rs rejects duplicates loudly. Semantic change beyond crash scope — reported to Main for adjudication.
4. **Not a defect (test expectation adjusted):** `{"$sema.codec":1}` rejects with `malformed Sema JSON codec envelope` (typed + loud; message does not contain the literal `$sema`).

Zero panics remain across all 159,459 cases: sema-core lexer/parser, JSON decode/encode (incl. 12,996 encode→parse→encode fixpoints), YAML post-fix, TOML config.
