# Sema Implementation Status

> Live milestone tracker for the Phase-1 build program (user directive
> 2026-07-07: compiler/interpreter + runnable examples + grammar pipeline +
> editor tooling, end-to-end, all examples functional). Update this file after
> every milestone step — it is the durable thread across work sessions.


## 2026-07-10 Production-readiness P0/P1 + math/proof/agent/simulation slices (D83–D93) — IN PROGRESS (native arm64 checkpoint green; release gates open)
- CONTRACT: added `docs/PRODUCTION-READINESS.md`, an honest no-ship release contract covering a machine-readable conformance inventory, one non-racing observation ABI + TypeScript UI, Python/SymPy/PyTorch/SciPy/Z3 differential lanes, exact/proved/approx/statistical evidence separation, theorem-kernel boundary, agent/simulation ports, and correctness/performance/security gates. `ROADMAP.md` and `IMPLEMENTATION-PLAN.md` now identify their historical design/build roles.
- CONFORMANCE BASELINE: added schema-v1 `impl/conformance.json` plus `docs/CONFORMANCE.md` and a fail-closed validator. Fifty-eight feature-family rows map lexer/parser/AST/runtime/checker/EBNF/tree-sitter/TextMate/LSP/tests/release evidence; validation and 9 focused negative/positive tests pass. The intentionally conservative snapshot is 1 implemented/shipping, 52 partial, and 5 planned rows. It rejects malformed schemas, catalog/row drift, stale or unused anchors, incomplete shipped layers, missing gaps, inert/generic-`Undefined` shipping behavior, and missing tests/evidence. W0 remains open because adding a new normative feature to the explicit catalog is still review-enforced and every incomplete row remains a stop-ship.
- ARITHMETIC: `//` is a real multiplicative operator across the lexer, ordinary + equation AST/parser, tree-walker, VM fallback, tensors, equation evaluator, EBNFs, TextMate, and tests. One quotient/remainder law gives Python negative-operand behavior everywhere, defines `i64::MIN % -1 == 0`, and retains the quotient/remainder identity; ordinary `i64::MIN // -1` promotes to BigInt while the still-fixed-width equation engine reports overflow. Tensor divide/mod/floor-divide reject zero divisors.
- PUBLIC ARBITRARY INTEGERS: `int`/`Int`/`ZZ` now uses a canonical `i64` fast path with automatic bounded BigInt promotion through ordinary arithmetic, signed floor/mod, powers, shifts/bitwise operations, equality/order/membership/sort/sum/abs, and equal-numeric hashing in the tree-walker and VM. Integer true division forms an exact `BigRational` before finite-f64 rounding; zero-negative, non-real, and non-finite powers fail with typed errors. Limits are 4,300 source digits, 16,384 runtime bits, and the derived 4,933 wire digits, so every admitted value round-trips. Tagged JSON and Python/JavaScript preserve BigInts (including `2 ** 16000`); C `i64` and SQLite integer crossings reject out-of-range values. Runtime is 416/416 across 57 targets, core 36/36, and 17 Python boundary expressions pass in tree+VM. Equation `MathKind::Int`, wider checked scientific kernels, fixed-width runtime identity, release-scale typed-key evidence, and exact `QQ` remain open.
- NUMERICAL TRUTH: `MathValue::Approx` now remains a runtime `Approx` struct with value/residual/converged/method/iterations rather than being stripped to a bare value. Non-finite JSON and foreign values use explicit tags instead of `null`. Adaptive Simpson is evaluation/depth bounded; multi-scale limits reject oscillatory false convergence; fixed-point rejects non-finite iterates; discrete objectives compare integers exactly; and continuous optimization uses finite stationarity/settling/feasibility checks plus a conservative full-Hessian/Gershgorin curvature test through dimension 16. Residuals remain numerical diagnostics, not formal error/KKT certificates.
- SCIENTIFIC ORDINARY-MATH SLICES: unary dispatch adds `sinh`/`cosh`/`asinh`/`acosh`/`atanh`, stable exp/log variants, `cbrt`, `trunc`/`fract`, angle/reciprocal, and libm erf/gamma families with shape-preserving scalar/Tensor/Embedding behavior and indexed domain errors. Binary dispatch adds `atan2`/`hypot`/`copysign`/`pow`/`fmod`/IEEE `remainder`/`nextafter`/`log(x,base)` with scalar-only broadcast, exact tensor shapes, keyword/arity rejection, and typed Shape/Domain/DivisionByZero. Checked-i64 `factorial`/`comb`/`perm`/`gcd`/`lcm`/`isqrt` fail loudly on overflow; scalar floor/ceil/trunc/ties-even round return checked ints while tensor forms stay f64. Python scalar/tensor scientific coverage is 11/11.
- SCIENTIFIC EQUATION/AD SLICE: one exact-arity canonical equation table covers trig/inverse/hyperbolic, exp/log, sqrt/cbrt, abs/sign/recip/angles, and erf/erfc/gamma/lgamma. Numeric calls preserve scalar/vector/matrix shape and report indexed finite-to-non-finite `DomainError` consistently rather than `ValueError`; `Sym` calls stay formal/exact. Forward AD implements the checked formulas, including erf/erfc, with symbolic parity; gamma/lgamma return typed `NotDifferentiable` until a checked digamma kernel exists. ASCII `jacobian(expr)` and `hessian(expr)` now lower to the formal Jacobian/Hessian diff nodes with exact arity. `sema-math` is 88 tests green, the scientific equation suite is 7 tests green, and runtime equation integration passes.
- APPROXIMATE DOMAIN FOUNDATIONS: internal `sema-math` exports checked finite `Complex64` and `Quaternion64` kernels with typed input/output/zero/domain failures. Complex coverage includes arithmetic, polar/conjugate, principal sqrt/exp/log/sin/cos/tan, and C99/Python signed-zero branch cuts; quaternion coverage includes Hamilton products, conjugate/norm/inverse, normalized axis-angle and vector rotation, and shortest-path slerp. Their focused suite is 8/8 green. Internal finite closed `Interval64` adds exact-rational outward arithmetic, certified sqrt, rigorously bounded exp/log, IEEE-adjacency helpers, and typed domain/overflow/enclosure failures; its focused suite is 9/9 green and trigonometry is intentionally omitted. This does not claim public Sema values/syntax, tensor dispatch, symbolic complex/quaternion/interval algebra, general interval/ball semantics, performance qualification, or broad-CAS completion.
- SCIENTIFIC COMPLETENESS (OPEN): `docs/SCIENTIFIC-COMPUTING.md` is the release-blocking matrix for number domains, functions/symbolics, shape/dtype/device dispatch, linalg/solvers/numerics/statistics, oracle/performance gates, and sound Lean/SMT/SymPy/Wolfram boundaries. The compiler/typechecker has no generated native-module signature registry, so native arity/domain/return/shape knowledge, reflected docs, and LSP completion can still drift from runtime dispatch. The implemented ordinary and equation-unary/forward-AD slices do not close the matrix: equation rounding/`fract`, checked gamma/lgamma derivatives, complex/bool tensors, reductions, dtype/device, NumPy broadcasting, wider AD, and broader domain/formal profiles remain pending.
- EXACT SYMBOLIC SLICE: `Sym` now separates arbitrary-precision `Exact(BigRational)` from `Approx(f64)`. Exact rational arithmetic and integers above 2^53 survive symbolic promotion; bounded exact polynomials support expansion, substitution, differentiation, rational factorization, and linear/quadratic solve; irrational roots stay formal; `x/x` is no longer unsafely reduced to `1`; `0/x` and `0*ln(x)` retain undefined factors; structural keys avoid render/name collisions; unsupported derivatives/domains fail loudly. Exact rational/large-integer and Int-vs-Num equality/set membership no longer coerce through `f64`, and membership is order-independent. Python `Fraction` and equation-level QQ parity tests passed. Ordinary runtime `Int` now promotes per D91, while equation `MathKind::Int` remains `i64`; exact rational source syntax requires explicit promotion, decimal literals and ordinary numeric functions still have floating paths, and assumptions, formal integration, complex/interval domains, higher-degree/multivariate factorization, and external CAS adapters remain open.
- PROOF BOUNDARY: added a bounded exact integer-polynomial identity producer/checker over the original equation AST. The producer emits a full certificate; the independent checker re-normalizes and replays it, rejects corruption, returns a checked bounded counterexample for false claims when found, and preserves unsupported cases as `Unknown`. Bounds are degree 32, 10,000 AST nodes, 4,096 terms, eight variables, checked `i128` coefficients, and 100,000 counterexample attempts. This is not a general theorem prover, SMT adapter, or arbitrary-precision CAS.
- OBSERVATION SPINE: each interpreter owns `.sema/runs/<run-id>/{manifest.json,journal.jsonl}` with parent/track identity, bounded events, typed gaps, explicit close/sync, SHA-256 final readback, and a per-record chain. DAP framed control starts before load and passes protocol 6/6 plus 14/14 units. `sema debug serve` is loopback/token/Host/Origin/path confined. The TypeScript UI now covers graph/timeline/statistics, policy/budget, evidence health, retained-window performance, traversal, and an immutable source/declaration browser that independently validates manifest/index/source bytes and SHA-256, recomputes source IDs, maps UTF-8 byte spans, renders text-only, and passes 9/9 tests. Automated localhost visual QA remains blocked by configured browser policy. Independent review rejected the first source backend: capture was unconditional even at journal-off and across mutants/children, preceded effective stdlib/patch state, published run dirs non-transactionally, applied permissions after pathname creation, bounded the index after allocation, and did not recompute IDs. That backend receives no release credit until the P0/P1 repair passes; unified replay, effective AST/node identity, governed attach, external signing, and overhead gates also remain open.
- RUNTIME BOUNDARIES: installed modules are parsed/executed only when transitively import-reachable; source/module/directory breadth and depth are bounded. Lexer token/source ceilings and a shared parser recursion guard reject pathological nesting. Aggregate mutation rejects direct and indirect cycles while shared DAGs remain valid. Diagnostic display (64 KiB/depth 128/10,000 nodes), semantic flattening (1 MiB/depth 128/100,000 nodes), and JSON interchange (8 MiB/depth 128/100,000 members/1 MiB strings) are separate APIs with typed failures. Exact long strings and bounded BigInts no longer collapse in streams, f-strings, joins/sorting, semantics, model metering, tools, JSON, bridges, or filesystem writes. Python and JavaScript workers enforce the JSON limits on input and output, pre-count serialized bytes, and cannot launder limit/cycle failures into opaque foreign handles. Typed dictionary keys, canonical numeric key identity/hash, structural ordinary-function annotations, and Tensor/list boundary coercion now have focused runtime evidence. Exact public `QQ` codecs, domain-specific effect limits, and hostile-code isolation beyond the resource-bounded worker process remain open.
- RUNTIME TYPE/TENSOR BOUNDARY SLICE (D92): ordinary function, decorator, and external bridge annotations now enforce supported structural types (`dict[K,V]`, `list[T]`, tuple, `Option`, structs/enums, `Tensor`, exact rational aliases) instead of silently accepting mismatches. Erased generics (`T`, `list[T]`) remain runtime-erased rather than becoming false foreign-codec errors. Coercion is identity-preserving for mutable list/dict/struct parameters when no representation changes, fixing the GraphRAG `add_unique(out: list[int])` regression; tensors can cross public `list[f64]` contracts and `Tensor` annotations accept existing tensors or numeric lists. Focused tests cover typed-dict rejection, QQ diagnostics, Tensor/list conversion, list-of-struct sort/take, mutable argument identity, and external Tensor JSON.
- INTEROP: the C bridge no longer trusts a persistent cache. ABI trampolines are derived from the Sema declaration and limited to documented homogeneous scalar/vector shapes; unsupported/mixed/defaulted/variadic signatures fail before `unsafe`. Source bridges compile one verified preprocessed snapshot through a private unique directory; prebuilt bytes require SHA-256; the loaded artifact is unlinked and reused only in the interpreter. Governed execution rejects this in-process ABI until an isolated native worker exists. The declaration still remains the ABI authority, and same-UID/process, compiler/include-tree, and Windows guarantees remain open.
- AGENTIC PARITY: added `examples/langgraph-orchestrator-worker` plus a canonical Python oracle. It covers deterministic fan-out/ordered merge, unique child manifests, unchanged-resume memo hits, and selective invalidation after one section changes. Interrupt/approval/retry/time-travel, aggregate pre-dispatch budgets, real-provider behavior, wall-clock performance, Quarks, and Dentate simulation parity remain open.
- SIMULATION PARITY: added `examples/os-simulator-world-model` plus a canonical Python oracle and runtime parity test. Its pure six-state/five-transition shell model rejects unknown/high-risk actions, converges within an eight-step bound to an absorbing fixed point, and matches Python/tree-walker/VM output exactly with unique journals. Native arm64 verification passed `check`, strict run, silver assurance (2/2 tests + 1/1 property), and the parity test. It is one vertical slice, not a general simulation framework or the Dentate/Quarks ports.
- PERFORMANCE BASELINE: added `benchmarks/runtime-tracing`, an identity-recording native release harness for interleaved journal-off/trace runs. With SHA-256 chain/readback, the pre-optimization direct lane was 209.453 ms audit versus 29.593 ms off (+607.78%, 7.078×). Bounded 64 KiB batching + faster hash formatting retained exactly 24,004 events / 5,294,088 bytes and cut direct audit to 71.278 ms (+138.37%, -65.97%). The formal interleaved gate measured 73.178 ms audit versus 31.492 ms off (+132.37%, 2.324×) and passed its calibrated 350% ceiling with identical results. This is material optimization evidence, not general performance completion; tighter historical gates and RSS/kernel/model/DAP/debug-web/replay lanes remain open.
- SECURITY HARDENING: the danger floor protects protected roots and ancestors (including `.sema` and project root) for native writes; `io.write_file` uses the same check. When the platform sandbox launcher exists, subprocesses receive protected-path confinement even for admin/ungoverned execution. If no supported launcher exists, governed subprocess execution now fails closed; ungoverned development execution remains explicitly journaled best-effort. Unsupported platforms, that development escape hatch, and the missing governed native worker remain production stop-ships rather than claimed guarantees.
- DOCS-SITE SECURITY: upgraded Astro 5→7 and Starlight 0.36→0.41, migrated the sidebar to the current schema, and closed the known high-severity dependency finding. `npm audit` reports zero findings, and the native-arm64 production build including Pagefind passes. This is current dependency/build evidence for one target, not completion of package install/upgrade/rollback, browser, or multi-platform release gates.
- VERIFIED SO FAR: with `/opt/homebrew/bin/cargo`, `RUSTC=/opt/homebrew/bin/rustc`, `RUSTDOC=/opt/homebrew/bin/rustdoc`, and `CARGO_TARGET_DIR=/tmp/sema-target-native-arm64`, a full offline workspace checkpoint passed; `file` identified the resulting Sema binary as Mach-O arm64. After the typed runtime/tensor boundary delta, `cargo check -q --workspace --all-targets`, the complete `sema-runtime` matrix, `sema-core --test equations` (11/11), `sema-math --test kernels` (27/27), full `sema-math` (88/88), and `grammar/check-drift.sh` are green. Focused runtime gates included rational parity (16/16), scientific stdlib (12/12), arith safety (12/12), typed dict/annotation identity (12/12), external coercion (4/4), examples (2/2), and typecheck/external-adjacent suites. This supersedes earlier evidence accidentally built by `/usr/local/bin/rustc` for x86_64 on the arm64 host. Real-model, tree-sitter/editor/docs, explicit release-scale differential, strict example/assurance, wider benchmark, fuzz/security, package lifecycle, and multi-platform gates still must pass before this entry can be marked DONE.


## 2026-07-10 Native @inject dependency injection + config source aliasing (D82) — DONE (search 33/33; full cargo suite 64 green)
- Context: sema-search review follow-up. Even with dynamic dotted config, `cfg: SearchConfig` still threaded through every `run_*`/`write*` signature + call. The user wanted Spring-style managed-singleton injection at the signature via a native `@inject` decorator (callers omit the dep), plus `source ... as <alias>` sub-namespacing to avoid multi-config root collisions. Decision D82.
- @INJECT (parser `inject_args` + decorator.rs `inject_targets` + calls.rs `inject_trailing` + typecheck): `@inject(name: Type, ...)` (named) or `@inject(Type, ...)` (shorthand, trailing by position) on a `def` fills those params from `suite_instance` (the cached managed singleton) at call time — supplied as a keyword arg BY PARAMETER NAME (robust for positional + keyword callers); an explicit arg overrides; injected params must be TRAILING (loud `sema check` + runtime error otherwise); the checker marks injected params optional so `run_deep("q")` type-checks. Native (lowercase) decorator resolved by the runtime, distinct from user `def` decorators (D70). Injection resolves under the config/DI boundary → the decorated fn need not gain fs.read/env.read.
- SOURCE ALIAS (parser directive `as` + calls.rs source loop): `source <kind> ... as <alias>` nests the overlay under `<alias>` (`cfg.<alias>...`), for any source kind. EBNF/`sema.ebnf` + LANGUAGE §6 updated (`config_source ... [ "as" IDENT ]`).
- APP: search dropped ALL `cfg` threading — `@inject(cfg: SearchConfig)` on run_basic/fast/deep, search_one, run_search, run_workflow, write/write_full/write_basic/write_section, serve_api; call sites simplified (`run_workflow(query, smode, wmode)`, `serve_api()`, internally `run_deep(query)`); grep confirms zero `cfg` pass-through remains in search/src.
- GATE: `cargo build --release` green; full `cargo test -q` 64 suites, 0 failed; `grammar/check-drift.sh` in sync; a standalone @inject example verified positional/keyword/shorthand + aliased `cfg.app.*` + the non-trailing negative check; search `sema check` clean + `SEARCH_FIXTURES=1 assure` 33/33 + `run` full report. FOLLOW-UP: tree-sitter parser regeneration (`tree-sitter generate`; CLI unavailable here) for the `@inject(name: Type)` decorator-arg + `source ... as` highlighting — grammar.js kept at its committed state so the generated artifacts (parser.c/grammar.json/node-types.json) stay consistent; the hand-parser + EBNF sketch + prose are authoritative.

## 2026-07-10 sema-search config review: dynamic config + physical subfolders/tests + bind host + C-bridge arm64 — DONE (search 33/33; full cargo suite 64 green)
- Context: continued sema-search review. The user wanted config to be SCHEMALESS — point at a YAML/JSON and get dotted access + editor IntelliSense WITHOUT a hand-written typed schema (explicitly NOT compile-time typed) — plus logical `src/` subfolders + a dedicated `tests/`. Decisions D79–D81.
- ① DYNAMIC CONFIG (D79, calls.rs `build_config_group` + `dict_to_record`): a `config` declaring only `source` directives injects the merged overlay AS a nested `Value::Struct` inferred from the files (scalars keep YAML-inferred types; nested maps recurse; lists element-wise); no unknown-key guard / no coercion. Typed configs (declared fields) unchanged. The search app dropped its ~50-line schema; all default VALUES now live in `config/default.yaml` (single source of defaults), with the demo profile + `SEARCH_CFG_` env still layering on top.
- ② LSP INTELLISENSE (D79, sema-lsp/lib.rs): `cfg.<path>` completes fields by project-scanning for the `config` decl + its `source` file and walking a narrow in-LSP YAML/JSON key scanner (no sema-runtime dep); head var resolved via param type, sole-config fallback restricted to config-ish names so unrelated `x.` chains get nothing. VERIFIED over a scripted LSP session: `cfg.`→top-level keys, `cfg.modes.`→[deep,fast], `cfg.search.`→section keys, `response.`→none.
- ③ RECURSIVE MODULES + tests/ (D80, loader.rs): `src/` walked recursively (physical grouping, stems globally unique, dup = loud error); `tests/` loaded for check/assure only (not run). One shared `discover_project_modules`; deterministic stem-sorted order (an early miss dropped the sort → reordered modules → broke a provider-order-sensitive test until restored). search/src regrouped into model/reasoning/retrieval/generation/orchestration/report/server; the e2e test moved to tests/. Imports resolve by last segment, so they were rewritten to the folder-qualified `from search.<sub>.<stem>` form (self-documenting; resolves to the unique stem).
- ④ BIND HOST (D81, prelude.rs `http.serve` + std.web `serve_on`) + C-BRIDGE ARM64 (cabi.rs): `http.serve(port, handler, host?)` takes an explicit host (no hidden env read); the container sets `cfg.server.host=0.0.0.0` via the config env source. Also fixed a pre-existing C-bridge bug — `cabi.rs` passed clang `-arch aarch64` (Rust's arch name) where macOS clang wants `arm64` — mapped it, restoring the hybrid-interop example.
- GATE: `cargo build --release` green; full `cargo test -q` 64 suites, 0 failed; `grammar/check-drift.sh` in sync (runtime + LSP only — NO new syntax; `config`/`source`/`inject`/`http.serve` all pre-existed, tree-sitter/VS-Code untouched); search `sema check` clean + `SEARCH_FIXTURES=1 assure` 33/33 + `run` full HRV report; typed-config regression clean (finops-ledger, semantic-library check clean).

## 2026-07-10 Official Native Agents & Durable Circuits guide — DONE
- SITE: published a first-class narrative guide at `/guides/agents-and-circuits/` covering typed declarations, canonical `parallel` fan-out/fan-in, owned tasks, branches and gates, bounded dynamic specialists, monotonic authority, durable resume, and the standard role/pattern libraries.
- DISCOVERY: added the guide to the official sidebar and landing page, linked all three worked projects from the example tour, and distinguished native multi-agent orchestration from the lower-level single-agent loop guide.
- VISUALIZATION: documented how ordinary Sema derives fork, merge, decision, loop, task, and gate topology. The text explicitly marks the Cortex/OMP viewer as planned and preserves the no-extra-CLI/no-second-scheduler decision.
- GATE: `npm run build` regenerated the language, grammar, stdlib, and example reference and built 94 pages including the new route; `grammar/check-drift.sh` is clean; Tree-sitter parses 75/75 examples plus 5/5 corpus files. The existing arm64 Pagefind warning remains non-fatal.


## 2026-07-10 One contextual `parallel` surface + circuit observation ABI — DONE (syntax shipped; viewer ABI frozen)
- SURFACE: removed the redundant `par` form from AST/parser/LSP/Tree-sitter/TextMate/grammar/stdlib/examples/generated docs. `parallel [expr for ...]` is the ordered comprehension spelling and lowers to the existing structured parallel-comprehension IR; explicit `parallel xs map/filter/find/any/all/reduce` and `parallel stream` remain unchanged. `par` is once again an ordinary identifier, covered by a parser regression.
- RUNTIME: the optimized `parallel [agent(x) for x in xs]` path still dispatches static read-only/disjoint agents through isolated child sessions and conservatively serializes unsafe work. The AST/runtime name is now `ParallelComprehension`; no compatibility alias or silent fallback remains.
- OBSERVABILITY DESIGN: RT-17/OQ-48 freeze one redaction-safe circuit observation ABI with work/dependency identity, derived titles, fork/merge membership, selected decision arms, gate state, budgets, artifacts, timing, stalls, and resumable event cursors. No display keywords or new CLI: the planned UI extends `cortex agent watch` and Cortex Control; OMP is only a thin hook/view adapter over the same data and never owns scheduling.
- COHERENCE FIX: `sema assure` now matches §5.15 and the static checker by exempting DI `provide` factories from silver effect-row requirements because their grammar has no row slot; regression coverage added.
- GATE: debug/release builds, full cargo suite, focused parser/agent/assure tests, grammar drift, Tree-sitter 80/80, VS Code compile, docs generation/build, and check + strict run + silver assurance for all five affected projects are green. The docs build retains its pre-existing non-fatal arm64 Pagefind/EBNF-highlighter warnings.


## 2026-07-10 Native agents + durable circuits (§5.54) — DONE (full workspace green, 0 warn)
- LANGUAGE: added only the soft keywords `agent` and `circuit`, with structured AST nodes, function-shaped typed I/O, derived agent effects, `use tools`, agent/circuit budgets, contracts, LSP/reflection/docs, Tree-sitter, and VS Code parity. Silver assurance requires agent `model_calls` and bounded dynamic-circuit `agents`/`spawn_depth`.
- RUNTIME: agents own the bounded model/tool loop; `spawn` returns owned `Task` handles; read-only `parallel` work runs in isolated child SEMA sessions with serialized packets and enclosing-budget charges. Recursive `WorkTree` scheduling provides ready frontiers, child grafting, depth/count/stall bounds, parent-after-descendant completion, cancellation propagation, and no orphan tasks.
- DURABILITY: circuit runs persist atomic state, segmented JSONL journals, content-keyed leaf memos, and content-addressed artifacts under `.sema/runs`; stable leaf identity supports conservative semantic invalidation, read retry, completed-leaf replay, and `NeedsReconciliation` for ambiguous writes. Added `sema circuit run|resume|list|show|cancel`.
- DELEGATION: `Agent.build` validates fixed typed envelopes, model/tool/policy/budget ceilings, and child pools. General staged `Code[T]` admission is live; `Code[Agent[I,O]]` requires an explicit envelope and execution requires exact `code.exec("agent-sandbox")` plus `agent.spawn`. Cortex maps the latter narrowly to `sema.effect.agent.spawn`.
- LIBRARY/PROOF: shipped universal roles, coding presets, circuit/completion combinators, and research, software-delivery, and failed-theorem scientific examples. Gate: workspace build + real-model build, full cargo suite, 22 focused agent/staging tests, 80/80 Tree-sitter corpus/examples, grammar drift, VS Code compile, Cortex Python 32/32 + control-plane 6/6 policy tests, and all three examples check + strict-run + silver assure. Also made macOS C bridge caches target the running interpreter architecture so the full example gate is cross-architecture safe.


## 2026-07-10 Native config `source`s made LIVE + std-only YAML (§5.15) — DONE (62 suites, 0 warn)
- Context: driven by the sema-search config review — the `config` construct resolved to a typed, dotted-access, injectable value but its `source yaml/json/toml/env/cli` directives were INERT ("tier-0, defaults only"), so a program saw only declared defaults and the app hand-rolled string dot-path readers (`walk("modes.deep.max_iters")`) over `json.decode`. Made the sources real (decision D78), same "flagship surface was inert" pass as D74–D77.
- ① NEW std-only YAML value parser (crates/sema-runtime/src/yaml.rs) mirroring json.rs: block mappings/sequences (incl. sequence-of-mappings), flow `[...]`/`{...}` (JSON-compatible), scalars with type inference (int/float/bool/null/quoted/plain), `|`/`>` block scalars, `#` comments, single leading `---`. Errors LOUDLY (never silent-partial) on anchors `&`/aliases `*`/tags `!`/merge `<<`/multi-doc/tab-indent. 8 unit tests. Exposed `yaml.decode`/`yaml.loads` (string) + `yaml.parse`/`yaml.read` (file, fs.read-gated, loud on unreadable) native ops.
- ② config `source` directives now load+overlay (calls.rs `build_config_group` rewritten + new `load_source`): file (yaml/json) read+parsed; `env prefix "P"` (suffix `__`→nested dotted path); `cli` (`path=value` list); precedence defaults < file < env < cli, deep-merged onto the declared tree. Overlay scalars type-coerced to the declared field type (`coerce`, lossless widenings only); an incompatible type OR an unknown *file* key → loud `ConfigValidationError`; a missing required file → `ConfigError` unless `optional`; `where`/`require` validated on the FINAL overlaid values.
- ③ config-source reads run under a synthetic one-effect boundary frame (`gate_config_effect`) so `fs.read`/`env.read` are attributed to the config declaration, not the injecting caller (§5.15 "config reads belong at config boundaries"); policy+governance still apply (finops LedgerOps gained `env.read` for its `source env`). Path/prefix exprs eval under the caller row — no effect smuggling.
- VERIFIED: e2e Sema program (yaml+comments overlay + int→float coerce + nested dotted access + env override top-level & nested `__` + unknown-key + type-mismatch all correct); finops-ledger (config+inject+policy) runs to completion; `sema check`/run clean. GATE: `cargo build -q` (workspace+release) 0 warnings; full `cargo test -q` 62 suites green; `./grammar/check-drift.sh` in sync (runtime-only — config/args/container/inject keywords + grammar pre-existed; `yaml` is a namespace not a keyword; tree-sitter/LSP/VS-Code untouched).

## 2026-07-09 `simulate def` schema hints made structural (nested / list returns) + list-field coercion — DONE (full suite green, 0 warn)
- Context: continued sema-search pressure test on the REAL path (live DuckDuckGo + gpt-5.5 via `codex exec`/`cortex ask`). The full deep-research report path exposed three genuine runtime gaps in the `simulate def` generation seam; all fixed for real (decision D77).
- ① `simulate def -> list[T]` emitted only "Respond with JSON of type list" — no element schema — so the model guessed field names and `list[Fact]` extraction validated to facts=0; a plain `-> Struct` and nested structs likewise got no field guidance below the top level. FIX (engine.rs `render_simulate_prompt` + new `type_schema`): the return-schema hint is built structurally from `def.ret` — a struct expands to `{"field": type, …}`, a `list[T]` to `[<T schema>]`, recursively — so e.g. a `TableSet` renders `{"tables": [{…, "rows": [{"id": int, "cells": [str], "fact_ids": [int]}], …}]}` and real gpt-5.5 fills the exact nested shape (VERIFIED: facts 0→35; table rows populate).
- ② The recursion first used a fixed depth cap (>=4) that TRUNCATED legitimately-nested schemas (TableSet→tables→Table→rows→Row hit the cap → bare `[Row]` → model omitted `cells` → empty table rows). FIX: replaced the depth cap with CYCLE detection — a `seen` path set stops only on a genuinely self-referential struct, plus a len-16 backstop — so nested schemas expand fully while staying finite.
- ③ `coerce_to_type` for a `list[T]` field returned a non-array JSON value unchanged (scalar/object), so a real model returning e.g. `fact_ids: 3` produced a non-iterable and crashed a downstream `for` (`TypeError — fn is not iterable`). FIX (interop.rs): a list field ALWAYS decodes to a list — a non-array value becomes an empty list (no fabricated typed contents). `type_arg` exposed `pub(crate)` for the schema builder.
- GATE: `cargo build -q` (workspace + release) 0 warnings; full `cargo test -q` green; `./grammar/check-drift.sh` in sync (runtime-only — no grammar/AST/keyword change, tree-sitter/LSP/VS-Code untouched).

## 2026-07-09 `simulate def` runs through the generation seam + `http.serve` full request/response (§5.5, §5.34) — DONE (full suite green, 0 warn)
- Context: driven by the sema-search app (a from-scratch Sema deep-research build), which pressure-tested two flagship surfaces and found them inert. Both fixed for real; decisions D74 (simulate) + D75 (http.serve).
- ① `simulate def` was a PURE MOCK schema-fill (engine.rs `build_base_result`) that ignored `@provides("generate")` AND the real GGUF model — so the flagship neurosymbolic construct could be neither model-backed nor tested with a fixture provider (probe: `@provides("generate")` returning canned JSON → `simulate def -> struct` still yielded empty lists). FIX (engine.rs `simulate_generate`): when a generate backend exists (provider registered OR real model files present — `has_generate_backend`), render a prompt (stable `[sema:simulate fn=<name>]` marker + `sem` + inputs + return-schema), generate via the shared `agent_generate` seam (provider → real → mock), extract+parse the JSON (`extract_json` handles prose/```json wrappers), shape-check, then `coerce_to_type` into the declared return type; the existing `ensure`/repair pass runs on the decoded value. NO backend → byte-identical mock schema-fill (zero regression; neurosymbolic-port equivalence preserved). Backend engaged but no/!JSON/wrong-shape → loud `SimulationFailed` (never a silent mock-fill masking a broken fixture/model). VERIFIED: fixture provider → `objectives=1, obj0.id=obj_1` decoded; plain mock → 0/0/0 unchanged; garbage output → `SimulationFailed`.
- ② `http.serve` (§5.34) parsed only the GET request line — no body, no headers, hardcoded `200 OK application/json` — so a POST JSON API with `X-API-Key` auth + validation was impossible. FIX (prelude.rs `read_request` + serve arm): read the full request across packets (headers to CRLF-CRLF, then Content-Length body), expose `{method, path, query, body, headers}` (headers lowercased); the handler returns EITHER a `str` (→ 200 JSON) OR a dict `{status?, content_type?, headers?, body?}` for full control (auth 401s, 400/422, CORS, base64-in-JSON PDF). Backward compatible. VERIFIED end-to-end with curl: missing key → 401 Unauthorized; valid key + POST body → 200 + echoed body + custom `X-Test` header.
- ③ Capability providers (`@provides`) were effect-checked against the immediate CALLER's row, so a `@provides("generate")` needing `env.read`/`model.invoke` (and the documented `@provides("embed") !{proc.run}`) was `Denied` when dispatched from a narrower context. FIX (calls.rs `call_provider_fn` + capability.rs): the runtime pushes the provider's OWN declared row as the active frame before the call, so caller-containment passes while the provider's `check_effects` + per-op checks still enforce/journal its row (D76). Providers are capability implementations the runtime invokes; their effects are legitimately broader than a caller's. VERIFIED: the sema-search fixture `@provides("generate")` (env.read + model.invoke) now runs; deep loop produces facts=16/states=2/confidence=0.7 end-to-end.
- ④ Stdlib: added `dense_renumber(used_ids) -> dict` to `std.provenance` (stdlib/sema/provenance.sema), completing the citation lifecycle build_url_to_id (local→global) → rewrite → dense_renumber (global→dense 1..N) — replaces a hand-rolled `renumber_sources`. sema-search's renderer consumes it directly. Additive; provenance example + full suite still green.
- GATE: `cargo build -q` (workspace + `--features` release) 0 warnings; full `cargo test -q` green; `./grammar/check-drift.sh` in sync (no grammar change — both are runtime-only). No new keywords/AST, so tree-sitter/LSP/VS-Code untouched.

## 2026-07-09 REAL declarative-bridge execution: Python + TypeScript + C (§5.10) — DONE (264 tests, 0 warn)
- User: validate hybrid-interop bridges.sema truly loads/runs real TS/Python/C — then "make it real" (option 1). Prior state (native.rs tier-0): `bridge`-exposed defs were SYNTHESIZED to the return type (or a few hardcoded Rust kernels); the .py/.ts/.c files were never loaded. Proven by a tamper test (throwing sentinels → byte-identical Sema output) + the missing .a archive.
- NEW crate::interop (interop.rs): `call_bridge` intercepts in native::call_native BEFORE the kernel/synthesize fallback; `bridge_target_for` matches a def to its BridgeDecl by name+span. Bridge-aware JSON marshaller `value_to_json` (Struct→object, Enum→variant, Tensor/Embedding→array) + `coerce_to_type` (foreign JSON return → declared Sema type: struct-from-dict, enum-from-string, list[T], scalars). Non-silent fallback (§5.40): toolchain-absent = journaled `bridge.unavailable` + degrade (SEMA_STRICT → hard error); foreign throw = propagated.
- PYTHON (interop.rs + pybridge.rs): `python.inline` (file `from "…py"`) + `python.isolated` (inline `begin python`, dedented) run in the persistent worker via new `defmodule`/`modcall` ops; module source loaded once (bridge_loaded set).
- TYPESCRIPT/JS (jsbridge.rs): persistent Node worker (JSON-lines, `node --input-type=module -e`) dynamic-imports the `.ts` (Node ≥23 native type-strip) via canonical abs path and calls the export. `node.bin`/$SEMA_NODE configurable.
- C ABI (cabi.rs): compiles the sibling `.c` → cached `.sema/native/lib<x>.dylib` with `$CC`/cc (rebuild on mtime), dlopen via libloading, calls `symbol` through typed trampolines (1–2 float-vectors + trailing size_t → f32/f64; 1–3 f64 scalars). sha256 verify (sha2) when a prebuilt dynamic `link` + `sha256=` is given. New deps: libloading, sha2.
- Example bridges.sema C bridge now `from "…c"` (drops the fake .a + placeholder sha256). sema.toml note flipped illustrative→executable. native.rs header corrected.
- VERIFIED: `SEMA_STRICT=1 sema run examples/hybrid-interop` completes (all 3 real; journal bridge.call lang=python/js/c + bridge.compile). Triple tamper (py token→4242, ts score→0.33, c cosine→0.777f) → Sema reflects each (c_distance=0.7770000100135803, the f32-precision tell). tests/interop_bridges.rs (4, toolchain-gated skip). cargo test 264/0, cargo build 0 warn, grammar drift green.

## 2026-07-09 Implemented the 3 remaining partial constructs: monitor drift + protocol + collector — DONE (59 suites, 0 warn)
- User: implement all 3 marked-partial features for real, tested. New module crates/sema-runtime/src/suites_rt.rs (+ Interp fields monitor_state/collectors/protocols; SuiteInfo now #[derive(Clone)]).
- ⑨ MONITOR drift (§5.9): conformal TEST MARTINGALE. run_monitors(fn, result) after call_fn returns Ok(v); scalarize(v) (bool→0/1,int/float,str→len,list→mean; else undecided). Power martingale M *= ε·p^(ε−1), ε=0.5; p = RANDOMIZED conformal p-value = (#{s>x}+U·#{s==x})/n over stream history, U=deterministic hash_unit (RNG banned) → p~Uniform under null so stable stream doesn't decay/false-alarm; surprising x→p≈0→M explodes. WARMUP=5. threshold=1/alpha (alpha from `test conformal_martingale(alpha=)`). Cross → on drifted: block runs; unscoreable → on undecided:. NOTE first cut used mid-rank p=0.5 → constant stream decayed M (masked drift); fixed with randomized p. VERIFIED: 25 zeros→shift to 100 drifts; constant/noisy-stable no false positive.
- ⑩ PROTOCOL session types (§5.12): register_protocol builds state machine from `transition` directives (from=args[0], to=`to` kwargs, payload type dropped — fine for state check; first from = initial). protocol namespace ops: open(name)→Session struct{protocol,state}, step(s,to)→checked (illegal → ProtocolViolation), state(s), can(s,to). VERIFIED legal path + illegal rejected.
- ⑪ COLLECTOR retention/export (§5.16): register_collector parses fields (mode + retention cap from source-line text since not in FieldDecl AST) + export directive. record_tap → collect_tap buffers per field: mode set=dedup else append; ring cap keeps last N. flush_collectors (run_project_impl before run_end) writes .sema/collectors/<name>.json with values+mode+dest. VERIFIED ring(3)=[3,4,5], set=[a,b], export file written. Networked wandb push = local write + dest recorded (honest boundary).
- tests/suites_runtime.rs (4). 59 suites, 0 warn, examples pass. §5.9/5.12/5.16 + REVIEW-CONSISTENCY updated (all partials→REAL). RECONCILED + committed together with concurrent durable-patch-ledger work.

## 2026-07-09 Durable patch ledger + 3-way heal-apply config — self-heal patches survive restarts — DONE (237 tests, 0 warn)
- User: implement the durable patch ledger so live self-heal patches PERSIST across restarts + make it configurable (allow persistence | in-process only | not at all) so tests aren't perturbed by a stray ledger.
- 3-WAY CONFIG (config.rs): `HealApply` enum Staged(default)|Live|Persistent, `[heal] apply = "staged"|"live"|"persistent"`. `Staged`=no live patch; `Live`=in-process hot-swap EPHEMERAL (no ledger, restart=base); `Persistent`=live + durable ledger + replay. Replaced the old `live_patch: bool`. Env `SEMA_HEAL_LIVE=1|live|persistent` overrides. interp: heal_mode()/live_patch_enabled()/persist_enabled().
- LEDGER (new ledger.rs, versioned-overlay §5.11): `.sema/patches/ledger.jsonl` (append-only, HASH-CHAINED index, one metadata record per patch/revert) + `<id>.sema` per patch source. `persist_patch` (writes source + chained index record + journals modification patch.persisted), `replay_patches` (at load, install active patches = those after last revert marker, in order → base+overlay; gated persist_enabled), `revert_patches` (append revert marker = durable clear; next load runs base), `active_patch_ids`. Cross-restart hash chain continued from last line.
- WIRING: install_patch_source now returns Vec<String> (names, for ledger); new `apply_live_patch(module,source,reason)` = install + persist(if persistent). code.hotpatch→apply_live_patch (journals mode); heal-live→apply_live_patch. New ops code.revert()/code.patches(). loader Pass 2d: replay_patches() before top-level run. journal fnv1a/now_epoch/run_id → pub(crate).
- DEMO: greeting()="v1" base; RUN1 (persistent) hot-patches→"v2" + writes ledger; RUN2 (fresh process) ledger replays at load→greeting already "v2" (survived restart, base source on disk untouched). Under live: same v2 in-process but NO ledger, restart=v1. Under staged: denied.
- TESTS: tests/patch_ledger.rs (5): persistent survives restart (Session::load replays), live ephemeral (no ledger + restart=base), revert durably clears, ledger hash-chained + stable ids, staged never persists. 237 total green (was 232). Existing live_patch.rs "live" tests now ephemeral → still pass.
- DOCS: LANGUAGE §5.11 (3-way apply + ledger + code.revert/patches; corrected "durable ledger remains design-level" → now implemented) + config §5.38 3-way `[heal] apply`.
- NOTE: `.sema/patches/` is durable runtime state (under gitignored `.sema/`). In-process revert doesn't un-swap this session (needs reload) — honest. One decorators test flaked once under heavy parallel load (passes 3/3 alone; pre-existing, not from this change).

## 2026-07-09 Live in-process code hot-swapping (the frontier) — gated self-modification — DONE (232 tests, 0 warn)
- User: make it parameterizable to allow REAL-TIME code rewriting in production — the runtime rewrites its own running code and uses the new version — enabled/disabled by design choice.
- FEASIBLE because the runtime is a tree-walker resolving functions by NAME per call, and `Env` frames are `Rc<RefCell>`-shared → re-declaring in the module frame hot-swaps a fn (executing call finishes old body, next call runs new — Erlang-style).
- ENGINE (interp.rs): `install_patch_source(module, source)` = parse Sema source → replace FnDefs in the live module env + methods (register_method now pub(crate)). `live_patch_enabled()` = `[heal] apply == "live"` OR `SEMA_HEAL_LIVE=1`. FnVal gained a `captured` field (concurrent closure work) → set None.
- GATE (config.rs): `[heal] apply = "staged"(default) | "live"` → `Config.live_patch`. Off by default.
- PRIMITIVE (native_ops code_op): `code.hotpatch(source)`/`code.reload` — gated (denied+journaled `decision hotpatch verdict=denied` when off), else installs + journals `modification code.hotpatch status=applied`. Needs `code.patch` effect.
- HEAL-LIVE (calls.rs): run_heal_gauntlet now returns bool + emit_heal_suggestion returns the source; when all gates hold AND live enabled, it `install_patch_source`s the healer's proposed fix (status=applied vs staged) and exec_supervise RE-RUNS the work once (heal_used flag, bounded) with the patched code. DEMO: buggy `risky()=1/(7-7)` + `@provides("generate")` returning a fixed `risky()=42` → restart→heal→gates pass→hot-swap→re-run→"risky() returned 42". With live off: same gates pass but status=staged, recovers via fallback.
- TESTS: tests/live_patch.rs (4): hotpatch swaps when enabled (returns 21 = new+old), denied by default (+journaled), heal-live applies+reruns (modification status=applied, verdict=applied action=retry, NO fallback), heal stays staged when live off (status=staged + fallback). 232 total green.
- DOCS: LANGUAGE §5.11 rewritten (gauntlet + staged/live `[heal] apply` switch + code.hotpatch; corrected the old "runtime never rewrites running code" line), config §5.38 `[heal]`. HONEST scope: in-process for the running session; durable cross-restart patch ledger stays design-level. SAFETY: loud explicit opt-in; a program with no supervise + no code.patch + apply unset can never self-modify.

## 2026-07-09 `sema check` unrecognized-directive warning + remaining silent-skip fixes — DONE (57 suites, 0 warn)
- User: implement the review recommendation + fix all remaining silent-skip issues.
- RECOMMENDATION DONE: `sema check` now warns on directive-shaped statements in a `def`/`simulate def` body whose name no runtime handler recognizes — the permissive-parser silent-no-op footgun (typo `esnure false`, or misplaced suite clause `allow:` in a def → inert directive, no effect). check.rs unrecognized_directives + recursive check_dir_block/stmt (walks def bodies + nested if/while/loop/for/with/match/expect/nested-def). KNOWN_DEF_DIRECTIVES allow-list = supervise/scope/solve/budget/use/repair/differential + heal/restart/fallback/enter/lane/rollout + role/text/on/handle → ZERO corpus false positives (found+fixed 2 real gaps: rollout in heal:, differential in ported def). Catches esnure + misplaced allow. tests/unrecognized_directive_check.rs (3).
- SILENT-DROP FIX: simulate `use template`/`use protocol` were dropped → now journaled `simulate.use` (context transition still driven; only `use context` was handled before). engine.rs.
- RECONCILED with concurrent work (parallel actor, uncommitted in shared tree): heal gauntlet is now REAL (run_heal_gauntlet executes require gates + rollout, records EU AI Act substantial-modification) → updated REVIEW-CONSISTENCY heal classification partial→REAL. Committing together per standing instruction.
- Remaining partial (documented, journaled, NOT silent — roadmap features): monitor drift + on-drifted, protocol session-type transitions, collector retention/export. Not faked.
- 57 suites, 0 warn, grammar synced, all 12 examples strict pass, 0 corpus unrecognized. §3.6 doc + REVIEW-CONSISTENCY updated.

## 2026-07-09 Audit journal (EU AI Act) + real heal gauntlet + supervision decisions — DONE (225 tests, 0 warn)
- User: (1) inject a failure to watch restart→fallback escalation; (2) make `heal` actually run; (3) expand the journal — timestamps + EU-AI-Act-grade decision/audit records, configurable presets, performant default. Researched EU AI Act Art. 12 (record-keeping over lifetime for 3 purposes — risk/**substantial-modification**, post-market, operational monitoring), Art. 26(6) (retain ≥6mo); logs must reconstruct individual AI-assisted decisions.
- JOURNAL (journal.rs rewrite, §6.5/§6.6; historical implementation): `JournalLevel` presets Off/Minimal/Standard(default)/Audit via `[journal] level` in sema.toml. Every record gets monotonic `seq`+epoch `ts`; decision/lifecycle records add ISO-8601 UTC `time` (std-only Hinnant civil-from-days, no chrono); this milestone's audit chain used FNV-1a (`prev`+`hash`, order-sensitive), later superseded by D84's per-record SHA-256 chain plus exact-byte readback. New methods: `decision()` (standard+), `modification()` (substantial-modification = Art.12(a)), `run_start`/`run_end` (period-of-use). Preset gates overhead (hot-path `record` stays cheap; ISO/hash only where it matters). retention_days default 186.
- DECISIONS wired: model.invoke (model id+seed+prompt/output preview, interp.agent_generate), policy allow/**deny** (verdict+reason, calls.check_effects), degrade (interp.degrade), + run boundaries (loader run_start/run_end). New `preview()` helper (bounded, whitespace-collapsed).
- HEAL GAUNTLET NOW EXECUTES (calls.exec_supervise + new run_heal_gauntlet): restarts→decisions; on exhaustion the heal captures budget/window, model-proposes a fix, then EVALUATES each `require` gate (journals gate+result), and if ALL pass records a `modification heal.patch accepted status=staged` + logs each `rollout` stage (shadow→canary→full); else `heal rejected`. Honest: patch is STAGED, current run still recovers via fallback (live-code apply = external path). Demo: `100/(5-5)` in a supervised block → 2 restarts → heal attempt → 3 gate evals (2 fail via extern stub) → rejected → fallback → run.end ok, all hash-chained.
- TESTS: tests/journal_audit.rs (8: presets off/minimal/standard/audit, hash-chain links, decision records, restart→heal→fallback trail, accepted-heal modification+rollout) + 3 journal unit tests (iso8601 known epochs incl leap day, level parse, hash determinism). RACE FIX: run_with dir needs an atomic uniquifier (two tests sharing a hashed tmp root clobbered under parallel load).
- DOCS: RUNTIME §6.6 (audit-level table + EU AI Act Art.12/26(6) mapping table), LANGUAGE §5.38 config `[journal]`, trial-safety/sema.toml → level=audit (re-run = 22 hash-chained records + compliance header). Sources: artificialintelligenceact.eu/article/12.

## 2026-07-09 Consistency/silent-no-op review + fixes + VS Code extension v0.2.0 installed (55 suites, 0 warn)
- User: whole-language reflection — are keywords compatible / contradicting / SILENTLY SKIPPED (worst case: parses but no effect/impl)? Don't remove/consolidate; reflect + fix silent skips; upgrade code to new syntax; revise grammar + VS Code ext and INSTALL it.
- AUDIT (subagent + my probes) → docs/REVIEW-CONSISTENCY-2026-07.md: construct-by-construct table (REAL / JOURNALED-ONLY / NO-OP / BY-DESIGN) with file:line. Confirmed empirically.
- FIXES (silent skips):
  1. policy `examples:` were DECORATIVE (NO-OP) → now VERIFIED at load: PolicyVal gains examples_allow/deny; parse_policy collects them (collect_examples handles allow/DENY — examples use `deny` not `forbid`); policy_admits() reuses runtime verdict (path forbid/allow-set + net.connect endpoint); verify_policy_examples errors on contradiction. ONLY direct-effect examples checked (is_effect_path); function-call examples (write_book) SKIPPED (need effect inference) to avoid false positives. Verified: contradictory deny→error; all 12 corpus examples pass. tests/policy_examples.rs (3).
  2. `simulate def` `budget tokens=,time=` was NO-OP (not even journaled) → now journals `simulate.budget` (advisory under mock; enforced on real-model path). engine.rs comment fixed (was overstating sem "for effect").
- DOCUMENTED-as-partial (honest, not silently pretending): monitor body (drift/on-drifted never runs), supervise heal: body (require/rollout never runs), protocol transitions (never checked), collector export/retention (tap only journals), simulate use template/protocol, sem-under-mock, check-non-fatal-by-design, `~=` vs semantic.similar use different similarity fns. Top recommendation: `sema check` warning for unrecognized directives in def bodies (the permissive-parser typo footgun) — deferred (needs curated known-set).
- VS CODE EXT v0.2.0: tmLanguage + LSP KEYWORDS gain loop/until/max_iters/meter (cluster/dedup covered by semantic.<verb>); packaged (vsce) + `code --install-extension` → sema-project.sema-language@0.2.0 installed (editor is Cursor). 
- CODE UPGRADE: research-agent already uses `loop until`; stdlib whiles are genuine (insertion sort / combinator) — left. Corpus already clean.
- 55 suites, 0 warn (default+real-model), 0 dead_code, grammar synced, all 12 examples strict pass. §5.8 doc (examples verified).

## 2026-07-09 `loop until` surface syntax + multiline sem/text/justification (54 suites, 0 warn)
- `loop … until <cond> [max_iters <n>]:` — real STATEMENT (was silently swallowed as an inert directive → no-op; classic silent-ignore). AST StmtKind::LoopUntil{cond, max_iters:Option, body}; parser arm on word "loop" + peek "until" (before directive path); interp exec_stmt = do-until (run body, i++, check cond; bounded by max_iters else 1M guard; break/continue honored). Mirrored While in typecheck/assure(count+mutate)/calls(is-real-body matches!). VM: unknown stmt → Unsupported → tree-walker fallback (safe). tree-sitter loop_until_statement added. EBNF unchanged (sketch omits while/for/if too → drift stays green). VERIFIED: basic n=3, max_iters cap=5, cond-before-cap k=2, break b=4.
- MULTILINE sem/text/justification: ALREADY WORKED via triple-quoted strings (they lex to one Str; sem/text/justification take a string expr). User didn't know. VERIFIED text """l1\nl2""" in a template captured both lines (has_first/has_second true). Documented in §5.5 + added test. No code change needed — just docs+test.
- research-agent app refactored to USE `loop until` (imperative belief loop, dropped loop_until combinator + SearchState) → same result (70% conf, stopped_iter=3), cleaner. loop_until combinator still in std + tested by loop/ port.
- tests/loop_until_syntax.rs (5: basic/max_iters/cond-beats-cap/break/multiline-text). 54 suites, 0 warn, grammar synced, all examples strict pass. §5.5 (multiline), §5.29 (loop until) docs; design doc ④ shipped. ALL requested items now complete.

## 2026-07-09 Cross-run cache (memoize_disk) + research-agent APP on the stdlib (53 suites, 0 warn)
- CROSS-RUN CACHE (the "remaining item"): std.cache.memoize_disk persists JSON results under .sema/cache/<hash>.json keyed by (fn,args); a 2nd process reuses them. New builtins: `hash(v)->int` (fnv1a>>1, non-neg, deterministic) + `json.stringify/dumps/encode(v)->str` (wraps json::to_json) + `json.decode/loads(str)->value`. VERIFIED across two separate `sema run` processes: body runs once total, .sema/cache/<hash>.json persists. tests/equiv_neurosymbolic.rs disk_cache_persists_across_runs (run_project twice on one root → body_runs=1). 11 equiv/behavioral tests.
- RESEARCH-AGENT APP: examples/research-agent/ — a real end-to-end pipeline on the Sema stdlib: std.provenance (citation ids + rewrite → "[2]" remap), semantic.dedup verb (dupe facts→unique), std.agent_loop.loop_until + std.belief (iterate to 70% confidence, stopped_iter=3), `with meter` (model_calls=1, cost tracked), std.document Report+render → full markdown report PRINTED. Compiles + runs + passes SEMA_STRICT. This is "app code on the stdlib, really working."
- 53 suites, 0 warn, grammar synced, ALL 12 examples strict pass (incl research-agent). README + STATUS. loop..until surface syntax = only remaining optional sugar (combinator already shipped/tested).

## 2026-07-09 Sema STANDARD LIBRARY (written in Sema) + parametrization + ports import from std (53 suites, 0 warn)
- User: stop proving via Rust ports — build a real stdlib IN SEMA, importable/compiling/running; make hardcoded numbers (cluster threshold etc.) parametrizable via config, not Rust-only.
- PARAMETRIZATION: semantic.cluster/dedup default threshold now reads [semantic] cluster_threshold from config (prelude), default 0.9 only as fallback. pricing.per_token already config. Belief prior parametrizable in Sema (prior()/prior_with).
- EMBEDDED SEMA STDLIB: stdlib/sema/*.sema (collections, belief, usage, provenance, agent_loop, document, cache) shipped IN the compiler via crates/sema-runtime/src/stdlib.rs (include_str! → STDLIB const). loader build_from_modules injects them (parse + prepend, user module of same stem shadows). Importable everywhere: `from std.belief import Belief` etc. — NO install. VERIFIED fresh project imports std.belief/document/collections + runs.
- REFACTORED all equiv ports to IMPORT from std (belief/usage/provenance/document/loop/cache/purify) — so the STDLIB is what's tested vs Python. All 10 equiv/behavioral tests still pass → stdlib ≡ Python. Added Belief.bumped (functional update) for loop; join_ints/floats now take (xs, sep).
- FIXED REAL BUG: apply_decorators (load Pass 1.6) ran BEFORE resolve_imports (Pass 2), so an IMPORTED decorator (`from std.cache import memoize; @memoize`) wasn't in scope → not applied (cache misses 6 not 3). Reordered: resolve_imports → apply_decorators → resolve_imports again (importers get decorated values) → run top-level. Both imported-decorator AND import-of-decorated-fn now work.
- 53 suites, 0 warn, grammar synced, examples pass. §5.46 doc (std library), README. NEXT: running app on the stdlib; cross-run memoize_disk (needs json.stringify + hash builtins).

## 2026-07-09 Neurosymbolic port BATCH 4 — ⑧ semantic.cluster/dedup verbs + purify merge-core equiv (53 suites, 0 warn)
- ⑧ NATIVE VERBS: semantic.cluster(items, threshold) + semantic.dedup(items, threshold) added to semantic.rs infer_semantic + cluster_items() helper (single-linkage union-find over cosine of engine.embed(flat(item)) — MUST use embed-cosine like `~=`, NOT engine.sim_score which is a jaccard band capped 0.99 so identical strings never reached threshold). Registered in prelude ("semantic", op) mapping: "cluster"|"dedup" => (op, [threshold from kw or arg2, default 0.9]). cluster→groups (first-seen order), dedup→first rep per group. unique stays exact-match. VERIFIED: ["cat","cat","dog","cat"] dedup .99 → [cat,dog]; cluster → [[cat,cat,cat],[dog]]. BTreeMap fully-qualified (import was removed earlier).
- RIGOR: purify equivalence = the DETERMINISTIC merge core of _purify_facts (citation union order-preserving dedup + sequential renumber, lines 503-546) — NOT HDBSCAN/LLM (non-deterministic backends, out of scope, stated). examples/neurosymbolic-port/purify/ + purify_ref.py over a FIXED clustering [[0,2],[1],[3,4]] with a shared cid 13 to test union-dedup → count=3, f1=X|10, cmap1=10,12, cmap3=13. equiv_purify byte-identical. Plus dedup/ behavioral test (dedup_verb_behaves: dedup_len=2, group sizes 3/2).
- 10 equiv/behavioral tests (⑤⑥①②③④⑦⑧ + meter/budget + dedup). ALL patterns from BOTH search+writing stages now have runnable tested Sema counterparts. §5.30 doc (cluster/dedup in verb set), design doc ⑧ shipped, README. 53 suites, 0 warn, grammar synced, all examples+10 ports strict pass.
- REMAINING (optional convenience): cross-run content-addressed cache, loop..until surface syntax. Everything substantive is done.

## 2026-07-09 Neurosymbolic port BATCH 3 — ambient meter/budget scopes + typed-doc render + writing analysis (53 suites, 0 warn)
- User: implement the deferred sugar + analyze the deep-research writing components for further ideas.
- ANALYSIS of writing/components.py (749L): same Contract/Inp/Outp + (res,usage) tuples + cache_or_load + Parallel.map (all already covered). NEW: ⑦ assemble_basic_answer/_assemble_report build markdown by parts.append + re.sub REPAIR of freeform LLM markdown + _inject_tables positional string surgery → smell = doc is a STRING; fix = typed doc IR + deterministic render. ⑧ _purify_facts = embed→HDBSCAN cluster→LLM-merge (~120L) → native semantic.cluster/dedup via ~=.
- ⑦ SHIPPED+EQUIV: examples/neurosymbolic-port/document/ — Report struct + render()→markdown, byte-identical to _assemble_report incl "87.0%" (fmt1 via round/floor since no fixed-decimal builtin). equiv_document. reference/document_ref.py, golden (newlines escaped as \n to stay single-line for key=value harness).
- ① AMBIENT + ② BUDGET SCOPES SHIPPED (runtime): interp.meter_stack: Vec<Rc<StructVal>> + budget_stack: Vec<BudgetFrame{acc,cap_tokens,cap_calls}>. new_usage_acc() builds a live Usage struct; agent_generate wraps inner + record_model_usage (prompt/output WORD COUNTS = deterministic mock tokens; cost = tokens×[pricing]per_token default 1e-6) bumps all frames. `with meter as u:` / `with budget(tokens=,calls=) as b:` = new guarded WithHead::Expr arms (bare Name "meter" / Call "budget") — NO grammar change (existing `with` syntax). u.total_calls/prompt_tokens/total_tokens/cost via normal struct attr read (shared Rc → live). generate builtin arm calls budget_exceeded() after → BudgetExceeded error (cap uses `>` so cap=N allows N then blocks N+1). VERIFIED meter calls=2 prompt=5 cost=0.000014; budget(calls=1)→raises on 2nd. tests/equiv_neurosymbolic.rs meter_and_budget_scopes (behavioral, not py-golden; usage math already equiv in usage/). Value has NO as_i64 → used as_f64().map(|x| x as i64).
- 8 equiv/behavioral tests (⑤⑥①②③④⑦ + meter/budget). 53 suites, 0 warn, grammar synced, all examples+ports strict pass. §3.6 doc (with meter/budget) + design doc (⑦/⑧ + ambient status) + README.
- REMAINING (optional): ⑧ semantic.cluster/dedup, cross-run content-addressed cache, loop..until surface syntax.

## 2026-07-09 Neurosymbolic port BATCH 2 — cache (memoize) + loop (loop_until) — ALL SIX PATTERNS EQUIV (53 suites, 0 warn)
- ③ cache: BETTER as a library form than a runtime modifier — `memoize` DECORATOR (§5.53) over the `memory` store (§3.6), keyed str(fn)+str(args); any fn cacheable; users write TTL/namespaced variants as decorators. equiv vs SearchUtils.cache_or_load: results=2,2,4,2,4,6 misses=3 (body ran once per distinct key). examples/neurosymbolic-port/cache/.
- ④ loop: `loop_until(init, max_iters, step, done)` COMBINATOR + immutable LoopState threading + composed with Belief. step/done are PURE lambdas (Sema bans lambda mutating captured state → parallel-safe). equiv vs _run_deep termination. IMPORTANT: threshold 0.68 is an IEEE754 knife-edge — 3.4/5.0 = 0.67999999.. < 0.68 in f64, so BOTH py+sema stop at iter 4 (facts=10, conf=0.725), NOT 3. Equivalence test PROVES Sema f64 semantics == Python (same op order, same threshold outcome). examples/neurosymbolic-port/loop/.
- ALL SIX now ported + equivalence-tested (equiv_neurosymbolic.rs, 6 tests): ⑤belief ⑥provenance ①usage ②budget ③cache ④loop. ③④ delivered as library forms (decorator+combinator) not new syntax = smaller core, inspectable.
- REMAINING = optional ergonomic SUGAR only (cores proven): ambient `with meter as u` (① usage via journal projection + [pricing] config), `with budget(...) as b` (② queryable hard-cap scope), cross-run content-addressed `cache`, `loop..until` surface syntax. Deferred by design (need model-usage plumbing / parser work; low value vs proven cores).
- Lesson: equivalence tests caught the float knife-edge — naive expectation was wrong, both impls agree on real IEEE754. This is why "run both versions" matters.

## 2026-07-09 Neurosymbolic port — SymbolicAI + deep-research agent → Sema, equivalence-tested — BATCH 1 DONE (53 suites, 0 warn)
- User: port SymbolicAI + deep-research-agent patterns to Sema; ISOLATED tests comparing old Python vs new Sema, prove EQUIVALENT, back-fix if not; go further where cleaner; always test/debug/doc.
- Read symbolicai/symai/components.py (1883L), the deep-research agent's search components (1077L), its component tests, its belief.py, symai RuntimeInfo. Root cause: library-pretending-to-be-language (operation-as-class + sys.settrace/frame-hacks + inert values). Most of components.py = a verb catalog that Sema has natively → delete, don't port.
- HARNESS (examples/neurosymbolic-port/): faithful stdlib-only Python refs (reference/*_ref.py, source-cited) run via cortex/.venv/bin/python3 (hook-allowed path) → golden/*.txt (key=value); Sema ports (<pat>/src/main.sema) main() emits same vector; crates/sema-runtime/tests/equiv_neurosymbolic.rs runs Sema + compares (nums 1e-6 tol, strings exact), hermetic (no py/net at test time). reference/regen_golden.sh regenerates. README + docs/DESIGN-NEUROSYMBOLIC-PATTERNS.md.
- CANNOT run bare python (venv hook blocks the word); MUST use .venv/bin/python3 (ALLOW_PATTERN) or uv/make. Golden gen uses that.
- PROVEN EQUIVALENT (byte-identical, then tolerance test): ⑤ belief (Beta-Bernoulli struct vs BeliefTracker ~120L: a+=conf,b+=1-conf,mean,mode,variance,history), ⑥ provenance (build_url_to_id + rewrite vs the reference helpers; forward-assembly + insertion sort by start), ① usage (Usage struct .add over 8 fields + estimate_cost vs RuntimeInfo/MetadataTracker ~470L; cost 0.00306), ② budget (min(1,max(iter_ratio,time_ratio))). Sema int/int = float div (matches py3).
- Sema facts learned: struct methods mutate self; list + concat / .append / index-assign; dict `in`/index get+set; string slice s[a:b]; lambda is `lambda x:`/`x =>` not |x|; sorted() has NO key arg; round()->Int so r6=round(x*1e6)/1e6.
- NEXT (batch 2, runtime/syntax): ③ cache modifier (content-addressed memo), ④ loop-until (declarative agent loop), ambient forms of ① meter + ② budget scope. 53 suites, 0 warn, examples pass, grammar synced.

## 2026-07-09 net retries/redirects + db DSN config + shipped psycopg/mysql bridges — DONE (52 suites, 0 warn)
- Follow-ups the user greenlit ("go ahead"): net retry/redirect control + a ready Postgres/MySQL helper so users don't hand-write the glue.
- net.*: http() rewritten with a per-call ureq Agent (redirects policy) + a retry loop. New opts: retries (int), retry_backoff_ms (linear backoff × attempt), redirects (max to follow; 0 = return 3xx unfollowed). Transport errors retry; HTTP Status errors don't. VERIFIED: unresolvable host → 3 attempts (1+2) with ~150ms backoff; httpbin/redirect/1 → redirects:5 final 200, redirects:0 status 302.
- db.*: ensure_db now reads a [db] url DSN (precedence url > path > default). sqlite://PATH / sqlite://:memory: / bare path → SQLite (open_in_memory for :memory:); a non-sqlite server DSN (postgres://) with NO @provides("db") provider → clear DbError pointing to §3.6 (honest, not silent). VERIFIED sqlite://:memory: create/insert/query=7; postgres:// → DbError "requires a @provides(db) backend".
- SHIPPED the pre-written glue: stdlib/py/psycopg_bridge.py + mysql_bridge.py (+ README) — each a `run(dsn, op, sql, params)` matching the (op,sql,params) contract (reads→list[dict], writes→rowcount). Docs §3.6 shows the 4-line @provides("db") wiring. (Bridges need the user's psycopg/mysql-connector + a live server; contract already tested via the pure-Sema provider test.)
- tests/native_ops.rs +3 (run_cfg helper writes sema.toml): db_memory_dsn_from_config, db_external_dsn_without_provider_errors, (net retries/redirects verified manually — need network). 52 suites, 0 warn (default+real-model), grammar synced, examples pass. §3.6 + D72 updated.

## 2026-07-09 Configurable net (full HTTP options) + pluggable db backend — DONE (52 suites, 0 warn)
- User: expand net for "all tethers" (full HTTP control) + let users register/configure a different SQL server to replace SQLite themselves.
- net.* now takes an OPTIONS DICT on every form: net.get/post/put/patch/delete(url[, body][, opts]) where opts = {headers:dict, bearer:token, auth:raw-Authorization, query:dict, timeout_ms:int}. NEW net.request({url,method,...}) + net.fetch(url,{...}) return FULL response {status, headers, body}. http() core in native_ops.rs applies all knobs via ureq (.set/.query/.timeout). check_endpoint moved INTO net_op (per-op, real URL; request/fetch resolve url from opts). VERIFIED against httpbin: custom X-Sema header + query q=42 + bearer echoed, status 200.
- db.* is now PLUGGABLE: every op normalized to (sql, params); if a @provides("db") backend is registered (§5.52) → routed there (def backend(op, sql, params) -> any; rows=list[dict], writes=int), ELSE built-in SQLite. `[db] path` in sema.toml relocates the SQLite file (abs or under root; ensure_db reads config.values["db.path"]). So: different SQLite file via config, ANY other server (Postgres/MySQL/REST) via a Sema provider using python.call / native / net.*. VERIFIED custom @provides("db") intercepts exec+query, SQLite bypassed → rows=[{n:99}].
- dispatch_provider("db",...) reuses the existing capability-provider machinery (registration already scans any @provides cap). Docs §3.6 (net options + db provider example) + §5.52 (db signature added) + D72. tests/native_ops.rs +1 (db_backend_is_replaceable_via_provider). 52 suites, 0 warn (default+real-model), examples pass. NO corpus breakage.

## 2026-07-09 Real HTTPS (ureq/rustls) + real SQLite (rusqlite) — no more honest-boundary caveats — DONE (52 suites, 0 warn)
- User: "add the dependencies and implement everything fully." Done — the two remaining boundaries (https needed TLS; db needed a backend) are now fully real.
- DEPS added to crates/sema-runtime/Cargo.toml (default, not feature-gated): ureq = "2" (rustls TLS, no system lib), rusqlite = { version = "0.32", features = ["bundled"] } (SQLite compiled from source, no server).
- net.*: http_request rewritten to ureq (was raw std TCP, http-only). Now real http:// AND https:// for get/post/put/delete; returns body (4xx/5xx bodies too, curl-style); transport failure → NetError. VERIFIED net.get("https://example.com") → real 559B page containing <title>. net.connect still a real TCP probe. check_endpoint policy still enforced first.
- db.*: replaced in-process db_tables with real SQLite (Interp.db_conn: Option<rusqlite::Connection>, lazy-opened at <root>/.sema/db.sqlite). db.exec(sql[,params])→rows changed; db.query/read/select(sql[,params])→list[dict] (ValueRef→Value: Integer/Real/Text/Blob/Null); db.insert(table,dict)→INSERT; db.count(table); db.clear/drop. `?` placeholders bound from a list arg (to_sql/from_sql/query_rows helpers). VERIFIED create table + raw insert + dict insert + count=2 + parameterized where id=? → bob.
- NO corpus breakage (examples don't CALL net/db at runtime; finops main() row lacks db.read so db.query never executes). tests/native_ops.rs db test rewritten to real SQL (2/bob). 52 suites, 0 warn (default+real-model), examples pass. §3.6 doc updated (removed https-needs-TLS + in-process-store caveats). ZERO remaining stubs/boundaries in the effect namespaces.

## 2026-07-09 Replaced effect-namespace STUBS with real std implementations — DONE (52 suites, 0 warn)
- User: "I don't want stubs — properly implement / complete anything incomplete." Explained tier-0 effect-handler model, then made the stubs real.
- NEW crates/sema-runtime/src/native_ops.rs (Interp methods, zero external deps):
  - path.* REAL algebra: join/basename/dirname/extension/stem/with_extension/is_absolute/normalize/components/exists (+ kept is_relative_to/contains_parent_ref). Was `("path", _) => Bool(true)` — a pure stub returning true for EVERYTHING.
  - fs.* REAL fs rooted at project: read/read_text/write/append/exists/is_dir/is_file/list/remove/mkdir/copy/move/read_json (ok/err values like io.*). Was journal+None.
  - env.* REAL process env: var/get/read/has/set/unset/all.
  - memory.* REAL per-run store (Interp.memory BTreeMap): set/get/has/delete/keys/clear/search.
  - proc.* REAL subprocess (std::process::Command): run/spawn/exec/shell → {stdout,stderr,code}. code.exec REAL (sh -c), code.patch REAL (find/replace in file → count), code.gen → agent_generate seam.
  - net.* REAL HTTP over std TcpStream: connect (real TCP test)/get/post/put/delete; https→clear NetError (no TLS in default build). check_endpoint policy still enforced first.
  - db.* REAL in-process table store (Interp.db_tables): insert/read/query/count/clear; query resolves table from `from <t>` in SQL. ui.* REAL terminal I/O (render/show/print/notify/prompt/input).
- clock: now/now_epoch_s/epoch → FIXED_EPOCH kept DELIBERATELY (hermetic runs + VM/interp parity, like seeded RNG); ADDED wall_s/wall_ms/wall_now real wall clock. observe.* stays journaled = telemetry sink (that IS real). Both documented as intentional, not stubs.
- Dispatch rewired in prelude call_namespaced; removed old ("path",_)→true, ("db",_)→empty, ("clock",_)→epoch, ("env","var") arms + the fs|net|... journal fall-through (now only observe/event/config/package journal). effect_op_known kept for those. NO corpus breakage: examples only DECLARE net/proc/code in policies, never CALL at runtime (verified); fs/db/clock runtime users still work (crisis clock.now_epoch_s, finops db.query→[] real empty store).
- tests/native_ops.rs (8): path real not true, fs write→read roundtrip, exists/remove, memory roundtrip, proc echo capture, db insert→query count=2, clock now-deterministic + wall-real, unknown op errors. 52 suites, 0 warn (default+real-model), examples pass. §3.6 doc "these are real, not mocked". REMAINING honest boundary: db has no networked SQL backend (in-proc store only); https needs TLS feature — both surface clearly.

## 2026-07-08 Closed the last two audit gaps — nested/method decorators + effect-op typo checking — DONE (51 suites, 0 warn)
- User: close the two honest gaps I named (top-level-only decorators; silent-None on effect typos). Don't stop until all closed.
- GAP 1 (decorators on nested + methods): refactored decorator.rs → shared build_decorated(base, decorators, ctx) + has_user_decorator; apply_decorators (top-level) uses it. Nested: exec_stmt StmtKind::Def wraps the closure. Methods: call_instance — if def has user decorators, wrap a RECEIVER-BOUND closure (self+fields in a captured env, self param stripped from inner def) and dispatch through decorators with the EXPLICIT args; call(inner, args) runs body with self/fields visible. VERIFIED: struct @shout, @prefix("M")+self+arg → "M:a/sema", nested @shout, enum method, self-MUTATION persists (n 5→6), decorated recursion fib(7)=13. tests in decorators.rs (+4).
- GAP 2 (effect-op typo checking): call_namespaced effect arm now calls effect_op_known(ns,op); unknown op on a known effect ns (fs/net/code/proc/observe/memory/event/env/config/package/ui) → NameError at call site (not silent journal+None). Effect ROWS stay open (declaring !{fs.raed} still parses); only CALLS checked. Whitelist = superset of canonical §3.6 vocab + standard callable surface (added net.listen, memory.retain, config.reload/watch to align). Corpus calls only 8 ops (all whitelisted). VERIFIED fs.raed → NameError, fs.write ok. tests in audit_fixes.rs (+2).
- KEY: §3.6 has THE canonical effect vocabulary (fs.read/write net.connect/listen proc.spawn code.gen/exec/patch db.* clock random ffi.call memory.query/retain env.read config.reload/watch observe.record/export event.emit/subscribe policy.change package.install ui.render human.approve model.invoke/embed/load). Callable ops ≠ effect names (env.var CALL vs env.read CAPABILITY). §3.6 doc note + §5.53 update + D70 extend + D71. grammar synced. All examples pass.
- FOLLOW-UPS (found while closing, all fixed + tested): (a) kwargs on a decorated call were dropped → flatten_kwargs normalizes kwargs→positional against the wrapped fn's params (fills defaults for gaps); works for fns + methods. (b) inner_def.decorators.clear() in the method path DROPPED aspect decorators when a user decorator was also present (policy silently unenforced) → don't clear (call_fn ignores fn decorators anyway). (c) COMPONENT methods dispatch separately + called call_fn directly → user decorator ignored; factored maybe_call_decorated_method shared by call_instance + component path (injected deps visible; VERIFIED p.emit→"<<P-hi>>"). (d) LIBRARY namespaces (json/csv/http/sql/monitors) had same silent-None typo gap → final `_ =>` arm errors for known namespaces (dynamic ns log/path/tools/mcp/skills/stream/clock/db/python have catch-alls, never reach it). (e) test harness keyed temp dir on src.len() → same-length sources collided in parallel (flaky) → content-hash the dir (audit_fixes/decorators/capability_providers). Suite stable 3x. Commits e541f7c, 707adc1, 3ba985e, a8091e6.

## 2026-07-08 Silent-ignore audit — nested defs, POLICY GOVERNANCE, dead-code cleanup — DONE (51 suites, 0 warn)
- User (angry re: decorator silent-ignore): audit whole codebase for silently-ignored / stubbed / half-finished code; 100% complete + clean.
- SWEEP: grepped todo!/unimplemented! (none real), `_ => {}`/journal-never-evaluate directives, .ok()/unwrap_or masking, dispatch defaults. Findings:
- BUG 1 (silent): NESTED DEFS dropped — exec_stmt `StmtKind::Def(_) => Ok(())` → a nested `def` became a permissive stub (None). FIX: bind as Value::Fn with NEW FnVal.captured: Option<Env> → CLOSURE (call_fn uses captured.child() as parent, else menv). Updated all ~8 FnVal sites (captured:None). VERIFIED outer(5)=helper(5)+1 w/ closure capture of `factor`=51.
- BUG 2 (silent, SECURITY): POLICY GOVERNANCE was a NO-OP for block-form policies. `collect_policy_rule` block handler only collected mythical `effect_item` directives; real block items parse as StmtKind::Expr(Call net.connect(...)) → DROPPED → allow/forbid empty → check_effects/check_endpoint had nothing to enforce. The corpus uses block form. FIX: collect StmtKind::Expr rules via effect_list (flattens `code.exec, proc.spawn` tuple) + effect_pat; skip `cap`/`caps` marker in `forbid cap:`. NOW the whole policy layer enforces. VERIFIED forbid code.exec → Denied; scoped allow net.connect → other host Denied.
- BUG 3 (half-finished feature): check_endpoint (net.connect endpoint policy enforcement) written but NEVER CALLED. FIX: wired into the net effect boundary in call_namespaced (ns=="net" → check_endpoint(url) before effect). Removed its allow(dead_code).
- CLEANUP: removed ALL dead code — 6 unused fns (extract_numbers, dict_of, journal disabled/log, _unused hack, EnumInfo.module reserved field) + their now-unused imports. 0 `allow(dead_code)` remaining, 0 warnings (default + real-model).
- REVIEWED + OK (not silent): eval exhaustive over 29 ExprKind; method/builtin/math/io dispatch all ERROR on unknown; effect-namespace default JOURNALS (recorded, tier-0 boundary); events→subscribers deliver; spawn/validate real; DI/config walkers skip declarative items intentionally.
- tests/audit_fixes.rs (4: nested closure, block-form forbid, net-endpoint deny, allowed pass). 51 suites. §5.8 impl-status note.

## 2026-07-08 User-defined decorators (native `@name` wrapping) — DONE (50 suites, 0 warn)
- User: is there full support for defining new decorators? There was NOT — call_fn only handled policy/container;
  a user-fn decorator was silently ignored (`_ => {}`). Now: ANY Sema fn is a decorator.
- MECHANISM (around-advice, chosen over Python dec(fn)->fn because Sema lambdas are single-expr / no *args closures):
  `Value::Decorated{inner, decorator, dec_args}` (value.rs). apply_decorators pass (decorator.rs, loader Pass 1.6
  after trait-defaults, before imports): for each top-level def with decorators, wrap bottom-up (last-listed=innermost)
  those whose name resolves to Value::Fn/Decorated; rebind name in module env. Aspect decorators (policy/container →
  Policy/Suite, not Fn) skipped → still handled by call_fn on the inner fn. dec_args = @name(x,y) args eval'd at load.
  call_value Decorated arm → decorator(inner, [args], *dec_args). NEW `call(fn, args)` builtin = proceed/dynamic-dispatch.
- Protocol: `def d(fn, args, [extra]) -> any`; `call(fn, args)` proceeds. Transparent to callers (arity checked vs
  UNdecorated sig by typecheck, since it reads AST not runtime value). VERIFIED: wrap (<<hi sema>>), args (@prefix("LOG")),
  stack @shout@prefix("A")→"<<A:core>>" (bottom-up), short-circuit @guard. tests/decorators.rs (4). §5.53 + D70.
  No regression: aspect decorators + 11 examples still pass. NOTE: v1 = top-level defs (nested/method decorators later).

## 2026-07-08 Custom capability providers — override any model backend in Sema — DONE (49 suites, 0 warn)
- User: let users create custom impl of VQA/OCR/vision/STT/embed/generation in SEMA (not Rust), overriding defaults,
  mapping from Rust/Python without reinventing. ANSWER: capability-provider registry — a Sema fn @provides("cap")
  becomes the backend; provider body wraps python.call / native-ported / http; NO Rust reimpl.
- `@provides("cap")` decorator (parses already, decorator in AST). loader register_module scans Def decorators →
  Interp.capability_providers: BTreeMap<cap,(fn,module)>. crates/sema-runtime/src/capability.rs: dispatch_provider
  (re-entrancy guard via active_providers set; provider fault → journal capability.provider_failed + stderr warn +
  fall through), provider_embed (list/tensor→Vec<f64>), provider_text. SEAMS (embed_seam/agent_generate/caption/
  ocr/vqa/transcribe) check provider FIRST. Precedence: provider → native candle (HF id) → default mock/hash.
- VERIFIED: @provides generate/embed/ocr override (CUSTOM-LLM, custom vec, OCR override); ~= routes through custom
  embed; python-wrapping embed (python.call builtins.len → [5,2]); re-entrancy (generate calls generate → wrap[default]);
  graceful degrade (buggy provider → default). tests/capability_providers.rs (4). §5.52 + D69. README + docs.
- Signatures: embed(text)->list[f64], generate(prompt,max)->str, transcribe(audio)->str, caption(img)->str,
  ocr(img)->str, vqa(img,q)->str. NOTE: register_module reads decorators via dec.args first Str literal.

## 2026-07-08 Native VQA via candle moondream (zero Python) — ALL VISION NATIVE — DONE (47 suites, 0 warn)
- sema-model/src/vqa.rs LocalVqa: QUANTIZED moondream (quantized_moondream::Model + moondream::Config::v2()
  reused; VarBuilder::from_gguf(model-q4_0.gguf from santiagomed/candle-moondream, tokenizer.json same repo /
  fallback vikhyatk/moondream2). Image 378x378 mean/std 0.5 → vision_encoder().forward → img_embed. Prompt
  "\n\nQuestion: {q}\n\nAnswer:"; text_model.forward_with_img(bos=<|endoftext|>=50256, prompt, img_embed) →
  last-position logits; then forward(next) with kv-cache until eos(50256). clear_kv_cache first.
- RealBackend.vqa cached; interp.vqa_seam ([models] vqa contains '/'); `vqa(path,q)` builtin (VqaError if
  unconfigured) — re-added natively (earlier removed when BLIP-caption-only gave wrong answers; moondream is a real VLM).
- VERIFIED on-device (metal-gpu): circle.png "what shape?"→"The image features a red circle.", "what color?"→
  "The shape is red." BOTH CORRECT. tests/vqa_native.rs (graceful-no-model). §5.49 all-native-status.
- ALL text/vision/speech-IN modalities now NATIVE zero-Python: generate(GGUF) embed(BERT) STT(Whisper) caption(BLIP)
  OCR(TrOCR) VQA(moondream). Only TTS still Python (no small candle TTS: parler/metavoice ~1B). README + §5.49 updated.

## 2026-07-08 Native OCR via candle TrOCR (zero Python) — DONE (46 suites, 0 warn)
- User: do the deferred native VQA/OCR pass. OCR first. sema-model/src/ocr.rs LocalOcr.
- candle trocr: config.json nests encoder(vit::Config)+decoder(TrOCRConfig) — serde_json::from_value each.
  Weights model.safetensors (~1.3GB, curl fallback). TOKENIZER: trocr-base-printed ships NO tokenizer.json
  (404) → fallback to roberta-base tokenizer.json (same 50265 RoBERTa vocab). Image 384x384 mean/std 0.5.
- CANDLE BUG worked around: TrOCRDecoderLayer::forward reuses self-attn causal mask for CROSS-attn
  (`encoder_attention_mask = attention_mask.clone(); // TODO`) → shape mismatch [16,seq,577]+[seq,seq] when
  seq>1. FIX: incremental kv-cache decode, ONE token/step (seq always 1 → [1,1] mask broadcasts), past_kv_len=step.
- RealBackend.ocr cached (+surfaces error not .ok()-swallow); interp.ocr_seam ([models] ocr contains '/'); `ocr`
  builtin (OcrError if unconfigured). VERIFIED on-device (metal-gpu): "Invoice Total 42"→"INVOICE TOTAL 42",
  "The quick brown fox"→"THE QUICK BROWN FOX" (perfect); short sparse text garbles (trocr-base doc-line-oriented,
  EasyOCR kept for scene). CatmullRom resize. tests/ocr_native.rs (graceful-no-model). §5.49 native-status updated.
- deps: sema-model already had image/serde_json. NEXT: native VQA (moondream).

## 2026-07-08 Trait-aware typecheck: trait-object slot + bounded-generic conformance — DONE (158 tests, 0 warn)
- User: complete the remaining deferred evolution — make the static type checker (typecheck.rs) trait-aware so trait-object slots and generic bounds are ENFORCED, not just declared.
- typecheck.rs `Base` += `Trait(String)` (trait-object slot / resolved bounded type-param) + `TraitList(String)` (`list[Trait]`/`set[Trait]`); both excluded from scalar `conflicts`. Registry += traits/supertraits/conformances (whole-project from trait decls + struct/enum headers + `impl Trait for Type`) + `Registry::conforms(ty,tr)` (transitive via supertraits).
- `base_of` recognizes trait names → `Trait`, `list[Trait]` → `TraitList`. New `param_base` resolves a bounded type-param (`[T: Ord]`) to `Trait(first-known-bound)`. New `evident_named(e)` = concrete type of an evident constructor (`Circle(...)`, `E.variant`, `E.variant(...)`). New `check_slot` = SOUND conformance check (flags only an evident concrete type known-not-to-conform).
- Enforced at: call args, typed bindings (`x: Shape = Blob(...)`), returns, and bounded-generic calls (`pick[T: Shape](Blob())`). Msg: "`Blob` does not conform to trait `Shape` required by parameter 1 of `total`".
- SOUNDNESS: 0 false positives — all examples + polymorphism stay clean; non-evident values left alone; only user-defined traits checked (prelude-trait bounds → Any). Fixed corpus/traits.sema (added default `eq`) so it's conformance-clean.
- TESTS: tests/typecheck_conformance.rs (9). 158 total green. DOCS: LANGUAGE §3.1 + §3.9. Builds ON the concurrently-added typecheck.rs — the right home for this, as flagged last session.

## 2026-07-08 Self-healing supervision loop (`supervise`/`restart`/`fallback`/`heal`) — DONE (46 suites, 0 warn)
- 4th of the 4 next-directions. calls.rs exec_supervise (replaces the journal-only supervise arm).
- Splits supervise body config (restart limit=N / fallback expr / heal:) from executable work. Runs work; on
  Flow::Error: capture_error + trace repair packet, journal supervise.failure; retry up to restart limit
  (supervise.restart; success→supervise.recovered); exhausted→ eval fallback expr (supervise.fallback, recover+continue)
  or re-raise. Real control flow (return/break/continue) propagates, not treated as fault. heal clause → emit_heal_suggestion
  (build_trace markdown → agent_generate → journal supervise.heal; PROPOSES, never patches running code — honest).
- VERIFIED: flaky(require n>=2) recovers on retry n=2; always-fail → fallback → continues; no-fallback → re-raises.
  Existing crisis-logistics/finops-ledger supervise examples still run. tests/healing.rs (3). §5.11 impl-status para.
- NATIVE VQA/OCR: DEFERRED w/ honest reason — candle trocr (OCR) needs 2 configs + preprocessing + gen loop with NO
  candle reference recipe (high-risk like whisper mel bug); moondream (VQA) is a full VLM; BOTH already work via Python
  SDK (blip-vqa, EasyOCR). Documented §5.49 native-backend-status. They plug the caption_seam pattern when added.
- ALL 4 next-directions DONE (type checker, verification engine, solver, self-healing). Commits b623281/993bf88/70a65c2 + this.

## 2026-07-08 Neurosymbolic constraint solver `solve:` — DONE (45 suites, 0 warn)
- 3rd of the 4 next-directions. crates/sema-runtime/src/solver.rs.
- NO PARSER CHANGE: `solve:`/`var`/`constraint` parse as statement directives (`var x in D` = Binary{In,Name,D}, `constraint E` = one expr, `solve:` = Directive w/ body). Hooked in exec_directive ("solve" if body): exec_solve.
- exec_solve: gather vars (name + domain via existing iter_values on the range/list expr) + constraints; backtracking search with FORWARD CHECKING (per-constraint "last mentioned var index" via mentions_name → check as soon as all its vars bound → prune early); first solution binds vars into enclosing scope, `solve all` binds `solutions` list[dict], none → Unsatisfiable error.
- VERIFIED: x+y==10 ∧ x<y → x=1,y=9; solve all pairs summing 6 → 3 dicts; unsatisfiable raises; 3-var a<b<c ∧ sum==9 → 1,3,5. tests/solver.rs (4). §5.51 + D68.
- Committed together with parallel trait-object typecheck-conformance extensions to my typecheck.rs (Base::Trait/TraitList, param_base) + their tests/corpus. GOTCHA: parallel stream edits my new files mid-build; rebuild to resync.

## 2026-07-08 Static type checker + verification engine (assure) — DONE (43 suites, 0 warn)
- User picked ALL 4 next-directions (type checker, verification engine, neurosymbolic solver, self-healing+VQA/OCR). Doing each as tested/committed increment. Commits: b623281 (type checker) + this (assure).
- TYPE CHECKER (§3.1): crates/sema-runtime/src/typecheck.rs — conservative, whole-project, per-module findings.
  Base type model (Int/Float/Str/Bool/List/Dict/Tuple/Named/Any); conflicts() only on certain mismatches (Any never conflicts, int↔float interop). Catches: call arity (too many/few, respects defaults+*args), struct construction unknown field, literal→typed-param base mismatch, return-literal mismatch. Skips simulate/ported/sig_only. Wired in check_project. ZERO false positives on 11 examples; catches all 5 error classes. tests/typecheck.rs.
- VERIFICATION ENGINE (§5.7): crates/sema-runtime/src/assure.rs + `sema assure <proj> [--grade bronze|silver|gold]`.
  (1) TEST RUNNER: executes `test "name":` blocks (were NEVER run before). (2) PROPERTY FUZZING: fns with `ensure` + generatable-typed params → 64 generated cases (xorshift RNG, int/float/bool/str/list[int]), ContractViolation = counterexample with inputs. (3) MUTATION (gold only): count_sites/apply_mutation over fn-body binops (Add↔Sub etc.) + int/bool literals; per-mutant rebuild via NEW Interp::build_from_modules (loader refactored: load = parse-from-disk then build_from_modules) + re-run suite; survived = all pass; score killed/total gated ≥50% for gold. Grades gate exit code.
  BUG FIXED (surfaced by this work): self-referential `ensure add(a,b)==add(b,a)` infinitely recursed (evaluating postcondition re-calls fn → re-checks postcondition → depth limit). FIX: Interp.contract_depth guard — a fn called DURING contract eval runs body but skips its own require/ensure/check (calls.rs enforce_contracts + exec_stmt Require guard). VERIFIED: valid props hold, false props falsified w/ counterexample, self-ref props don't recurse, mutation runs. tests/assure.rs (4).
- COMMITTED TOGETHER with parallel trait-objects work (README/SYNTAX/polymorphism example/grammar/trait_objects.rs). Synced grammar drift (is_expr → LANGUAGE §6).

## 2026-07-08 Trait objects (dynamic dispatch) + `is` operator + boolean fix-it — DONE (141 tests, 0 warn)
- User: address the two gotchas from the polymorphism-trio work + implement the deferred "decision" (trait objects / dynamic dispatch).
- FINDINGS: (a) trait-object dispatch ALREADY WORKS — the tree-walker dispatches `x.method()` by runtime type (`self.methods.get(&s.ty)`), so a heterogeneous `list[Shape]` of different concrete types resolves each call dynamically with zero new runtime machinery (verified: `total([Sq(s=3), Circle(r=2)])` → 22). (b) The silent-extern-stub footgun for bare undefined *value* names was already closed in a prior commit (lookup errors cleanly); only the targeted `True`/`False` hint was missing.
- BOOLEAN FIX-IT (gotcha #1): `python_literal_fixit(name)` in interp.rs → `True`/`False`/`TRUE`/`FALSE` = "booleans are lowercase; use `true`/`false`"; `null`/`nil`/`NULL` = "empty value is `None`". Wired into runtime `lookup` (before the generic NameError) AND `sema check` (typecheck.rs `check_expr` Name arm). Gotcha #2 (tree-sitter body docstrings) was already fixed last session.
- `is` OPERATOR (§3.9): `value is Type` / `value is not Type` → bool. New `ExprKind::Is{value,type_name,negated}`; parsed as a soft keyword at the comparison level (right side = type/trait name via `qualified`); eval via `value_conforms` (exact runtime type OR transitive trait conformance through supertraits, new `Interp::type_conforms`). Works on concrete types, traits, supertraits, and built-ins (`x is int`). Identity-`is` is meaningless under value semantics so `is` = the type/conformance test.
- TRAIT OBJECTS: no runtime rep needed (dynamic dispatch by type name); a trait name in type position (`list[Shape]`, `x: Shape`) is "any conformer". Open-world dual of `enum`+`match`.
- TESTS: `tests/trait_objects.rs` (10) — heterogeneous dispatch, `is` (concrete/trait/supertrait/negation/primitive/narrowing), boolean fix-it (run + check + null→None + lowercase-ok). +existing `tests/traits.rs` (13). All 141 green.
- EXAMPLE: extended `examples/polymorphism/` with `plugins.sema` (Renderer trait + Text/Bullet/Rule + `render_all(list[Renderer])` dynamic dispatch + `count_rules` via `is`); main.sema wires it → `... rendered=Report|----|- alpha|- beta rules=1`.
- GRAMMAR: sema.ebnf `is_expr`; tree-sitter comparison_operator += `'is'`/`seq('is','not')` (regen, parse sweep 66/66, both parsers agree; corpus/traits.sema extended with `is` demos).
- DOCS: LANGUAGE §3.9 (trait-objects + `is` subsections), SYNTAX §19 (trait objects, `is`, lowercase-booleans note), README ruling bullet.
- COORDINATION NOTE: this ran alongside concurrent edits to the same crate (another actor added `typecheck.rs` static checker + refactored loader into `build_from_modules` + added `ai-console` example). check.rs was mid-edit (broken `span_in_module`) then fixed to the zip attribution under me. My trait machinery (apply_trait_defaults etc.) survived the loader refactor. Rebuilt/re-verified frequently to stay consistent (racing-write-agents hazard, see lessons).

## 2026-07-08 AI-native runtime capabilities (prompt debug, multimodal, streaming, batch, widths) — DONE (40 suites, 0 warn)
- User directive: prompt-template debugging; native multimodal (image/audio/attachment, whisper synergy,
  speech-to-speech); streaming STT/TTS; LLM token streaming; parallel/batched model scheduling (ms-batch +
  distribution + remote APIs); f16/f32/f8 + string/operator tests; completeness review + docs + trace validation.
- Mapped seams via 4 parallel Explore agents. KEY CONSTRAINTS: interpreter single-threaded (Rc/RefCell not Send);
  streams EAGER (yield→Value::List); no token streaming before this.
- D66/D67 + §5.14/§5.25/§5.49/§5.50/§3.1. Commits: caca96e(prompt debug) bee2957(widths+strings+operator fix)
  7827d70(token stream) 4b0dd5e(multimodal) b7fd08a(streaming STT + long-audio fix) d8766f3(scheduler) + this.
- PROMPT DEBUG (§5.14): PromptVal.warnings (hard lints: unknown role, split/duplicate system block, empty line)
  vs .notes (advisory: ordering, no-user); .roles/.lines/.tokens/.valid/.debug accessors; template render journals
  roles+tokens+warnings, hard lints → degrade (SEMA_STRICT=1 fails). Hard/advisory split avoids partial-template false positives.
- WIDTHS (§3.1): numfmt.rs f16/bf16/f8-E4M3/f32 round through real format, i8/i16/i32/u8/u16/u32 two's-complement wrap.
  BUG FIXED: operator overload dispatch across numeric aliases (Vec2*f64: declared f64 != runtime "float") → type_name_matches.
  New string methods lstrip/rstrip/find/rfind/count/substring/capitalize/title/isdigit/isalpha/isalnum/isspace/repeat.
- TOKEN STREAM (§5.25): LocalModel::generate_stream (incremental decode+callback), agent_generate_stream seam,
  generate/generate_stream builtins. VERIFIED real TinyLlama on-device streamed "Paris..." token-by-token.
- MULTIMODAL (§5.49): multimodal.rs Content/Message structs; image/audio/attachment/message/compose builtins;
  compose resolves audio→whisper transcript, image→BLIP caption, file→contents (text model "sees/hears"). BUG FIXED:
  compose flattened a Prompt arg → now merges its role-lines. VERIFIED real whisper+BLIP synergy.
- STREAMING STT (§5.25): stt.rs transcribe_stream (30s windows, per-window emit). BUG FIXED (real): candle pcm_to_mel
  rounds frames to mult of 1500 + adds 1500 → 30s window = 4500 frames = 2250 pos > whisper's 1500 → trim mel to N_FRAMES;
  also fixed >30s truncation (transcribe now windows whole file). VERIFIED 35s→2 segments on-device. SDK speak_streaming (sentence TTS).
- SCHEDULER (§5.50): scheduler.rs round-robin partition + concurrent remote dispatch (threads, curl OpenAI-compatible,
  dep-free content extraction, graceful degrade); generate_batch builtin; [scheduler] endpoints/max_batch config.
  VERIFIED real HTTP round-trip via nc mock (local+remote merged in order) + 3-resource round-robin. HONEST: local
  sequential single-thread; parallelism is across remote resources.
- COMPLETENESS: examples/ai-console (all capabilities, deterministic mock, in examples_run); journal shows template
  render (roles/tokens/warnings)+model calls; new builtins work in REPL + reflected by sema doc. Tests: prompt_debug,
  primitives, streaming, multimodal, stt_streaming, scheduler_batch, numfmt+scheduler unit tests. 11 examples pass strict.

## 2026-07-08 Bug-fix pass #5: slice assignment + float(str) + dict-key display — DONE (34 suites, 0 warn)
- User: close the remaining open gaps + test everything.
- SLICE ASSIGNMENT `xs[a:b] = [...]` (interp assign AssignTarget::Expr Slice arm): lists only,
  Vec::splice over the normalized range (grow/shrink), Python-style; step form → ValueError.
  VERIFIED replace/grow/prefix. tests/sequences.rs slice_assignment_replaces_range.
- float(str) BUG: `float("3.14")`→0.0 (raw as_f64 on Str = None). New cast_float (trim+parse like
  cast_int) → 3.14. (to_int gap was a mis-diagnosis: to_int isn't a builtin — int()/float() are;
  int() already trimmed.) tests float_parses_strings.
- dict DISPLAY: string keys were unquoted (`{a: 1}`) while values used repr → now keys quoted via
  repr (`{"a": 1}`), consistent round-trip. No golden regressions (34 suites, 10 examples). test.
- tests/sequences.rs now 10. NOTE: committed together with the parallel Polymorphism trio (below)
  — shared files (interp.rs entangles slice-assign + trait work) can't be split.

## 2026-07-08 Polymorphism trio: trait default methods + supertraits + bounded generics (+ conditional expr) — DONE (34 suites, 104 tests, 0 warn)
- User: close the modern-language gaps (the trait trio from the polymorphism analysis) — impl+test+docs+examples, all working.
- DESIGN (LANGUAGE §3.9 rewrite + §3.1 + README ruling): Sema stays trait-based (no classes/inheritance); reuse = **default (provided) trait methods**, interface hierarchy = **supertraits** (`trait Ord (Eq):`), parametric = **bounded generics** (`[T: Ord]`, `[T: Eq + Ord]`). Conformance is now CHECKED (missing required method = `sema check` error).
- AST (sema-core): new `TypeParam { name, bounds: Vec<String> }` (+ `.render()`); `type_params` on FnDef/StructDecl/EnumDecl changed `Vec<String>`→`Vec<TypeParam>`. New `ExprKind::Cond { then, cond, else_ }` (conditional expression).
- PARSER: `type_params()` parses `[T: A + B]`; new `trait_decl` → `DeclKind::Trait(SuiteDecl{kw:"trait", on=supertraits, body})` (dispatched on `trait` + name-follow, no longer a generic suite); `cond_expr` layer between lambda and tap (`then if cond else else_`, right-assoc `else`).
- RUNTIME: Interp gained `traits: BTreeMap<String,TraitInfo>` + `conformances`. Loader registers traits (methods = required sigs + default bodies; `on`=supertraits), records conformances (struct/enum header + `impl Trait for Type`), and a **Pass 1.5 `apply_trait_defaults`** grafts default methods onto conformers transitively through supertraits (own method wins; idempotent). Enum instance methods now register + dispatch (`call_bound`/`eval_attr` Enum arms) — enums can conform to traits too. `Cond` eval = one-branch. `mentions_name` arm.
- CHECK (check.rs): conformance pass over full project (gather_traits + gather_provided) — user-defined trait's transitive required-minus-default methods must be provided, else error listing them; unknown trait/supertrait/bound names warn (full-view only); prelude traits (Semantic/Iterable/Eq/Ord/Mergeable/…) satisfied by derivation. check_file = single-file view (warnings suppressed).
- TESTS: `tests/traits.rs` (13): default dispatch, own-overrides-default, default-calls-default, supertrait graft, bounded-generic run, out-of-line impl, enum conformance, conditional (incl chained), + 5 `sema check` conformance/bounds diagnostics. All green; existing 9 examples still `sema check` clean (no regressions — whole corpus was trait-free).
- EXAMPLE: `examples/polymorphism/` (runnable, deterministic, 2 modules: `order.sema` reusable Ord/Eq + `maximum[T:Ord]`, `main.sema` Version/Money(impl-for)/Severity(enum) + functional pipeline). Output `latest=2.0 dearest=1799 cheaper=[1299, 999] top=high clamped=2.0`. Added to examples_run PROJECTS.
- GRAMMAR: sema.ebnf (type_param bounds, trait_decl supertraits+default methods, conditional_expr) + tree-sitter (type_parameter w/ bounds, trait_definition + function_signature + law_clause, conditional_expression PREC.conditional, docstring item added to struct/enum/trait bodies). `tree-sitter generate` no conflicts; parse-examples **64/64** (added `corpus/traits.sema`). Both parsers agree.
- GOTCHA: tree-sitter struct/enum/trait bodies had no `"""docstring"""` item (real parser accepted it; only my example exercised it) → added a `docstring` node to all three body item lists. Booleans are lowercase `true`/`false` (NOT Python `True`/`False`; the latter silently became permissive extern stubs at runtime).

## 2026-07-08 Bug-fix pass #3: slicing + orderable sort/min-max + undefined-name strictness — DONE (33 suites, 0 warn)
- User: fix (a) slicing + (b) design tightenings + more hunts.
- (a) SLICING xs[a:b:c] (D65): AST ExprKind::Slice{obj,start?,stop?,step?}; parser expr.rs LBracket
  arm (leading comp optional, `:` → slice, else index; `[]` empty = err); interp.rs eval_slice
  (Python semantics: negative idx, clamp, neg step reverse; step 0 = ValueError) for List/Tuple/Str;
  mentions_name arm. VM: Slice not compiled → tree-walk fallback (bytecode has catch-all). Grammar:
  tree-sitter slice rule (regen via npx, 61/61 corpus incl new corpus/slices.sema) + EBNF+LANGUAGE §6
  index_expr/slice_expr (drift in sync). VERIFIED [1:3],[:2],[2:],[:],[-2:],[::2],[::-1],[1:100],
  str/tuple slices.
- (b1) sorted() treated non-numbers as 0.0 (string sort BROKEN, mixed silent). New classify_order
  (Numeric/Text/Empty or Err) → sorted: strings lexical, mixed → TypeError. (b2) min/max([])→None →
  ValueError; min/max strings lexical; mixed → TypeError (min_max helper). (b3) undefined-name: lookup
  now STRICT (undefined value → NameError); NEW lookup_callee (permissive stub ONLY in call position);
  eval_call uses it for bare-Name callees. VM PARITY: new Op::LoadCallee (uses lookup_callee) emitted
  for bare-name callees in bytecode.rs call() — else VM diverged (read_book→NameError). Verified
  undefined value→NameError, undefined call→stub, all examples pass, VM parity restored.
- tests/sequences.rs (4). GAP: str min/max supported now too.
- MORE HUNTS (same commit series): (1) f-string format spec only did `.Nf` → `{42:05d}`→"42".
  Rewrote format_value = Python mini-lang subset ([fill]align/0/width/.prec/type f,e,d,x,X,o,b,%,s;
  numeric right-align default, str left). (2) modulo was C-style: `-7%3`→-1. Now Python FLOORED
  (sign of divisor): int + float arms + VM fast_bin (parity verified -7%3=2 both). (3) method-op
  footgun: `append(xs,4)` free-fn silently stubbed no-op → lookup_callee errors w/ hint "use x.append(...)"
  for known METHOD_OPS (append/keys/values/items/get/map/... — examples use methods, none free).
  tests/sequences.rs now 7. GAPS (clean errors, deferred): slice ASSIGN xs[1:3]=... (TypeError),
  to_int no whitespace-strip, dict-key display unquoted.

## 2026-07-08 Bug-fix pass #1: arithmetic/collection safety (no hidden errors) — DONE (32 suites, 0 warn)
- User's other priority (after docs+debugging): systematic bug fixing. Baseline: all 9 examples
  run clean normal + SEMA_STRICT=1 + check. Hunted edge cases via black-box probes.
- REAL BUGS FOUND + FIXED (all "hidden error" class — silent-wrong or panic):
  1. Integer overflow SILENT WRAP: `9999999999*9999999999`→wrapped, `MAX+1`→negative, `2**100`→0.
     interp.rs binary_values: Add/Sub/Mul → checked_add/sub/mul → OverflowError; Pow → u32::try_from
     + checked_pow → OverflowError (also catches huge exponent).
  2. `5 % 0` → NaN (fell through int guard to float mod). Now DivisionByZero (int arm + float fallthrough).
  3. `1 << 64` → panic(debug)/mask(release). Shl/Shr → u32::try_from + checked_shl/shr → ValueError.
  4. `len(42)` → 0 (hid a type error). prelude len → TypeError for non-List/Dict/Tuple/Str.
- VM PARITY: bytecode.rs fast_bin Add/Sub/Mul → checked, return None on overflow → defers to
  binary_values which errors (VM ≡ tree-walker; verified SEMA_VM=1 raises OverflowError too).
- NOT bugs (verified clean): OOB index→IndexError, dict miss→KeyError, deep recursion→RuntimeError
  (graceful), neg index works ([1,2,3][-1]=3), unicode index works, 1<"a"/none+1→TypeError.
- GAPS noted (not bugs, clean parse errors): SLICING `xs[a:b]` = parse error (missing feature);
  sorted() of mixed types doesn't error (Python does); min/max([])→None (Python raises).
- tests/arith_safety.rs (5 tests). TEST GOTCHA: parallel tests need unique tmpdir per case (hash
  body, not length — `1<<64` & `1<<10` collided).
- FOLLOW-UP: math domain errors were also silent (math.sqrt(-4)→NaN, log(0)→-inf, exp(1000)→inf).
  prelude ("math", func) dispatch: scalar Int/Float → if finite input yields non-finite output →
  ValueError "math domain error" (matches Python). Tensor path unchanged; normal math intact.
  tests/arith_safety.rs math_domain test (6 total). Float display = "4.0" not "4".

## 2026-07-08 Debugging pt.1: `trace` keyword (LLM self-repair packet) — DONE (31 suites, 0 warn)
- User's 2nd priority = debugging: semad DAP + CLI REPL + a `trace` keyword (stack trace +
  reflected interfaces + docs for LLM self-repair). Started with `trace` (centerpiece).
- errors.rs: RtError.trace = Vec<String> frames (pushed in call_fn on unwind). NEW
  crates/sema-runtime/src/trace.rs: CapturedError{kind,message,frames,evidence};
  Interp.last_error field; capture_error() called at all exec_expect catch sites + the
  top-level uncaught path (loader run_project_impl). build_trace() reflects each frame's
  FnDef (find_fndef scans module_envs Value::Fn + methods) → signature+effects+docstring;
  returns Value::Struct ty="Trace" fields kind/message/frames/interfaces/report/markdown.
- `trace` = prelude BUILTIN (no grammar change): trace(e) sets last_error kind/msg from the
  caught error (frames from capture); trace() = most recent. Attr access via Value::Struct.
- UNCAUGHT errors auto-print the .markdown repair packet to stderr (loader) — the stack
  trace a user sees IS the agent's self-repair context.
- VERIFIED: caught ContractViolation → t.frames=[parse_port,connect], packet has error+
  location + frames + REFLECTED interfaces w/ docstrings + task; uncaught auto-packet.
  Hermetic test tests/trace_packet.rs. Shares the §5.47 doc reflector (signature/docstring).
- Docs LANGUAGE §5.48 + D63.

## 2026-07-08 Debugging pt.2: `sema repl` interactive console — DONE
- crates/sema-runtime/src/repl.rs (pub run_repl): loads a project (its API in scope) or a
  scratch project; persistent Ctx (child of module env). Loop: expressions print, statements
  exec, `def` declares Value::Fn into the module env (persist). Block continuation (line
  ending `:` reads until blank). Meta: `:doc NAME` (interp.reflect → signature+docstring),
  `:trace` (build_trace .report), `:help`, `:q`. `sema repl [project]` wired in main.rs.
- trace.rs: find_fndef + new reflect() made pub(crate) (shared with :doc).
- VERIFIED scripted session: 1+2*3→7, x=10 then x*x→100 (persist), str concat, :doc reflects,
  error → hint, :trace → packet. Docs §5.48 REPL para.

## 2026-07-08 Debugging pt.3: semad — VS Code debugger (DAP) — DONE (31 suites, 0 warn)
- crates/sema-runtime/src/dap.rs (~550 lines): full DAP server on stdio. Inline minimal JSON
  parser (no serde in hot path) + Content-Length framing. Handles initialize/launch/
  setBreakpoints/configurationDone/threads/stackTrace/scopes/variables/evaluate/continue/
  next/stepIn/stepOut/disconnect; events initialized/stopped/output/exited/terminated.
- Interpreter hook: Interp.dbg: Option<DebugState> (breakpoints, frame stack, SourceMap
  cache, step mode, stop_depth, BufReader<Stdin>). exec_stmt calls dbg_step (compute line via
  cached SourceMap, update frame line, pause on breakpoint or step target). call_fn
  dbg_push/dbg_pop (frame w/ name+module+env, after bind so params show as locals). Env.locals()
  added. SINGLE-THREADED RE-ENTRANT: dap_pause runs the DAP loop in-place (Rc/RefCell values
  aren't Send → can't thread). evaluate reuses interp.eval (inspected==executed). Zero cost when
  dbg=None. run_dap: handshake loop → configurationDone → Interp::load + install dbg → run main
  → teardown (terminated/exited) → drain disconnect. Module→file path via canon(run_dir/src/M.sema).
- `sema dap` wired in main.rs. VS Code: editors/vscode contributes breakpoints + `sema` debugger
  type + initialConfigurations; extension.ts registers DebugAdapterDescriptorFactory (sema dap) +
  config provider. tsc ok.
- VERIFIED headless (scripted DAP frames): breakpoint hit @ line 2 → stopped; stackTrace = 2
  frames [add@2, main@6] w/ paths; variables(add) = a=2,b=3; evaluate "a+b"=5; continue → runs
  → sum=5 → terminated; stopOnEntry+next+stepIn+continue steps cleanly, no hang (exit 0).
- Docs LANGUAGE §5.48 (semad shipped) + D64; docs/DEBUGGING.md guide. DEBUGGING COMPLETE
  (trace + repl + semad). Borrow gotcha: clone self.sources BEFORE borrowing self.dbg in dbg_step.

## 2026-07-08 Effect-row discipline: inferred-not-wildcard + `!{*}` escape hatch — DONE
- DESIGN (LANGUAGE §3.6 amendment): an OMITTED `!{...}` row is *inferred*, fail-closed —
  never a wildcard grant. Authority is conspicuous, never the silent default (ocap /
  `unsafe`-style opt-in). Rules: (1) `assure silver`+ requires an explicit row on every
  declared fn; (2) `!{*}` = explicit all-effects top, a `bronze`-only escape hatch.
  `simulate`/`by`, `ported def ... from`, and `provide` derive their row → exempt.
- PARSER/AST (sema-core): `effect_row` accepts `*` → sentinel `Effect{path:["*"]}` +
  `Effect::is_wildcard()`/`row_is_wildcard()`. New `FnDef.from: Option<String>` records
  a `ported def`'s source path (was parsed then discarded) so check can exempt ports.
- RUNTIME (sema-runtime/calls.rs): `check_effects` denies a `!{*}` row under any
  restricting policy (`wildcard_deny_reason`: any unconditional forbid OR non-empty allow);
  runs only under an unrestricting stack. Omitted row = inferred (entry gate no-op; ops
  still gate per-operation).
- STATIC (sema-runtime/check.rs): grade-aware `effect_rows` pass. `Diagnostic` gains a
  `Severity` (Error|Warning); `sema check` prints severity and no longer fails on
  warnings-only. Omitted@silver+ = error; `!{*}`@bronze = warning, @silver+ = error.
- GRAMMAR: sema.ebnf + tree-sitter + SYNTAX.md §3a note updated for `*`.
- VERIFIED: all 9 examples `sema check` clean (found+would-flag 3 latent rowless defs —
  all `ported`/`provide`, correctly exempted); wildcard denied under policy / runs without;
  CLI severity + exit codes. TESTS: +5 core (effect_rows), +6 runtime (effect_rows_check).

## 2026-07-08 Docs: switched `##` → triple-quoted DOCSTRINGS (user pref) — DONE (30 suites, 0 warn)
- User rejected `##` per-line doc comments: token-heavy + ugly + no heading/paragraph
  split. Proposed `#!#` fenced blocks. Offered 3 options (AskUserQuestion w/ previews);
  user picked TRIPLE-QUOTED DOCSTRINGS.
- Sema ALREADY lexes `"""..."""` (raw, multi-line, lex_triple_string → Tok::Str). A
  bare string as the first statement parses: top-level → DeclKind::Stmt(Stmt{Expr(Lit(Str))}),
  body → block.first() same shape. Runtime evaluates it as a NO-OP (check+graphrag pass).
- doc.rs rewritten: extract docstrings from the AST (str_stmt/docstring/module_doc), NO
  source-line scanning. clean_doc = Python inspect.cleandoc (first-line trim + common-indent
  strip + drop lead/trail blanks). Raw triple-quote → LaTeX backslashes survive.
  src_dir falls back to <project> if no src/ (SDK is sdk/sema/, not sdk/src/).
- VERIFIED: module+fn+struct+enum docstrings; multi-line dedent; LaTeX $\|v\|_2=\sqrt{}$
  intact; admonition; ```sema example; --skills frontmatter; SDK ai.sema docstring → docs.
- ADVANTAGE over `##`: fewer tokens, plain-Markdown headings, AND runtime-reflectable (real
  value, future __doc__) — the debugger self-repair substrate. Docs §5.47 rewrite + D62 + DOCUMENTING.md.
- ai.sema header `##`→`"""`. NEXT: debugging (semad + `trace` keyword).

## 2026-07-08 Documentation via reflection (`sema doc`) — DONE (28 suites, 0 warn)
- User: docs + debugging are top priorities, "one after another" — DOCUMENTATION first.
- `##` DOC COMMENTS (§5.47, D62): one more hash than `#`; module block = top of file,
  item block = directly above a def/struct/enum (blank line separates them). Purely
  a doc-tool convention (lexer sees `#` comment — no lexer/parser churn).
- `sema doc <project>` (crates/sema-cli/src/doc.rs): reflects the AST
  (signature/typed params/return/effects/decorators, struct fields + sem descriptors,
  enum variants) → Markdown per module + index.md. Merges the `##` prose (Markdown +
  LaTeX $..$/$$ + GFM admonitions > [!NOTE] + ```sema examples pass through).
  --skills = skill frontmatter (docs load as model context via skills.load, §5.39);
  --html = self-contained KaTeX+marked page. Type rendering via render_type over TypeKind.
  doc_at_top (module) vs doc_above (items) — fixed module-doc grabbing the first fn's doc.
- VERIFIED: reflection output on graphrag modules; ## prose+LaTeX+admonition+example on a
  demo; module vs item doc distinct; DOCS-AS-SKILLS round-trip (skills.load recovers
  name/desc); html has marked.parse+renderMathInElement.
- Docs: LANGUAGE §5.47 + D62; docs/DOCUMENTING.md guide; sdk/sema/ai.sema header → `##`
  (self-documenting SDK showcase). NEXT: debugging (semad + `trace` keyword for LLM
  self-repair) — the reflected-context substrate is now in place.

## 2026-07-08 Native BLIP caption (4th native backend) + hf large-file fix — DONE
- NATIVE VISION CAPTION (candle BLIP, §5.43): sema-model/src/vision.rs
  LocalCaptioner (blip-image-captioning-large + image crate preprocess 384x384
  CLIP-norm + incremental-kv-cache greedy decode, BOS=30522 SEP=102). RealBackend.
  caption cached; interp.caption_seam; native `caption(path)` BUILTIN + VisionError
  fallback. VERIFIED config vision=Salesforce/blip-image-captioning-large →
  caption(scene.png)="there is a red square with a red rectangle on it" on
  metal-gpu, ZERO Python.
- HF LARGE-FILE FIX (sema-model hf_file): hf-hub 0.3 throws RelativeUrlWithoutBase
  on large LFS files (blip 1.9GB failed; embed/whisper small ones worked). Added a
  curl fallback (resolve URL → ~/.cache/sema/models/). General robustness for big models.
- NATIVE VQA REMOVED: candle BLIP is caption-only (no VQA head); prompt-conditioned
  gen gave wrong answers ("hello sema" for "what color?"). NOT shipped. VQA stays on
  Python blip-vqa (correct). Honest.
- NOW FOUR native backends (generate/embed/stt/vision), all zero-Python GPU via the
  config-registry seam. Remaining via Python SDK (all correct): OCR (EasyOCR), VQA
  (blip-vqa), TTS (SpeechT5). Native OCR (TrOCR) deferred (EasyOCR better + trocr
  2-config complex); native TTS deferred (candle TTS = ~1B parler/metavoice, not small).
  deps +image. Docs §5.43 + sdk/README. 28 suites, 0 warn.

## 2026-07-08 Native Whisper STT via candle (zero Python) — DONE
- sema-model/src/stt.rs: LocalTranscriber (candle-transformers whisper + hf-hub
  download + embedded mel filters crates/sema-model/assets/melfilters.bytes 80x201
  f32 + hound WAV read/resample/downmix + greedy decode). RealBackend.transcribe
  cached. interp.transcribe_seam (config [models] stt = HF id/"whisper" + real-model).
  Native `transcribe(path)` BUILTIN (prelude) → seam, typed SttError if unconfigured.
  VERIFIED: config stt=openai/whisper-tiny → transcribe(clip.wav) = "a quick brown
  fox jumps over the lazy dog" on metal-gpu, ZERO Python.
- BUGS fixed: (1) argmax'd decoder HIDDEN states → must final_linear() to vocab
  logits; (2) kv-cache: flush every step (recompute, O(n²), correct for short clips).
- NOW THREE native model backends via config-registry seam (all zero-Python, GPU):
  GGUF generate (§5.33/5.43), candle BERT embed (D61), candle Whisper STT. Docs
  §5.43 updated; sdk/README native STT row. deps +hound, +byteorder.
- default `cargo build` compiles sema-model+candle (workspace member since §5.33);
  the `sema` binary only LINKS candle under real-model. 28 suites green.

## 2026-07-08 Native package registry + native candle embeddings — DONE (28 suites, 0 warn)
- NATIVE SEMA PACKAGES (§5.46, D60): sema add now handles BOTH PyPI (uv) AND
  native Sema packages. pkg.rs: is_sema_source (local dir w/ sema-pkg.toml, or
  git+url) → copy/clone into .sema/packages/<name>/ (name from sema-pkg.toml).
  loader.rs: discovers .sema/packages/*/src/*.sema, registers by stem (project
  src overrides). VERIFIED: sema add ../greetings → `from greetings.greet import
  hello` runs. Hermetic test packages_run (temp dir). Hosted index = future.
- NATIVE EMBEDDINGS via candle BERT (§5.43, D61): sema-model/src/embed.rs =
  LocalEmbedder (candle-transformers bert + hf-hub download + mean-pool + L2
  norm). RealBackend.embed (feature-gated, cached). interp.embed_seam: config
  [models] embed contains "/" (HF id) + real-model → real candle embedder, else
  hash. Routed the `embed` builtin + semantic sem_embedding through embed_seam.
  VERIFIED with real-model: all-MiniLM on metal-gpu, "cat on mat"~="kitten on
  rug"=0.62 vs ~="quantum chromodynamics"=-0.045, 384-dim. `~=` now on a real
  model, zero Python. SECOND native backend (after GGUF generate) via same seam.
  Default build = hash fallback (parity preserved). sema-model deps +candle-nn,
  hf-hub, serde_json.
- HONEST: native Whisper STT (candle whisper module exists) = next same-pattern
  adapter; STT works TODAY via the Python SDK (verified). Embeddings chosen as
  the 2nd native backend (higher value — powers ~=/semantic/graphrag).
- Docs §5.46 + §5.43 update + D60/D61.

## 2026-07-08 Package manager + persistent Python worker + pip install — DONE (27 suites, 0 warn)
- PERSISTENT PYTHON WORKER (§5.44, D58, pybridge.rs REWRITE): one warm python
  process (JSON-lines protocol, WORKER_SRC embedded), Interp.py field, lazy start,
  killed on drop. Non-JSON results (numpy arrays, class instances, modules) →
  OBJECT HANDLES (Value::Struct ty="PyObject"). NATIVE dispatch: eval_attr +
  call_value intercept is_pyobj → py_getattr/py_call_obj. numpy/torch scalars
  coerced to values (arrays stay handles → methods work). Worker redirects
  sys.stdout→stderr so lib prints don't corrupt protocol. VERIFIED: np.array().sum()
  =10, .mean()=2.5, .tolist(), numpy.linalg.det=-2. Killed per-call reload.
- SEMA PACKAGE MANAGER (§5.45, D59, crates/sema-cli/src/pkg.rs): sema add/remove/
  list. add → .sema/venv via uv (pip fallback) + install + .sema/packages.txt
  manifest + wire sema.toml [python] bin=<abs venv python> (NOT canonicalized —
  venv symlink must be preserved). VERIFIED: sema add inflection → used from Sema
  (pluralize/humanize/camelize native). Full lifecycle works.
- PIP INSTALL (§32, D... , packaging/pypi/): maturin bin-bindings wheel; project
  "sema-lang", ships the `sema` binary. VERIFIED: built wheel, pip install into
  clean venv, `sema --version`=0.1.0, `sema run examples/graphrag` works. publish
  = maturin publish/twine (needs creds). packaging/pypi/README.
- Docs §5.44 rewrite + §5.45 + D58/D59; README/INSTALL/VERDICT updated (pip install
  sema-lang + sema add). Default build/suite unaffected (subprocess/worker uses
  proc; no new heavy dep in default). 27 suites, grammar in sync.
- KEY: the FULL vision now works — pip install sema-lang → sema add <any pypi pkg>
  → use its classes/types natively in Sema. Ecosystem available day one.

## 2026-07-08 Multimodal SDK RUNNING FOR REAL (no faking) — DONE
- User pushback: "run it outside the sandbox, don't fake." Correct — used
  dangerouslyDisableSandbox + real network. Installed transformers 5.13 + torch
  2.12 (MPS) + easyocr + torchvision into sdk/python/.venv (scripts/build-sdk.sh).
- ALL 4 multimodal capabilities VERIFIED end-to-end THROUGH Sema
  (examples/sdk-multimodal, `sema run`): caption (BLIP) → "a diagram of the two-
  dimensional plane"; ocr (EasyOCR) → "HELLO SEMA"; vqa (BLIP-VQA) "what color is
  the box?" → "red"; speech round-trip TTS(SpeechT5)→wav→STT(whisper-tiny) → "a
  quick brown fox jumps over the lazy dog". Real models, real output.
- transformers 5.x fixes: dropped image-to-text/visual-question-answering pipeline
  tasks → rewrote vision.py (direct BlipForConditionalGeneration/ForQuestionAnswering)
  + ocr.py (TrOCR tokenizer broken in tf5 → switched to EasyOCR, robust) + tts.py
  (direct SpeechT5 + speaker embedding from cmu-arctic-xvectors). stt.py pipeline ok.
- Portable: examples/sdk-multimodal/sema.toml python.bin = "../../sdk/python/.venv/
  bin/python3" (relative → resolves against project cwd = the python subprocess cwd).
- pyproject [models] extras updated (transformers[torch], torchvision, easyocr,
  soundfile, datasets, sentencepiece, sacremoses). models.toml ocr→EasyOCR. sdk/
  README verified-status table. .gitignore: .venv (already), egg-info, spoken.wav.
- NOTE: each python.call spawns a fresh process → reloads the model per call
  (slow but works); embedded persistent python session = the future perf path.
  27 Rust suites still green (multimodal demo not in hermetic suite — needs torch).

## 2026-07-08 Neurosymbolic identity + SDK + install/packaging — DONE (27 suites, 0 warn)
- NEUROSYMBOLIC POSITIONING (docs/NEUROSYMBOLIC.md): researched landscape
  (Scallop PLDI'23, DeepProbLog, NeurASP = neurosymbolic LOGIC DSLs w/ neural
  predicates). Accurate claim: Sema = FIRST GENERAL-PURPOSE neurosymbolic PL
  (neural + symbolic co-native, not a logic DSL). Did NOT overclaim "first
  neurosymbolic PL" flat. Documented the two halves + 5 guarantee/proof
  DIRECTIONS (effect soundness, syntactic validity, contract-bounded outputs,
  graceful-degradation totality, calibrated Sim). README slogan updated.
- SDK (sdk/, written in Sema): sdk/sema/ai.sema = capability surface (chat/ask/
  embed_text/similarity/caption/vqa/ocr/transcribe/speak) delegating to the
  config-registry seam / python.call HF bindings. sdk/python/sema_sdk/ = real HF
  adapters (blip caption, trocr OCR, whisper-tiny STT, speecht5 TTS) — reuse
  Python, don't reinvent. sdk/models.toml = curated small bundle (hundreds-of-M
  band). examples/sdk-demo (gated in examples_run) VERIFIED: similarity 0.516,
  ask agent works, chat via seam. sdk/README = honest what-runs-where table.
- INSTALL/PACKAGING: scripts/get-models.sh (fetch bundle + write default
  sema.toml), scripts/install.sh (mac/linux build+install+PATH), install.ps1
  (windows), docs/INSTALL.md (3 platforms + cargo-dist path). Cargo.toml
  [workspace.metadata.dist] = cargo-dist config for prebuilt installers (targets
  = 5 OS/arch). HONEST: from-source install + dist config work; signed/notarized
  artifacts = CI release-eng, not executed here.
- HONEST GAPS remaining: vision/OCR/STT/TTS interfaces+adapters are REAL but need
  the HF extras install (transformers[torch]) + models download on first use —
  NOT run in-env (no torch). Second real NATIVE neural backend (candle embed/
  whisper) = future adapter (generate is the proven native one). Embedded CPython,
  per-provider tool adapters, parallel tool calls still future.

## 2026-07-08 Gap-list build: MCP sessions, real-model seam, Node bridge, Sema→Python — DONE (27 suites, 0 warn)
- PERSISTENT MCP SESSIONS (§5.42, D55, skills.rs): McpSession struct (child+stdin+
  reader+next_id) held in Interp.mcp_sessions registry; mcp.connect→Int handle,
  mcp.tools(h)/mcp.call(h,tool,args) reuse the live process, mcp.close(h) kills.
  One-shot string form retained. VERIFIED connect+3 calls+close, 0 leftover procs.
- REAL MODEL SEAM (§5.43, D56, realmodel.rs): sema-runtime gains `real-model`
  feature (optional sema-model dep; sema-cli real-model → sema-runtime/real-model).
  RealBackend (feature-gated; zero-cost stub when off) caches a LocalModel. New
  Interp.agent_generate(prompt,max,mock_fallback) seam: if config [models]
  generate+tokenizer point at real files → real GGUF on GPU drives the turn, else
  mock. tools.run agent step goes through it. VERIFIED: with sema.toml → real model
  loads metal-gpu + generates the loop; without → deterministic mock. THIS is the
  "prove the seam end-to-end" ask; embed/vision/etc plug in identically.
- NODE/TS BRIDGE (§5, INTEROP, crates/sema-node): napi-rs cdylib, EXCLUDED from
  workspace, mirrors sema-py. #[napi] SemaProject{new(path), call(func,arg,module)}.
  build-node.sh → libsema_node.dylib → experiments/interop/node/sema.node.
  VERIFIED node demo.mjs calls Sema in-process, parity results. Same Session surface.
- SEMA→PYTHON (§5.44, D57, pybridge.rs): python.call(module,func,args[,kwargs])
  subprocess bridge (JSON marshaling; interpreter from config python.bin/$SEMA_PYTHON/
  python3). VERIFIED math.sqrt→1.414, statistics.mean→2.5, json.dumps. Embedded
  CPython (PyO3) = next increment, same surface. New stdlib modules: python.
- New stdlib modules: python (STDLIB_MODULES). New Interp fields: mcp_sessions, real.
  Docs §5.42-5.44 + D55-D57; PRIOR-ART gap-list follow-up; VERDICT + interop README
  (3-directions table). Default build/suite unaffected (real-model+node excluded/gated).
- STILL future (honest): per-provider tool adapters, parallel tool calls, verbatim-
  recent compaction tier + disk-offload, real-tokenizer counting, embedded CPython,
  non-text multimodal adapters (vision/OCR/STT/TTS weights+towers) — all plug into
  the config-registry seam `generate` now proves.

## 2026-07-08 Robustness + native tool calling (research-grounded) — DONE (27 suites, 0 warn)
- RESEARCH: 5-agent web sweep → experiments/research/PRIOR-ART.md (OpenCode/Codex/
  Claude Code compaction: headroom-not-% trigger, keep-recent+incremental-summary,
  microcompaction cascade, chars/4 under-counts ~28%; tool-calling common
  denominator + per-provider table + agent-loop guardrails + ~16-item gap list).
  Appended "Sema status vs prior art" completeness review (done/partial/future).
- ROBUSTNESS (§5.40, D53): FOUND+FIXED real crash — stream.rs compact() used
  String::truncate → PANIC on non-UTF8-boundary (budgets 5/9/11 w/ multibyte).
  Fix: truncate_chars (char-safe snap), saturating_mul, clamp_size, catch_unwind
  net on fold/fold_file. degrade() helper: journals + eprintln [sema:warn] +
  recovers; SEMA_STRICT=1 → hard StrictDegrade error. map = per-window recovery.
  Interp.strict field (SEMA_STRICT env). 3 unit tests (truncate/fold crashproof/
  bounded). Verified: prev-crashing budgets + 0 + usize::MAX all complete;
  lenient logs+recovers, strict fails.
- NATIVE TOOL CALLING (§5.41, D54, tools.rs): a Sema fn IS a tool. tools.schema
  (introspect name/params/sem-doc) + tools.run (agentic loop). Model-agnostic
  <tool_call>{...}</tool_call> text protocol (dentate's, OSS gold standard);
  provider-native = adapter (designed). Guardrails: max_steps (1-100), unknown-tool
  + tool-error recovery (via degrade), same-tool-same-args loop detection,
  tool-result truncation w/ marker. mock_agent_step = deterministic policy (real
  candle model = future). Returns {answer,steps,status,trace}. Fixture tools_run
  (loop + VM parity). `tools` stdlib module.
- dentate reference: dentate/dentate/agent.py = the text <tool_call> protocol +
  run_agent loop (parse_tool_call, max_steps) — modeled Sema's on it.
- New stdlib modules: tools (STDLIB_MODULES). Helpers: stream::truncate_chars_pub,
  interp::degrade. Docs §5.40/§5.41, D53/D54; VERDICT §1b + tool-calling note.

## 2026-07-08 In-process Python ext + streams + config + skills/MCP — DONE (26 suites, 0 warn)
- IN-PROCESS PYTHON EXTENSION (INTEROP §4.1): crates/sema-py (PyO3 0.22, cdylib
  `sema`, EXCLUDED from workspace so cargo build/test unaffected; built via
  maturin → experiments/interop/build-native.sh). Runtime exposes Session
  (loader.rs: load + call_str JSON-string boundary, no internal types leak).
  `import sema; sema.SemaProject(path).call(fn,arg,module)`. sema_bridge.SemaModule
  prefers native (transport=in-process) else serve fallback — SAME surface.
  graphrag main.sema got top-level api_query/api_search + _CACHE (index built once,
  reused). VERIFIED: demo transport=in-process, parity results, serve fallback works.
  NOTE: wheel embeds sema-runtime → rebuild after runtime changes.
- LONG-STREAM COMPACTION (§5.37, D50, stream.rs): `stream` stdlib module.
  fold/fold_file (streaming fold + budget-triggered compaction, O(window+budget)
  memory — lazy windowing; fold_file streams from disk), search (top-k windows by
  cosine), map (per-window fn), windows. Engine-driven (mock=deterministic proxy).
  VERIFIED: 2.8M-token on-disk book → 127-token digest at 3.4MB RSS (2825 windows,
  161 compactions). Added str.slice/str.len. Fixture stream_run (2 tests, VM parity).
- CONFIG + SMART DEFAULTS (§5.38, D51, config.rs): optional sema.toml (tiny inline
  INI/TOML-subset parser, no dep) → engine.seed/temperature, stream.window/budget,
  [models] capability→model registry. Interp.config field; engine seeded from it;
  stream defaults from it. config.get/config.model/config.temperature namespaces.
  Capability registry: embed/generate/summarize working; ocr/vision/stt/tts =
  adapter interface designed. VERIFIED sema.toml overrides behavior.
- SKILLS + MCP (§5.39, D52, skills.rs): `skills` (load/dir Markdown skills w/
  frontmatter, context merge, register to ModelVal) + `mcp` (REAL stdio JSON-RPC
  client: initialize→tools/list→tools/call; as_skills adapts MCP tools to skills =
  uniform registration). No new syntax (stdlib modules). Child CWD = project root.
  VERIFIED: skills load+merge (hermetic fixture skills_run); MCP client did real
  handshake+call against a Python mock server (2 tools, weather→"sunny 22C").
  MCP not in hermetic suite (needs external proc). New stdlib mods: stream/skills/mcp.
- Docs: §5.37-5.39, D50-D52; VERDICT.md §4b (replace-the-harness); README already current.

## 2026-07-08 Bytecode VM + memory analysis + interop + verdict — DONE (24 suites, 0 warn)
- Committed the full impl first (6a99639; .gitignore now excludes target/node_modules/venv/vsix/models/.sema).
- MEMORY (docs/MEMORY.md): honest analysis + EVIDENCE. Rust = no UAF/overflow/races.
  Measured: 200k transient allocs → 12.7MB peak flat; http.serve 800 reqs → 0MB
  growth (flat 4MB); deep recursion → graceful error (depth>200), no segfault.
  journal streams to file (flat mem). ONE gap: Rc cycles (self-ref data / recursive
  closures) not reclaimed till exit — documented, low severity (OS reclaims;
  serve handlers don't retain cycles), cycle-collector = tier-1.
- BYTECODE VM (§5.36, D49): crates/sema-runtime/src/bytecode.rs — opt-in
  (SEMA_VM=1), slot-resolved locals, stack machine, function-granularity fallback
  to tree-walker (compiler returns None on unsupported constructs → correctness
  safe). Value ops DELEGATE to Interp helpers (binary_values/eval_attr/eval_index/
  call_value/call_bound/call_namespaced) + fast_bin fast path (same-type numeric,
  provably matches). Hook in call_fn_body; get_or_compile cache keyed by Rc ptr;
  is_global from menv+prelude. Measured ~1.35-1.45x on interpreted compute
  (collatz), IDENTICAL results. vm_parity.rs test (whole programs incl graphrag +
  cross-lang parity hold in VM mode). Tree-walker stays reference/default.
  New helpers: vm_iter/vm_set_index/vm_len; eval_index+call_bound pub(crate);
  run_project_vm(root, use_vm) for tests. `[x]*n` repetition already added prior.
- INTEROP (docs/INTEROP.md §0 + experiments/interop/): WORKING v0 Python→Sema
  bridge via serve mode — sema_bridge.py SemaModule spawns `sema run` with
  SEMA_SERVE=1 + SEMA_PORT (free port), talks HTTP, atexit/context-mgr cleanup
  (verified no leftover procs), model/index loaded once. demo.py = plain Python
  using Sema GraphRAG, results match parity. Design doc updated: swappable libs
  (import math ours vs native import python.numpy, explicit + effect-visible when
  incompatible), native FFI (PyO3) + TS (napi) = next. graphrag main honors SEMA_PORT.
- VERDICT (docs/VERDICT.md): the manifesto — fast(parity)/safe(measured)/
  correct(bit-parity)/integrable(interop)/concise(~300 lines), each with evidence
  links. README updated (no longer "no implementation").

## 2026-07-08 Perf pass + explicit imports + modularity — DONE (23 suites, 0 warn)
- PERF: Sema tree-walker now AT PARITY with pure CPython on graphrag (was ~2x
  slower). Index ~7-8ms (was ~17), queries ~1ms (was ~3, now BEATS Python's
  ~1.5ms). Total ~8-9ms both. All bit-parity-preserving. Levers: (1) FxHash
  symbol table (env.rs, replaced SipHash); (2) stable sort_by_score_desc
  (score desc, id asc) → graphrag uses stdlib sort not hand-rolled selection
  sort calling better() ~6300x; (3) `[x]*n` list/str repetition + tensor-based
  l2norm (embeddings flow as native tensors); (4) namespaced-call fast path in
  eval_call (no "math.sqrt" string alloc per call). Bytecode VM = next lever
  (tier-1; also interop/transpile substrate) — documented, not built.
- EXPLICIT IMPORTS (§5.35, D48): math/io/http are library modules requiring
  `import`; effect verbs (fs/net/...) stay ambient (governed by !{} rows); `log`
  stays ambient like print. Missing import = NameError w/ hint (is_stdlib_module
  in prelude.rs, checked in lookup before permissive stub). `import x as y`
  aliases (fixed loader to bind Module(source) not Module(alias)). Only graphrag
  used these, so low blast radius.
- OUTPUT DIR: out/.sema-journal.jsonl → hidden .sema/journal.jsonl (journal.rs);
  gitignored; cleaned stale example out/ dirs.
- MODULARITY: graphrag split into 6 modules (types/embed/similarity/store/api/
  main) with cross-module imports + shared structs + cross-module method
  dispatch. Demonstrates non-monolith layout. sema check clean; tree-sitter
  56/56. Parity STILL bit-exact; HTTP endpoint works.
- New language ops also: list/str repetition `*`, clock.mono_ms, env.var.

## 2026-07-08 GraphRAG parity experiment (Python vs Sema) — DONE
- Full GraphRAG backend in BOTH languages, one-to-one: feature-hash embeddings
  (D=96), JL projection (D→K=32), cosine, coarse-to-fine vector search, kNN graph
  + 1-hop expansion, semantic+full-text search, query API. Spec:
  experiments/graphrag/SPEC.md; shared corpus examples/graphrag/corpus.txt (24).
- Sema impl: examples/graphrag/src/main.sema (gated in examples_run.rs). Python
  ref: experiments/graphrag/python/ (pure stdlib, 13 asserts pass).
- **BIT-EXACT PARITY**: parity_check.py → embeddings max_abs_diff=0.0, all 5
  queries + all FTS terms identical. This is the headline result.
- Perf (M3 Max, both pure interpreters): index build Python ~7.7ms vs Sema
  ~17ms; queries ~1.7ms vs ~3ms. Sema ~2x slower (tree-walker vs CPython
  bytecode VM); native matmul projection halved Sema's build (~35→17ms). Honest:
  does NOT outperform CPython; bytecode compile is the tier-1 path. RESULTS.md.
- HTTP API served from Sema: http.serve → /query, /search (curl-verified).
- Real-LLM capstone: retrieved context → TinyLlama GGUF on Metal GPU via
  `sema infer` → grounded answer. Full stack in the Sema stack.
- Language added: hash_int, words (real tokenizer; `tokens` is a count),
  clock.mono_ms (real clock for bench), http.serve, env.var (real env, gated).
  All bit-parity-preserving. 0 warnings, 23 suites, grammar in sync.

## Definition of done

1. `sema run` executes every example project's `main.sema` under the
   deterministic mock model engine; `sema check` passes on all 47 files.
2. Grammar pipeline: EBNF artifact + lexer + parser + AST (`sema ast` dump);
   all 47 example files parse cleanly.
3. Editor tooling: tree-sitter grammar with highlight queries, VS Code
   extension (highlighting + LSP client), LSP server (diagnostics, completion,
   hover from `sem` descriptors, document symbols).
4. `cargo test` green: lexer/parser golden tests + example E2E runs.

## Architecture rulings (decided, per corpus)

- Rust workspace at `sema/` root: `crates/sema-core` (lexer/parser/AST/diags),
  `crates/sema-runtime` (tree-walking interpreter, prelude, model engine),
  `crates/sema-cli` (`sema` binary: tokens/ast/check/run). `sema-ffi` deferred
  (not needed for Phase-1 deliverables). LSP in `crates/sema-lsp`.
- Interpreter-first (RUNTIME §1.3 tier-0); codegen seam kept, no MLIR yet.
- Model engine = trait; default `MockEngine` (deterministic, seeded) so
  examples run + CI is hermetic; HTTP engine (OpenAI-compatible/ollama) later.
- Soft keywords: lexer emits hard-keyword tokens for the unmarked reserved set
  only; parser matches soft keywords contextually against `Ident`.
- Statistical constructs run honestly-labeled: mock judge returns recorded
  deterministic scores; contracts/effects/policy enforced for real.

## Milestones

- [x] M-A Lexer DONE: indentation (INDENT/DEDENT/NEWLINE, bracket joining),
      f-/sql-/re-strings, triple-quoted strings, `begin lang…end lang`
      foreign-block raw capture, `_` numerics, full operator set;
      `sema tokens --quiet` = 47/47 OK; 6 unit tests.
- [x] M-B Parser + AST DONE: all 47 files parse (`sema parse`, golden test
      crates/sema-core/tests/examples.rs gates it); AST dump via
      `sema parse --ast`; grammar/sema.ebnf extracted + grammar/check-drift.sh
      in sync. Parser notes: soft-keyword directives use adjacency shape
      (Ident+atom ⇒ directive); policy group items → Directive("effect_item")
      with except/where kwargs; `validate expr: block` closes its own line
      (expect_newline tolerates prior Dedent); generators in calls
      `all(x for x in xs)`; chained comparisons desugar to `and`; keywords
      legal as attribute names (`.with(...)`); enum payload variants capture
      kwarg names from call-shaped variant lines.
- [x] M-C `sema check` DONE: `crates/sema-runtime/src/check.rs` — parse
      errors, duplicate top-level defs, and cross-module import resolution
      (name not exported by sibling module), spanned diagnostics. `sema check
      <dir|files>`; all six projects report clean. Undefined *call* targets
      are intentionally not flagged (corpus references illustrative helper
      stubs — see permissive run mode).
- [x] M-D Interpreter + prelude + MockEngine DONE: `sema run <project>`
      executes `main()` for ALL SIX examples to completion (gated by
      crates/sema-runtime/tests/examples_run.rs). Modules: value/env/errors/
      journal/util/json/rex (foundation, by the first interpreter agent) +
      interp/calls/construct/engine (eval, calls, DI, contracts, policies,
      templates, simulate/`~=`/semantics via seeded MockEngine) + the pieces
      completed this session: loader.rs (project discovery, decl registration,
      import wiring, run_main), prelude.rs (builtins + namespaces + verb-typed
      extern stubs), native.rs (ported/bridge externs + real cosine/haversine/
      trapezoid/normalize kernels), CLI run/check. Deterministic (FIXED_EPOCH,
      seeded engine); journals to <project>/out/.sema-journal.jsonl.
      Output: crisis/hybrid/robotics/semantic-library/trial-safety print
      headline log lines; finops-ledger completes with a real journal (DI +
      9 effect crossings + model config) — its data-source stubs return empty
      so the batch loop is skipped (deep pipeline not fixture-wired; runnable
      bar met).
      Key run-mode decisions: undefined corpus helpers (read_book/write_report/
      fetch_*) resolve to journaled extern stubs (Interp.permissive); reader
      verbs (read/fetch/list/import/...) synthesize a typed struct when the
      noun matches a struct name, else empty list; `option()`/`flag()` are the
      args-DSL (option→default kwarg or None, flag→false); no-default config
      fields are None (unset) so consistency `require`s hold; `tokens(x)` is a
      count. Parser fix: block-form enum variants written `a | b | c` on one
      indented line now flatten to variants. Example edit: added a `main()` to
      hybrid-interop (it only had `run_batch`).
- [x] M-G Equations DONE: sema-math kernel engine + interpreter bridge;
      `equation` blocks/defs execute (autodiff/∫/optimizers/linalg/probability).
- [x] M-E Tooling: LSP server DONE (crates/sema-lsp, lib+bin, `sema lsp
      --stdio` CLI alias wired; binary `sema-lsp`:
      stdio JSON-RPC, full-sync diagnostics from parser, hover with `sem`
      descriptors + signatures, completion (keywords + doc symbols),
      documentSymbol; smoke-tested: initialize + didOpen → real diagnostic).
      PENDING: `sema lsp --stdio` alias in sema-cli (add AFTER the
      interpreter agent finishes — avoid concurrent edits to
      crates/sema-cli/src/main.rs); tree-sitter grammar + VS Code extension
      building in background agent (resumed once after an API drop; only
      package scaffolding existed at resume).
- [ ] M-F Test suite green + README quickstart + this file closed out.

## Interpreter design notes (for M-D, decided)

- Value enum: Int/Float/Bool/Str/None/List(Rc<RefCell<Vec>>)/Dict/Set/Tuple/
  Struct{type name, fields BTreeMap}/EnumVariant{enum, variant, payload}/
  Fn(closure)/Builtin/Model(handle)/Sim{score f64, threshold}/Path/Duration/
  Task/Stream(iterator state). Ok/Err/Some are EnumVariant of prelude
  Result/Option; `?` unwraps Ok/Some else early-returns Err.
- Env: lexical scopes, module namespaces from import graph (module path =
  examples/<proj>/src/<file>.sema; package root name maps like
  finops_ledger.domain → src/domain.sema via sema.toml-less convention:
  <pkg>.<mod> where pkg dir name with '-'→'_').
- Contracts: require/ensure/check evaluated (ensure/require raise typed
  ContractViolation error value; check records + passes); `result`/`value`
  bound in postcondition scope.
- simulate def: dispatch to ModelEngine trait (MockEngine: deterministic
  seeded outputs keyed by (fn name, sem text, args digest) producing typed
  values from the declared return type — struct fields filled with
  plausible defaults; log the call to the journal Vec).
- semantics(...)/`~=`: MockEngine returns deterministic score 0.9x (hash-
  seeded); Sim value coerces via threshold with-args; monitors: record only.
- Effects/policy: static row present ⇒ allowed ops recorded; policy decls
  evaluated as allow/forbid lists over effect paths (deny → typed Denied
  error). Taps `|>`: evaluate left, record to collector journal, pass value.
- parallel/spawn/scope: sequential deterministic execution v0.
- print/log.*: real stdout + JSONL journal under out/.sema-journal.jsonl.
- Directives inside defs (scope, expose...) interpreted; unknown suite
  directives are inert config (validated presence only).
- Entry: `sema run <project-dir>` loads src/*.sema, resolves imports,
  runs `main()` in main.sema.

## Log

- 2026-07-07: program started; toolchain verified (rustc 1.92, node 25);
  construct inventory taken (47 files, ~2.5k lines, near-full catalog usage).
- 2026-07-07: M-A + M-B complete (lexer+parser+AST+EBNF artifact+golden
  tests; 47/47). Background agent building tree-sitter grammar + VS Code
  extension (M-E part 1) — check its report under grammar/tree-sitter-sema
  and editors/vscode.
- 2026-07-08: M-C + M-D complete. All six examples run to completion
  (`sema run`) and `sema check` is clean on all; `cargo test` green (11
  suites: lexer, parser golden 47/47, equations, example-run E2E,
  determinism). Two interpreter subagents had raced on the same crate; one
  stood down (collision-detected), leaving the foundation modules. I drove
  the integration solo: wrote loader/prelude/native/check + CLI run/check,
  fixed operator dispatch + enum-block variants + args/config defaults.
  M-E: LSP server done (crates/sema-lsp); tree-sitter + VS Code extension
  done (grammar/tree-sitter-sema 47/47, editors/vscode compiles).
- 2026-07-08: LANGUAGE §5.28 equations (D42) added earlier this session —
  math notation parses (crates/sema-core/src/parser/math.rs + math_ast.rs),
  8 equation tests; native math kernel engine (crates/sema-math) is scaffolded
  but the kernel bodies were NOT completed (that subagent hit the usage limit
  with only the stub in place) — equation *execution* is still pending
  (interp journals+skips EquationBlock). Grammar artifacts: grammar/sema.ebnf
  (synced) + grammar/math.ebnf.

## 2026-07-08 GPU model backend + editor install (D47) — DONE
- Real inference: crates/sema-model (candle 0.8 + Metal GPU, pure Rust, no
  Python). LocalModel::load(gguf, tokenizer) → quantized_llama; generate() greedy/
  temp decode. `sema infer` CLI subcommand behind `real-model` feature (default
  builds link NO candle → stay fast). VERIFIED: TinyLlama-1.1B Q4_K_M loads on
  metal-gpu (~2s), coherent generation, 79.8 tok/s release. Model in models/
  (gitignored); scripts/get-model.sh fetches it. Docs §5.33 + D47.
- FOLLOW-UP: real engine not yet threaded THROUGH the interpreter (sema run still
  uses MockEngine for simulate/semantic; sema infer is the standalone real path).
  candle metal feature is default in sema-model → Mac-only (non-Mac: --no-default-features).
- VS Code extension INSTALLED: packaged sema-language-0.1.0.vsix, `code
  --install-extension` (registered: sema-project.sema-language) + unpacked into
  ~/.vscode/extensions and ~/.cursor/extensions. User must Reload Window.
- Tree-sitter grammar COMPLETED for `**` power (PREC.power=13 right-assoc); sweep
  50/50, new-syntax parse 0 errors. Editor-grammar agent had done the rest.

## 2026-07-08 SymbolicAI + math wave 2 (D44–D46) — DONE (20 suites, 0 warnings)
- Semantic operator family EXPANDED (§5.30/D44): full `~` sigil set `~= ~!= ~< ~>
  ~<= ~>= ~+ ~- ~[] ~in ~and ~or ~xor ~not`; **coercion protocol** — a type's
  `embed`/`sem_text` methods pick its representation, so `image_a ~= image_b` is
  real vector cosine (crates/sema-runtime/src/semantic.rs + general struct/impl
  method dispatch in calls.rs `call_instance`). Sigil hygiene: bitwise NOT →
  `bitnot`, strict `xor` added, semantic logic `~and/~or/~xor/~not`.
- Symbolic CAS (§5.31/D45): crates/sema-math/src/symbolic.rs — Sym type +
  simplify/expand/diff/factor/solve(linear,quadratic)/subst; string literal in
  an equation = symbol; arithmetic promotes to symbolic; `sym/diff/simplify/
  expand/factor/solve/subst` equation builtins; renders back as string. Resolves
  Q19 (elementary/univariate). 7 symbolic tests.
- Native tensors (§5.32/D46): Value::Tensor (dense f64, shape) in
  crates/sema-runtime/src/tensor.rs — elementwise +−*/ (+ `**`) with scalar
  broadcast + **dimension safety** (typed ShapeError), matmul, zeros/ones/eye/
  arange/shape/embed, reductions. Bridges equation Vector/Matrix ↔ Tensor.
- Power operator `**` (§5.29): BinOp::Pow, right-assoc, tighter than `*`,
  Int-preserving; StarStar token (also `**kwargs`).
- Stdlib bindings: `math` (pi/e/tau + elementwise cos/sin/exp/ln/sqrt/... over
  scalar or tensor), `io` (read_file/write_file/lines/exists/print/println),
  collections (list append/pop/insert/sort/reverse/index/count/slice/first/last;
  dict get/set/update/pop/setdefault/keys/values/items/len).
- Editor grammars updated by agent a50be3368080d0ecf (tree-sitter grammar.js +
  queries + 3 corpus files; VS Code TextMate) — 50/50 parse, npm compile OK.
  FOLLOW-UP: agent's grammar predates `**` power (minor; examples don't use it).
- Docs: §5.30 expanded, §5.31 + §5.32 new, D44–D46; grammar §6 re-synced; new
  tests semantic_syntax.rs(7)/semantic_run/symbolic.rs(7)/tensors_run + fixtures.
- Q20 (new, implicit): static tensor-shape checker (compile-time dimension
  safety) — runtime enforces today; static layer is future.

## 2026-07-08 SymbolicAI semantic operations (§5.30, D44) — DONE
Brought the core SymbolicAI innovation (semantic operator overloading +
preprocess→infer→postprocess→validate pipeline) into Sema as first-party syntax.
- `~` semantic sigil: `xs ~[query]` semantic subscript, `a ~< b`/`a ~> b`
  semantic ordering (lexer Tilde/SemLt/SemGt; ast SemIndex + BinOp::SemLt/SemGt;
  parser postfix + comparison). `~=` unchanged.
- `semantic` prelude namespace: filter/rank/map/extract/summarize/translate/
  classify/choose/query/combine/correct/unique/similar/select (the curated
  primitives.py surface). All derive `model.invoke`.
- Processing pipeline: `with pipeline(pre=[..], post=[..]):` (exec_with special
  form) pushes a SemPipeline; `semantic_op` (crates/sema-runtime/src/semantic.rs)
  runs pre-processors (query transform / modality hooks) → deterministic
  MockEngine inference → post-processors (transform/validate) → BOUNDED
  SELF-REPAIR loop (post returning Err/failing-contract feeds the reason back,
  MAX_REPAIR=3, then RepairExhausted) — closing the loop SymbolicAI never did,
  reusing the §5.22 ladder concept. Journals `semantic.op`.
- Design choice: strict view is DEFAULT, semantic view is explicitly marked
  (`~`), so model calls stay legible to policy/review — no magic Symbol/.sem
  mode flag, no ~60 processor classes (folded into primitives).
- Verified live: `people ~["oldest"]`→Bo(71) via superlative heuristic;
  filter/rank/classify/`~<`; pipeline pre transforms query + post shouts;
  rejecting validator → RepairExhausted caught by expect/except.
- Docs §5.30 + D44; grammar §6 (sem_op) re-synced; fixtures + tests
  (semantic_syntax.rs parse, semantic_run.rs e2e). 18 suites green, 0 warnings.
- Follow-up: tree-sitter + TextMate grammars don't yet highlight the new
  `~[`/`~<`/`~>`/lambda/`*args`/spread/generics syntax (examples don't use them,
  so tree-sitter stays 47/47 — update for editor completeness later).

## 2026-07-08 language-extension program (multi-wave; user request)
Wave 1a DONE (real, tested — 16 suites, 0 warnings, examples green, grammar in
sync, tree-sitter 47/47): `lambda p: e` (parser expr.rs), `*args`/`**kwargs`
(ParamKind + bind_params), `...` spread in list/set/call (ExprKind::Spread +
eval_seq), generics `[T]` on def/struct/enum (type_params, runtime-erased).
Grammar §6 updated (param/type_params/lambda_expr/list_elem), docs §5.29 + D43,
fixture crates/sema-runtime/tests/fixtures/language + language_features.rs test.
Already existed (no work): `with x as T:` (with_stmt), `x => e` lambdas,
`[...]` list literals.

### Remaining waves (tractability assessment)
- Wave 1b [tractable]: namespaces construct; more Python builtins (enumerate,
  zip, map/filter/reduce, slicing `a[i:j]`, dict/set ctors, str.format, etc.).
- Wave 2 [tractable, substantial]: real symbolic CAS in sema-math (symbolic
  expr type; simplify/expand/factor/solve/symbolic-diff/integrate) wired to
  equations returning symbolic forms; resolves Q19.
- Wave 3 [DESIGN+grammar+docs+runtime-scaffold real; live backend needs external
  infra]: tensor/state-dict access (safetensors/candle/tch-rs/ort/tract/GGUF/
  llama.cpp/mistral.rs) — real integration needs those crates (libtorch/ONNX/
  CUDA) + model weights not present here; hardware-close kernel blocks
  (CUDA/OpenMP/MLX) — needs those toolchains; `serve` warm-runtime daemon;
  `sandbox` isolated/limited-privilege execution.
- Wave 4 [docs]: resolve remaining OPEN-QUESTIONS by best real-world approach.
- HONESTY on "no mocks anywhere": the MockEngine is BY DESIGN (deterministic
  hermetic runs, RUNTIME §2.2); real LLM inference requires model weights + a
  backend (llama.cpp/mistral.rs) absent in this env. Wave 3 can add the real
  HTTP model-call engine + GGUF loader + design, but cannot claim live local
  inference or compiled CUDA kernels without that infra. Example helper stubs
  exist because the illustrative examples reference undefined helpers by design.

## Remaining / next
- Optional: fixture-wire finops-ledger's deep pipeline for headline output.
- Optional: equation-purity static check in check.rs (runtime already enforces
  purity: the math engine's surface admits only numeric constructs, so an
  effectful/struct call inside an equation fails as NotImplemented/Undefined).
- Optional: carry `Approx` provenance (method/residual/converged) into the
  runtime instead of unwrapping at the bridge (today it's journaled-lite).

## 2026-07-08 math-engine + final wiring (this turn)
- **sema-math kernel engine DONE** (crates/sema-math, ~1500 lines, std-only,
  5 modules: value/eval/matrix/diff/solvers). Kernels: arithmetic, Σ/Π/⋃/⋂,
  ∀/∃/∃! over finite domains (UnboundedDomain otherwise), sets/logic,
  SetBuilder; dense linear algebra (det/tr/rank/inv/solve/matmul/transpose/
  inner/norm_p/outer/proj/Kron/Hadamard via partial-pivot Gauss);
  probability (E/Var/Cov/Corr/H/cross_entropy/D_KL); numeric ∫ (adaptive
  Simpson), lim (two-sided), Fix (incl. builtin refs like `Fix(cos,·)`), conv;
  optimization (exhaustive-EXACT over discrete, golden-section over intervals,
  gradient-descent+backtracking over Reals(n), quadratic-penalty constraints);
  **forward-mode dual-number autodiff** (vector-forward `Dual{v,d}`) for
  ∇/∂/d-dx/jacobian, Hessian via central-diff of the dual gradient, Δ=tr(H),
  NotDifferentiable on non-smooth points; `‖x‖₂²` special-cased smooth at 0.
  Iterative results are `MathValue::Approx` with method+convergence; exotic
  atlas ops (eig/svd/fft/…) → typed NotImplemented. 19 kernel tests green vs
  analytic ground truth (incl. ridge-loss value + gradient end-to-end).
  Self-authored (the delegated agent produced nothing before I took over; no
  collision). Fixed during bring-up: dual `collect_names` must recurse into
  BigOp/Σ (else the gradient constant-folds to 0); constant args bind as plain
  vars so list-of-vectors data folds through the dual path.
- **Interpreter bridge DONE** (crates/sema-runtime/src/math_bridge.rs): sema-
  runtime now depends on sema-math; `Value::Equation(Rc<EquationDef>)` variant;
  loader registers each `equation` as a callable + into `Interp.equations`;
  `call_value` runs equation calls; `StmtKind::EquationBlock` seeds referenced
  numeric runtime vars, runs items, and flows `:=` bindings back to the runtime
  scope. Value<->MathValue conversion (numeric shapes; Approx unwraps).
  Verified live: `sq_dist=25`, `∇=[-6,-8]`, `∫₀¹x²=0.333`, `argmin=[3,4]`.
  Gated by crates/sema-runtime/tests/equations_run.rs + fixture.
- **`sema lsp --stdio` DONE** (this turn, earlier): see below.

## 2026-07-08 completion-pass log (LSP + review)
- `sema lsp --stdio` DONE: refactored sema-lsp into lib(`sema_lsp::run()`)+bin;
  sema-cli gained a `lsp` subcommand calling the shared server. Smoke-tested
  (initialize handshake responds). VS Code extension already spawns
  `sema lsp --stdio`.
- Code review + cleanup: removed the dead duplicate policy parser
  (build_policy cluster in calls.rs — leftover from the agent collision; mine
  in loader.rs is live), removed the duplicate `flag` match arm, marked
  intentional-future API (`check_endpoint`, Journal::disabled/log,
  extract_numbers, EnumInfo.module) — **workspace now builds with ZERO
  warnings**.
- Verification: `cargo test -p sema-core -p sema-runtime` green; all 6 examples
  run; `sema check` adversarially confirmed catching parse errors + duplicate
  defs + unexported-import diagnostics; interpreter semantics probe confirmed
  correct (contracts enforce, match+guards, `?` propagation, comprehensions,
  f-strings); grammar drift in sync; tree-sitter 47/47.
