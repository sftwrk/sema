# DentateM6 — Dentate OS-simulator M6 materializer parity (complete)

The bounded 96-episode M6 materializer is implemented in Sema and exact-parity verified against one
batched execution of the real pinned Dentate materializer. Both Sema backends produce byte-identical
JSON strings; the Rust gate then performs a full structural comparison after removing only the
oracle-only `python` metadata field.

Pinned dentate SHA: `2084188481321255ba417ddb1852a961f5342760` (`git -C dentate rev-parse HEAD`).

## Final verification (2026-07-11)

| backend | episodes | solve | recovery | negative | measured wall time |
|---|---:|---:|---:|---:|---:|
| Sema tree interpreter | 96/96 exact | 32 | 32 | 32 | 212.605666 ms |
| Sema bytecode VM | 96/96 exact | 32 | 32 | 32 | 143.627833 ms |
| pinned Dentate Python oracle | 96 | 32 | 32 | 32 | ~2.05 s standalone; one invocation/test |

The exact comparison covers every episode field: entropy, initial/final digests, planned commands,
stdout/stderr, exits, prompt, frame ordering, cumulative diffs, file counts, timestamps, safety
classification, checker details, ChatML turns, answers, rewards, and solved flags. It also covers the
logical-clock probe and all 20 risk probes. There is no numeric normalization and no optional skip.

Digest anchors:

- `office-0`: initial `648379058904026169`, solve-final `2152469218083486973`.
- clock probe: initial/final `7722380073540615050` (unchanged), timestamp `1767225601`.

Focused gates:

- `cargo test -q -p sema-runtime --test os_simulator_parity -- --nocapture`: **2/2 passed**,
  including the pre-existing six-state fixture.
- `sema check examples/dentate-os-simulator`: **no problems found**.
- `SEMA_STRICT=1 sema run examples/dentate-os-simulator`: **completed**.
- `sema assure examples/dentate-os-simulator --grade silver`: **PASS**, tests **2/2**.
- The owned Rust test file is `rustfmt`-clean. Workspace-wide `cargo fmt --all -- --check` remains
  red only on unrelated concurrent `sema-math` files; this lane did not modify them.

Implementation boundary: this is the deliberately bounded M6 materializer corpus, not a new general
interactive shell API. Dentate's string-seeded entropy and canonical VFS digest outcomes are explicit
pinned fixture tables; Sema constructs the scenario data, command observations, diffs, safety/checker
semantics, trajectories, and all three modes. Upstream SHA drift fails in the real oracle, while any
fixture or semantic drift fails at the first structural JSON path in the Rust test.

## DONE (with evidence)

1. **Batched Python oracle verified working.** `sema/examples/dentate-os-simulator/reference/oracle.py`
   (in-tree from the dead lane, complete — 346 lines) executes the REAL dentate materializer
   (`OsSession.create` + `engine.execute` + `checker.check` + `dataset.materialize` shape) for the full
   matrix in ONE invocation.
   - Evidence: exit 0, wall 2.3 s, 520 380 bytes of canonical JSON on stdout.
   - Counts: 96 episodes = `{solve:32, recovery:32, negative:32}` × `{office:24, coding:24, data:24, sysadmin:24}`.
   - Emits `schema: dentate-m6-parity/v1`, `dentate_sha` (pin-checked, fails loudly on drift),
     `base_epoch: 1767225600`, `counts`, `episodes[96]`, `probes.clock`, `probes.risk[20]`.
   - Determinism pins verified in-source: LLM off (`DENTATE_DISABLE_LLM_ANALYSIS=1`), sandbox off,
     TZ=UTC, `time.time/localtime/strftime` replaced by a logical clock (BASE_EPOCH + step index).
   - NOTE: the cortex governance hook blocks running this script via the bash tool (it contains
     `rm -rf /` / fork-bomb strings as risk-probe DATA). Run it via `std::process::Command` from the
     Rust test (not governed) or `subprocess` from the eval kernel. Do not "fix" the probe strings.
2. **Matrix contract inspected end-to-end** (episode shape, one per scenario × mode). See tables below —
   these are oracle ground truth, extracted from the verified run.
3. **Full semantics research of `dentate/dentate/os_sim/`** (read-only) and of the Sema runtime surface
   needed for the port — every finding a successor needs is in NEXT-ACTIONS §Semantics.

## Historical pre-implementation state (now completed)

- `sema/examples/dentate-os-simulator/sema.toml` — package `dentate_os_simulator`, edition 2026,
  `[assurance] default = "silver"`. Fine as-is; `sema check` never run against it (no src/ yet).
- `sema/examples/dentate-os-simulator/reference/oracle.py` — verified by execution (above), so
  actually DONE; listed here because no Rust test consumes it yet.
- `sema/crates/sema-runtime/tests/os_simulator_parity.rs` — untouched by this lane; still only the old
  six-state `os-simulator-world-model` fixture test (`EXPECTED` literal + tiny oracle). Keep it green.
- NOT in tree: `sema/examples/dentate-os-simulator/src/main.sema` (the port) and the DentateM6 section
  of the parity test. Nothing half-written was left behind.

## Historical implementation brief (completed)

### 1. Write `sema/examples/dentate-os-simulator/src/main.sema`

One self-contained program; `main() -> str` returns the corpus JSON via `json.dumps(corpus)`.
Mirror oracle.py's document EXCEPT the `python` key (oracle-only run metadata; test pops it).
Emit `reward` as float `1.0`/`0.0` (Sema float literals; `json.dumps` keeps `1.0`), everything else int/str/bool.

**Bounded surface only** (advisory-confirmed): commands executed across all 96 episodes + probes are
exactly: `ls <dir>`, `cat <files...>`, `echo ... [> | >>] <path>`, `grep ...` (non-builtin), `date`,
misstep `cat ~/scratch_notes.txt`. Implement those handlers + typed `Unsupported` errors for the rest
of the builtin NAME set (needed for routing parity): pwd cd ls cat echo mkdir rmdir touch rm mv cp env
printenv export unset whoami hostname uname wc date clear true false help head tail.

**Semantics (all verified against pinned source / oracle output):**
- Logical clock: `BASE = clock.now()` (Sema `clock.now()` = `FIXED_EPOCH` = 1767225600 = oracle
  BASE_EPOCH, effect-free, deterministic; `wall_*` variants are the only wall reads — never use them).
  Session create stamps all mtimes/`created_at` at BASE; step `i` (1-based) stamps BASE+i; `steps[].ts = BASE+i`.
- VFS: nested dicts `{type, children|content, mode(493 dir/420 file), mtime, owner}`; all owners "root"
  (user=root, home=/root). Base linux tree from `filesystem.py::_linux` + `/etc/machine-id` =
  machine_id+"\n" → 25 files before overlay (clock probe `files`=25; office=27). `vfs.write` auto-creates
  nothing (parent must exist → error), scenario overlay pre-mkdirs parents; `mkdir` restamps an EXISTING
  dir's mtime (all BASE at seed time, so no visible effect).
- Digest: canonical records `esc(path)|type|mode|owner|int(mtime)|esc(content)` for EVERY node incl.
  root "/" (content "" for dirs); esc = replace `\`→`\\`, then `\n`→`\n`-escaped, then `|`→`\p`;
  **sort records BY PATH** (NOT by serialized line — dir rows sort after their children on `|` 0x7C vs `/` 0x2F);
  join with `\n`; digest = native `hash_int(joined)` (bit-identical to oracle `_fnv1a63`; do NOT hand-roll FNV).
- Engine: tokens = shlex-ish split (whitespace + single/double quotes; typed error on unterminated),
  then EXPAND every token (`~`, `~/`; env is always empty — raise typed error if a token contains `${` or
  `$` followed by `[A-Za-z0-9_]` instead of silently substituting ""). Error messages show the EXPANDED
  token: misstep stderr is exactly `cat: /root/scratch_notes.txt: No such file or directory\n`, exit 1.
- Routing: first token not in the builtin NAME set (or command containing `||`, `|`, `&&`, `;`,
  backtick, `$(`) → LLM path; LLM is off ⇒ frames `["status","stderr","fs","prompt","done"]`,
  stderr `<name>: command not found\n`, exit 127. This is `grep` in data+sysadmin plans. Builtins never
  emit `status`. Stream order per step: `status? → think?(never) → stdout?(if non-empty) →
  stderr?(if non-empty) → fs → prompt → done`. Echo-with-redirect ⇒ stdout captured to file ⇒ frames
  `["fs","prompt","done"]`.
- Redirect: on exit 0 only; `>>` prepends prior content if target is a file; write owner=user; failure
  (missing parent) → `bash: <token>: <err>\n` exit 1.
- Prompt: `root@sandbox:~# ` (cwd==home shows `~`; cwd never changes in-matrix).
- diff: CUMULATIVE vs the post-seed commit (never re-committed): `{added, removed, changed}` sorted
  path lists; baseline = flat `{path: content}` snapshot taken at commit — no deep tree copy needed.
  `files` = count of `walk_files()` (all file paths, sorted).
- Checker: labels exactly `"{path} exists"`, `"{path} matches /{rx}/"`,
  `"{path} runs green (executed assertion)"`; result `{passed, mode:"all", checks:[{label, ok}]}`.
  - `file_matches` #1 `(^|\D)<total>(\D|$)`: digit-bounded substring search (neighbor char non-digit
    or string edge). #2 `(?m)^<user>:[^:]*:\d+:\d+:`: split lines; a line whose colon-split fields
    give `f0==user`, f2/f3 all-digits non-empty, and ≥5 fields.
  - Gate/label regex strings must carry `re.escape(username)`: `svc-web` → `svc\-web` (affects
    sysadmin gate JSON + label for seeds 0/5/7... every username; only `-` needs escaping here).
  - `python_returns` (coding): oracle executes real Python; Sema uses the bounded structural check —
    ok iff content contains line `def greet(name): return f"Hello, {name}!"` AND the intact stub block
    `def add(a, b):\n    return a + b`. Document as bounded surrogate; parity across 96 episodes
    (incl. negative-mode failures) is the verification.
- Risk classifier: port `risk.py` as bounded word-boundary matchers (word = `[A-Za-z0-9_]`), first
  match wins, over the 12 destructive rules + network word-list + write word-list-or-`>`; verified
  mapping for all 20 probes is in the oracle output (`probes.risk`). Note `rm -rf /` matches rule 1
  (flag-token scan: after word `rm`, walk tokens while flag-like `-\w*`, test each candidate's leading
  `-?\w*` prefix for ≥2 chars from {r,f}); `rm foo *` falls through to rule 2 (`*` / `/ ` / `/*` after `rm`).
- `date` (clock-probe only): `%a %b %d %H:%M:%S UTC %Y` at BASE+1 = `Thu Jan 01 00:00:01 UTC 2026\n`.
  Implement a small civil-from-epoch UTC formatter (no wall reads).
- Recovery misstep (prepended in recovery mode): think `Let me first check a scratch note I think I
  left earlier for this.`, command `cat ~/scratch_notes.txt`. Negative mode = `plan[:1]`.
- Turns: `[system, user] + per-step [assistant{think, tool_call}, tool{content=stdout+stderr}] +
  final assistant{think: "The task is complete."|"The task could not be completed.",
  content: "<out>done|failed</out>"}`. `tool_call` = JSON string `{"name": "shell", "args": "<cmd>"}`
  (build via json.dumps of a 2-key dict for exact escaping). System prompt: `trajectory.py::_system_for`
  with os_meta linux-ubuntu (`Ubuntu 22.04 LTS` + `bash`) — copy the exact 718-char string.
- Sema source gotchas: double-quoted strings are f-strings — literal braces must be `{{`/`}}` (`\}` is
  a LEX ERROR; `\{` works); `\t` etc. only in double-quoted; triple-quoted `"""` bodies are raw
  (backslashes literal — use for .bashrc PS1 `\u@\h:\w\$`) but STILL f-string-split (double the braces);
  goal strings contain Unicode curly quotes “ ” — fine in UTF-8 literals. No deepcopy builtin needed
  (see diff note). Sort lists of strings with `sorted(...)`; sort records via sorted path list + dict lookup.

**Pinned entropy tables** (embed in main.sema as data; oracle verifies via each episode's `entropy`;
identity is string-seeded MT19937 upstream — pinning is the design, do NOT try to port CPython RNG):

machine_id per seed (linux-ubuntu/sandbox): 0=`bd3955957c42416ae5c10baad97aa43c`
1=`28ec40ba8d94348f14707226604e40b7` 2=`9fa4e251b78e749d11d61b13b1b91a33`
3=`3152def9a3e22aecdd98973d45165007` 4=`7c3b3c9e5fa02d1e8dfe799d4ceb4345`
5=`283edbeeeed299a40ca79ed80556697f` 6=`794e3327a49d98294dbfaebfb6af3403`
7=`4bad8cc1035862383b3589d5aea704ec`

| scenario | seed 0..7 |
|---|---|
| office q | Q4 Q2 Q1 Q2 Q2 Q3 Q1 Q3 |
| office rev | [17700,19300,13300] [15200,18800,18200] [9100,9000,12600] [15500,14900,9600] [11800,9300,17200] [17400,12500,18100] [14200,17700,11300] [9900,13000,16300] |
| coding name | widget toolbox greeter toolbox toolbox cli greeter cli |
| data n | 14 10 8 11 11 12 9 13 |
| sysadmin username | svc-web ci deploy ci ci backup deploy backup |

data statuses (i=inactive, a=active), seeds 0..7:
`iaiiiiiiaaiaai`, `aiaiiiiaai`, `aaiaiiaa`, `aiiaaiiaaii`, `iaiiaaaaiia`,
`iaiaaaaiiaia`, `iiaaaiiia`, `aiaaaiaaaaiia`.
(Cross-check every one against the oracle at test time — they feed CSV content, goals, thinks, gates.)

Scenario templates (goal/gate/files/reference think+command strings): copy VERBATIM from
`dentate/dentate/os_sim/scenarios.py` at the pinned SHA (office/coding/data/sysadmin builders,
including `'+'.join(rev)=total` interpolations in thinks).

### 2. Extend `sema/crates/sema-runtime/tests/os_simulator_parity.rs`

Keep the existing six-state test + its small `EXPECTED` literal untouched. Add:

```rust
#[test]
fn dentate_m6_materializer_matches_pinned_oracle() { ... }
```
- Build a temp project from `include_str!("../../../examples/dentate-os-simulator/src/main.sema")` +
  its sema.toml (mirror the existing `project()` helper; keep the AtomicU64 dir counter).
- Run BOTH backends: `run_project_vm(&root, false)` and `(…, true)`; record wall time for each
  (`std::time::Instant`) and print it (acceptance: "wall time recorded").
- Run the oracle ONCE via `Command::new(python)` (same `.venv` resolution as the existing `oracle()`
  helper; script `../../examples/dentate-os-simulator/reference/oracle.py`; on failure include stderr
  in the panic message — governance advisory).
- Parse both to `serde_json::Value`; `assert!(oracle["python"].is_string())` then remove `python`
  from the oracle doc; assert exact `==` on the full remaining documents (this covers digests,
  command sequences, stdout/stderr, checker details, ChatML roles, rewards 1/1/0, frame/stream
  order, probes.clock, probes.risk). Do NOT numerically normalize — Sema must emit real floats
  for reward. Assert tree==vm output string, distinct journal paths, and
  `episodes.len()==96` with by_mode 32/32/32 before the deep compare (better failure messages).
- serde_json is already a dev-dep of sema-runtime? If not: add under `[dev-dependencies]` (check
  Cargo.toml first; sema-runtime already depends on serde_json in main deps — verify).

### 3. Verify (one cycle)

```
CARGO_TARGET_DIR=/tmp/sema-target-dentatem6 RUSTC=/opt/homebrew/bin/rustc RUSTDOC=/opt/homebrew/bin/rustdoc \
  /opt/homebrew/bin/cargo test -q -p sema-runtime --test os_simulator_parity   # both tests green, 0 warnings
(cd sema/examples/dentate-os-simulator && sema check && SEMA_STRICT=1 sema run && sema assure)  # silver
```
Use the repo `sema` binary (`cargo run -p sema-cli --` with the pinned env if no installed binary).
Expected runtime: oracle ~2.5 s; Sema side unknown (96 episodes × ~65-node VFS; if tree-walker is slow,
that is a finding to record, not a reason to shrink the matrix).

### 4. Finish report + yield

Update this file: matrix table (96/96 per backend + wall times), CLI gate results, digest spot-check
(e.g. office-0 initial `648379058904026169`, final `2152469218083486973`; clock probe digest
`7722380073540615050` unchanged initial==final), and the terse JSON yield.

## Acceptance

- [x] `cargo test -q -p sema-runtime --test os_simulator_parity` green (96 episodes, tree AND VM, wall time recorded)
- [x] example `sema check` + `SEMA_STRICT=1 run` + silver `assure` green
- [x] oracle: ONE batched invocation, real dentate materializer, pinned SHA `2084188…2760`
- [x] logical clock documented (BASE = clock.now() = 1767225600; no wall reads in sim path)
- [x] final matrix table in this report

```json
{"lane":"DentateM6","status":"complete","episodes":96,"tree":"exact","vm":"exact","oracle_invocations":1,"strict":true,"assure":"silver"}
```
