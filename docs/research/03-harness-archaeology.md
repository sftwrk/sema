# 03 — Harness Archaeology

> **Topic:** Evidence that coding-agent reliability lives in the harness, and a mapping of every
> harness mechanism to a candidate native Sema construct.
> **Brief:** [../BRIEF.md](../BRIEF.md) (§2 thesis: the reliability machinery is essential — and in the wrong place).
> **Date:** 2026-07-07. Sources fetched/cloned on this date; code citations link to the upstream GitHub repos (read via shallow clones, since removed).
> Tags: **[verified]** = source read directly (paper, docs page, or code); **[inference]** = author's reasoning.

---

## 1. Method

Three evidence channels:

1. **Code archaeology** — shallow clones read directly: `Aider-AI/aider` (repomap.py), `openai/codex`
   (Rust sandbox + execpolicy crates, Seatbelt `.sbpl` profiles), `SWE-agent/SWE-agent` (tool bundles,
   the lint-gated `edit` script). Cited paths link to the upstream repos.
2. **Primary docs & papers** — Claude Code hooks/memory docs, Codex approvals/security docs, SWE-agent
   paper (full PDF, ablation Table 3 extracted), AlphaCodium, Self-Debugging, Agentless, XGrammar,
   Outlines, llguidance, OpenAI Structured Outputs.
3. **Local existence proof** — Cortex's `.agents/` governance harness in this workspace
   ([../../../.agents/instructions.md](../../../.agents/instructions.md),
   [../../../.agents/rules/](../../../.agents/rules/)), including a live demonstration: during this
   research session, Cortex's `PreToolUse` hook **blocked** a bare `python3` invocation of mine with a
   policy pointer (`.agents/rules/python-quality.md — use .venv/bin/python3`) — deterministic policy
   enforcement wrapped around a stochastic agent, exactly the machinery Sema proposes to make native.

---

## 2. The headline evidence: harness deltas

The single most important empirical fact for Sema's thesis is that **the same model, differently
harnessed, differs in task success by 2×–7×**.

| Setting | Raw / weak harness | Full harness | Delta | Tag |
|---|---|---|---|---|
| SWE-bench, GPT-4-class (2024) | 1.96% (best unassisted LLM); 4.80% even given the exact files to edit | **Devin 13.86%** (shell+editor+browser+planning); **23%** when given the final unit tests | ~7× | [verified] [Cognition technical report](https://cognition.com/blog/swe-bench-technical-report) |
| SWE-bench full, GPT-4 Turbo | 3.8% (non-interactive RAG baseline) | **SWE-agent 12.47%** | 3.3× | [verified] [SWE-agent paper §5](https://arxiv.org/abs/2405.15793) |
| SWE-bench Lite, GPT-4 Turbo | Shell-only interactive agent | **SWE-agent ACI: +10.7 pp**, a "64% relative increase compared to Shell-only, both with GPT-4 Turbo" | 1.6× | [verified] paper PDF, §1 & §5 |
| CodeContests pass@5, GPT-4 | 19% (direct prompt) | **44%** (AlphaCodium test-based multi-stage flow) | 2.3× | [verified] [AlphaCodium](https://arxiv.org/abs/2401.08500) |
| JSON-schema conformance, gpt-4o | 93% (prompt-only, their eval) | **100%** (constrained decoding) | closes to guarantee | [verified via search excerpt] [OpenAI Structured Outputs announcement](https://openai.com/index/introducing-structured-outputs-in-the-api/) |
| Spider / TransCoder / MBPP | baseline codegen | +2–12% via Self-Debugging (execution feedback + self-explanation, no human input) | — | [verified] [Chen et al. 2023](https://arxiv.org/abs/2304.05128) |
| SWE-bench Verified, Claude 3.5 Sonnet (Oct 2024) | 33% (prior model+scaffold) | **49%** — credited substantially to *tool interface design*: error-proofed edit tool (exact-match string replace, absolute paths required) | +16 pp | [verified] [Anthropic engineering post](https://www.anthropic.com/research/swe-bench-sonnet) |

Anthropic's phrasing is the thesis in one sentence: *"much more attention should go into designing
tool interfaces for models, in the same way that a large amount of attention goes into designing tool
interfaces for humans"* [verified]. That is an argument for an **agent-computer interface**; Sema's
argument is that the ultimate ACI is a **language** whose compiler and runtime *are* the interface.

### 2.1 Counter-evidence (and what it actually implies)

Honest archaeology must include the three results that cut the other way:

- **Agentless** [verified] ([arXiv:2407.01489](https://arxiv.org/abs/2407.01489)): a fixed three-phase
  pipeline (localize → repair → validate patches) hit 32.00% on SWE-bench Lite at $0.70/issue,
  beating contemporaneous open-source *agents*. Complexity of scaffolding ≠ value; **structured,
  verifiable phases** are the value.
- **mini-swe-agent** [verified] ([GitHub](https://github.com/SWE-agent/mini-swe-agent)): ~100 lines of
  Python, *bash as the only tool*, no tool-calling API — scores **>74% on SWE-bench Verified** with
  2025-6-era models. The SWE-agent authors themselves built it to show the model, not the scaffold,
  now dominates raw resolve rate.
- **"Let Me Speak Freely?"** [verified] ([arXiv:2408.02442](https://arxiv.org/abs/2408.02442)):
  format-restricting instructions/constrained JSON degrade reasoning performance, and stricter
  constraints degrade more. Grammar enforcement is not free.

**[inference] The synthesis, which should shape Sema:** harness value has *bifurcated*.
The **context-shaping** layer (prompt scaffolds, elaborate multi-tool ACIs, iterative-search UIs)
depreciates as models improve — mini-swe-agent proves models absorbed it. The **enforcement** layer
(sandboxes, permission gates, lint/test gates, grammars, patch validation) does *not* depreciate,
because it is about **trust and verification, not capability**: even a model that is right 99% of the
time cannot *prove* it, and prompt injection means intent cannot be trusted regardless of competence
(Codex still runs every command in a kernel sandbox; Claude Code docs still say hooks, not
instructions, are the enforcement layer — §3.1). Sema should natively host the *durable* layer
(verification, confinement, feedback loops, structure) and treat the *depreciating* layer as
compiler-managed metadata, not language surface. Agentless further suggests the durable shape is
**pipeline-with-gates**, which is exactly what a compiler is.

---

## 3. Anatomy of the harnesses

### 3.1 Claude Code — hooks, permissions, memory, skills, subagents, MCP

**Hooks** [verified] ([hooks reference](https://code.claude.com/docs/en/hooks)): user-defined shell
commands / HTTP endpoints / LLM prompts firing at lifecycle events — per session (`SessionStart`/`End`),
per turn (`UserPromptSubmit`, `Stop`), per tool call (`PreToolUse`, `PostToolUse`, `PermissionRequest`,
`PermissionDenied`), plus `SubagentStart`, `FileChanged`, etc. Control protocol: exit code 2 blocks the
action and feeds stderr back to the model; JSON `permissionDecision: allow|deny|ask|defer` gives
fine-grained gating; `PostToolUse` can **rewrite tool output** (`updatedToolOutput`, e.g. redaction).
Five handler types include `prompt` (an LLM yes/no judge) and `agent` (spawn a verification subagent)
— i.e., the harness already composes *stochastic validators* under *deterministic dispatch*.

**The advisory/enforced split is explicit doctrine** [verified]
([memory docs](https://code.claude.com/docs/en/memory)): *"Claude treats them
\[CLAUDE.md/auto-memory\] as context, not enforced configuration. To block an action regardless of
what Claude decides, use a PreToolUse hook instead"* and *"Settings rules are enforced by the client
regardless of what Claude decides to do. CLAUDE.md instructions shape Claude's behavior but are not a
hard enforcement layer."* The vendor's own docs concede natural-language rules are unreliable and
route hard requirements to code. This is the strongest single citation for Sema's `policy` construct:
today's "policy language" is a JSON settings file plus shell scripts keyed on **tool-name regexes**
(`"matcher": "Bash"`, `"if": "Bash(rm *)"`) — string-matching on command surfaces, blind to dataflow.

**Memory** [verified]: CLAUDE.md loads hierarchically (managed-policy → user → project → local; walk-up
the directory tree; subdirectory files lazy-load when files there are read); `.claude/rules/*.md` with
`paths:` glob frontmatter = **path-scoped instructions**; `@file` imports (4-hop max); docs warn >200
lines "reduce adherence" — persistent context is budget-constrained and *probabilistically* honored.
**Skills** ([docs](https://code.claude.com/docs/en/skills)) load procedures on demand rather than
always-resident. **Subagents** ([docs](https://code.claude.com/docs/en/sub-agents)) give isolated
context windows with their own tool allowlists. **MCP** ([spec](https://modelcontextprotocol.io)) is
the open tool-integration protocol — typed tool schemas negotiated at runtime.

### 3.2 OpenAI Codex CLI — kernel sandboxing, approvals, an actual policy language

Read directly from the cloned Rust workspace [verified]:

- **Sandbox** (`codex-rs/sandboxing/`, `codex-rs/linux-sandbox/`): macOS via **Seatbelt** `.sbpl`
  profiles — `seatbelt_base_policy.sbpl` opens with `(deny default)` and allowlists sysctls/paths
  (modeled on Chrome's sandbox, per its comments); Linux via **bubblewrap + seccomp** (Landlock as
  legacy path — `landlock.rs`, `bwrap.rs`); Windows via WSL2 or process isolation. Network **disabled
  by default**; opt-in via `[sandbox_workspace_write] network_access = true`, with a domain-allowlist
  proxy ([approvals & security docs](https://developers.openai.com/codex/agent-approvals-security)).
- **Approval modes** [verified, same doc]: *on-request* (workspace free, outside/network prompts),
  *read-only*, *never* (CI). Notably, in `workspace-write` mode **`.git`, `.agents`, and `.codex` stay
  read-only** — the harness protects *its own governance configuration* from the agent it governs.
- **execpolicy** (`codex-rs/execpolicy/README.md`) [verified]: a real policy DSL in **Starlark**:
  `prefix_rule(pattern=[...], decision="allow|prompt|forbidden", justification=..., match=[...],
  not_match=[...])` where `match`/`not_match` are example invocations **validated at load time —
  "think of them as unit tests"**. Policies with embedded, machine-checked test cases: a direct
  precedent for compile-time-verified `policy` declarations in Sema.
- **AGENTS.md** ([agents.md](https://agents.md)) — the cross-vendor convention for repo-level agent
  instructions; Claude Code interops via `@AGENTS.md` import [verified, memory docs].

### 3.3 Aider — the repo map: graph-ranked context assembly (code read)

[`aider/repomap.py`](https://github.com/Aider-AI/aider/blob/main/aider/repomap.py) [verified], 867 lines:

1. **tree-sitter** extracts def/ref tags per file (`get_tags`, grep-ast/TSL language packs), cached in
   SQLite (`diskcache`) keyed by mtime — an incremental symbol index.
2. Builds a `networkx.MultiDiGraph`: files are nodes; for each identifier, edges referencer→definer
   weighted by `sqrt(num_refs)` × heuristic multipliers — ×10 if the ident is mentioned in the chat,
   ×10 for long snake/camelCase idents (high-information names), ×0.1 for `_private`, ×0.1 if defined
   in >5 files (noise), **×50 if the referencing file is currently in the chat** (lines 486–514).
3. Runs **personalized PageRank** (personalization mass on chat/mentioned files, line 519–525), then
   distributes each node's rank across its out-edges to rank individual *definitions*
   (`ranked_definitions`, lines 533–545).
4. Binary-searches the number of included tags to fit a **token budget** (`max_map_tokens`, default
   1024, expanded up to ×8 when no files are in chat).

This is a compact, deterministic **relevance engine over the code graph** — the single best existing
approximation of Sema's §3.9 "semantic runtime memory," except rebuilt outside the language from
parse trees, with identifier-string heuristics standing in for real semantics.
Aider also closes the loop [verified] ([lint/test docs](https://aider.chat/docs/usage/lint-test.html)):
it lints after every edit by default and, with `--auto-test`, runs the test suite after each change;
on non-zero exit "aider will try and fix any errors" — an unconditional repair loop keyed on exit codes.

### 3.4 SWE-agent — the ACI, with ablation numbers (paper PDF + code read)

The paper ([arXiv:2405.15793](https://arxiv.org/abs/2405.15793)) introduces the **agent-computer
interface**: LMs "would benefit from specially-built interfaces," analogous to but different from
human UIs. Ablation Table 3 (SWE-bench Lite, GPT-4 Turbo; full ACI = 18.0%) [verified, extracted from PDF]:

| Ablation | % Resolved | Δ vs full ACI |
|---|---|---|
| Full ACI (edit w/ linting, summarized search, 100-line viewer, last-5 obs.) | **18.0** | — |
| edit **w/o linting** | 15.0 | ↓3.0 |
| **No edit** command (shell redirection/`sed` only) | 10.3 | ↓7.7 |
| Iterative search (Vim/VS-Code-style next/prev) | 12.0 | ↓6.0 (worse than **no** search tool, 15.7) |
| Full-file viewer (no windowing) | 12.7 | ↓5.3 |
| Full history (no context trimming) | 15.0 | ↓3.0 |

Key mechanism, read in code
([`tools/windowed_edit_linting/bin/edit`](https://github.com/SWE-agent/SWE-agent/blob/main/tools/windowed_edit_linting/bin/edit))
[verified]: the edit is applied, then `flake8 --isolated --select=F821,F822,F831,E111,E112,E113,E999,E902`
runs; if **new** errors appear (diffed against pre-edit errors), the edit is **reverted** and the model
is told "Your changes have NOT been applied," with before/after windows. A **transactional,
validity-gated mutation**. The paper adds [verified]: 51.7% of GPT-4-Turbo trajectories contain ≥1
failed edit, and "the odds of recovery decrease as the agent accumulates more failed edits" — i.e.,
unchecked bad writes *compound*; the gate exists to stop error cascades at the first write.

Also notable: iterative search *hurt* (agents exhaustively paged through results) — **[inference]**
interfaces must respect LM cost/context budgets, not mimic human affordances; a language runtime that
answers "what is relevant" directly (graph query) beats giving the model a browsing UI.

### 3.5 OpenCode, Cursor, Devin

- **OpenCode** [verified] ([LSP docs](https://opencode.ai/docs/lsp/)): auto-starts language servers per
  file extension and feeds diagnostics to the agent; docs candidly note LSP servers "get out of sync,
  use significant memory… and slow down agent workflows" and that running lint/typecheck CLIs directly
  is often better — evidence that bolting IDE infrastructure onto an agent is lossy plumbing for what
  a compiler would provide natively as ground truth.
- **Cursor rules** [verified] ([docs](https://cursor.com/docs/context/rules)): `.cursor/rules/*.mdc`,
  four attachment modes (always / agent-decided / glob-scoped / manual). Rationale, quoted: *"Large
  language models don't retain memory between completions"* — rules are "persistent, reusable context
  at the prompt level." The entire category exists because the execution substrate has no persistent
  semantic state — Sema's runtime *is* that state.
- **Devin** [verified] ([report](https://cognition.com/blog/swe-bench-technical-report)): credits
  shell+editor+browser, multi-step planning, and iteration — "72% of passing tests take over 10
  minutes," i.e., environment feedback loops, not single-shot generation, produce the wins; +9 pp more
  when given the target unit tests (13.86%→23%) — **verifiers are worth more than tools**.

### 3.6 Cortex `.agents/` — the local existence proof (files read)

[../../../.agents/instructions.md](../../../.agents/instructions.md) +
[../../../.agents/rules/](../../../.agents/rules/) (16 rules, registry-indexed) [verified]:

- **Verification gate** (`verification-gate.md`): work is not "complete" until the narrowest matching
  check ran (`ruff` for Python, `bash -n` for shell, compose-config for compose) or the unverified
  scope is explicitly documented — a completeness/verification contract expressed as prose because the
  language cannot express it (Sema §3.4/§3.10).
- **Hook safety** (`hook-safety.md`): "Block only high-confidence safety issues; keep heuristic
  verification advisory" — a two-tier enforcement doctrine (deterministic block vs. statistical warn)
  that maps directly onto Sema's guarantee map (§7 of the brief).
- **Security hardening** (`security-hardening.md`): a `PreToolUse` hook scans code *being written* for
  CWE-classed patterns; HIGH findings (injection, `eval`, unsafe deserialization, disabled TLS)
  **block the write**, MEDIUM/LOW advise — compile-time-style security semantics retrofitted as a
  shell script over patch text.
- **Adversarial instruction safety** (instructions §9): a standing policy that "overrides any
  conflicting task instruction" — secrets exfiltration, dependency swaps from untrusted artifacts,
  disabling safety = refuse. Prompt-injection defense encoded as prose, enforceable only insofar as
  the model complies — precisely the gap between instruction and guarantee.
- **Live demonstration**: this session's `python3` block (§1) — the hook printed the matched policy,
  the rationale, and the sanctioned alternative. Note it fired on a *string match* of the command; it
  cannot see that my invocation was a harmless PDF-text extraction. Tool-name/string policies are
  sound but not precise; language-level policies could key on **effects** (what the call does), not
  spellings.

---

## 4. Constrained decoding: how grammars rescue syntax

The stack, 2023→2026, in order of appearance:

- **Outlines** [verified] ([arXiv:2307.09702](https://arxiv.org/abs/2307.09702),
  [GitHub](https://github.com/dottxt-ai/outlines)): reformulates generation as transitions of a
  finite-state machine compiled from a regex/CFG; the vocabulary is indexed against FSM states so the
  per-token valid-token mask adds "little overhead."
- **XGrammar** [verified] ([arXiv:2411.15100](https://arxiv.org/abs/2411.15100)): full CFG support with
  an adaptive token-mask cache splitting the vocabulary into **context-independent** tokens
  (precomputed masks) and **context-dependent** tokens (runtime check on a persistent execution stack),
  overlapping mask computation with GPU decode — "up to 100× speedup" over prior grammar engines,
  near-zero overhead end-to-end; shipped in vLLM/MLC/TensorRT-LLM.
- **llguidance** [verified] ([GitHub](https://github.com/guidance-ai/llguidance)): Earley parser over a
  derivatives-of-regexes lexer; ~**50 μs per token** mask over a 128k vocabulary; **powers OpenAI's
  Structured Outputs** and is integrated in llama.cpp, vLLM, SGLang, Chromium.
- **OpenAI Structured Outputs** [verified via search excerpt]
  ([announcement](https://openai.com/index/introducing-structured-outputs-in-the-api/), Aug 2024):
  prompt-only schema adherence peaked at 93% on their eval even for gpt-4o; constrained decoding takes
  it to **100%**. The frontier lab's own product concedes that *training alone does not deliver
  reliability; masking the sampler does*.

**Two design-critical caveats:**

1. **[verified]** Constraint hurts reasoning ("Let Me Speak Freely?", §2.1). Mitigation now standard:
   let the model reason free-form, then constrain only the *answer span* (the "think-then-answer"
   two-phase pattern; cf. [arXiv:2502.14905](https://arxiv.org/pdf/2502.14905) which trains models to
   reason *inside* the schema). Sema's `simulate` should build the two-phase split into its execution
   semantics: unconstrained scratchpad, grammar-constrained emission.
2. **[inference]** Grammars guarantee *syntax*, not *semantics*: a masked decode always yields a parse,
   including a confidently wrong one. The stack is a ladder — grammar (syntactic validity, hard
   guarantee) → types/contracts (semantic validity, hard) → tests/verifiers (behavioral validity,
   statistical) → distribution monitors (population validity, statistical). Today each rung lives in a
   different tool; in Sema the ladder is one construct chain: `simulate`'s grammar → contract checks
   (§3.10) → `testable` (§3.4) → `monitor` (§3.6).

---

## 5. Self-repair loops: the evidence for compiler-in-the-loop

- **Self-Debugging** [verified] ([arXiv:2304.05128](https://arxiv.org/abs/2304.05128)): execution
  feedback + self-explanation ("rubber duck"), no human input: +2–3% Spider (+9% on hardest split),
  +12% TransCoder, +12% MBPP; matches baselines that sample >10× more candidates — **feedback beats
  brute-force sampling on efficiency**.
- **AlphaCodium** [verified] ([arXiv:2401.08500](https://arxiv.org/abs/2401.08500)): the 19%→44% gain
  comes from a *test-based, multi-stage* flow — generate AI tests, iterate against public+AI tests —
  i.e., the harness synthesizes its own verifier before generating solutions. This is `testable`
  (§3.4 of the brief) implemented as an external loop.
- **SWE-agent lint gate** [verified, §3.4]: +3.0 pp from a *syntax check on writes* alone; error
  cascades from a single bad edit are the dominant failure mode it patches.
- **Aider auto-lint/auto-test** [verified, §3.3]: repair-on-nonzero-exit as default product behavior.
- **Devin** [verified, §3.5]: iteration over 10+ minutes drives 72% of its successes; provided tests
  nearly double resolve rate.

**[inference]** Every loop above has the same shape: *generate → run deterministic verifier → feed
structured failure back → regenerate*, terminating on green or budget. Languages already own the best
verifiers (parser, type checker, borrow checker, test runner) but expose them through CLI text
designed for humans. The harness exists mostly to (a) invoke those verifiers, (b) parse their output
back into model-legible context, and (c) enforce the loop's budget/stop conditions. All three are
compiler/runtime jobs. Rust's community observed informally that rustc's structured diagnostics make
it unusually agent-friendly; Sema should treat **machine-consumable diagnostics with repair context**
(brief §6: "sophisticated error messages") as a compiler output format, not a nicety.

---

## 6. The mapping table: harness mechanism → native Sema construct

| # | Harness mechanism (system) | Failure mode it patches | Native language support in Sema | Evidence |
|---|---|---|---|---|
| 1 | Grammar-constrained decoding (Outlines, XGrammar, llguidance, OpenAI SO) | Malformed output: invalid JSON/code/tool-calls | `simulate` return types compile to grammars; the type system **is** the decode mask; two-phase (free reason → constrained emit) in the construct's semantics | 93%→100% schema conformance ([OpenAI](https://openai.com/index/introducing-structured-outputs-in-the-api/)); 50 μs/token ([llguidance](https://github.com/guidance-ai/llguidance)); reasoning caveat ([2408.02442](https://arxiv.org/abs/2408.02442)) |
| 2 | Lint-gated transactional edit (SWE-agent); error-proofed edit tool (Anthropic) | Syntax-breaking writes → compounding error cascades | All code mutation — including self-healing (§3.8) — is an **atomic, contract-checked transaction**: parse+typecheck+contract gates pass or the mutation never lands | ↓3.0 pp without lint gate, 51.7% trajectories with failed edits ([2405.15793](https://arxiv.org/abs/2405.15793)); 33%→49% partly from edit-tool error-proofing ([Anthropic](https://www.anthropic.com/research/swe-bench-sonnet)) |
| 3 | Repo map: tree-sitter tags + personalized PageRank under token budget (Aider) | Model lacks repo context; wrong-file edits; hallucinated APIs | §3.9 **semantic runtime memory**: AST+call graph+embeddings+provenance maintained incrementally by the runtime; context assembly = a budgeted graph query, not a heuristic rebuild | [repomap.py](https://github.com/Aider-AI/aider/blob/main/aider/repomap.py) read: PageRank w/ chat-file ×50 edges, token binary-search; Devin's nav advantage ([Cognition](https://cognition.com/blog/swe-bench-technical-report)) |
| 4 | Compile/lint/test repair loops (Aider auto-test, AlphaCodium, Self-Debugging) | First-shot generations wrong; sampling is wasteful | `testable` + self-healing: compiler emits **machine-consumable diagnostics + repair context**; bounded repair loops are a runtime primitive with declared budgets/stop conditions | 19→44% ([2401.08500](https://arxiv.org/abs/2401.08500)); +12% ([2304.05128](https://arxiv.org/abs/2304.05128)); [aider docs](https://aider.chat/docs/usage/lint-test.html) |
| 5 | Test synthesis before solution (AlphaCodium AI tests; Devin +9 pp with tests) | No verifier available → model self-reports green | `testable` (§3.4): compile-time synthesized, coverage/edge-case-driven tests; provided-verifier effect becomes the default state of every function | 13.86%→23% with tests ([Cognition](https://cognition.com/blog/swe-bench-technical-report)); AlphaCodium flow |
| 6 | OS sandbox: Seatbelt deny-default / bwrap+seccomp, network off by default (Codex) | Agent executes destructive/exfiltrating commands; prompt injection weaponizes tools | `policy` (§3.5) capability confinement enforced by the runtime on **everything downstream** — per-scope, not per-process; effects (fs/net/spawn/codegen-exec) are typed and gated | [seatbelt_base_policy.sbpl](https://github.com/openai/codex/blob/main/codex-rs/sandboxing/src/seatbelt_base_policy.sbpl) `(deny default)` read; [approvals docs](https://developers.openai.com/codex/agent-approvals-security) |
| 7 | Approval modes + permission prompts (Codex on-request/read-only/never; Claude Code permissionDecision) | Irreversible actions without human intent | Graded **effect authority** in the type/policy system: `allow / prompt / forbidden` as policy verdicts on effect types; human-in-the-loop is a language-level effect handler, not a TUI feature | [Codex docs](https://developers.openai.com/codex/agent-approvals-security); [Claude Code hooks](https://code.claude.com/docs/en/hooks) |
| 8 | Hooks: PreToolUse/PostToolUse block/rewrite via exit codes & JSON (Claude Code); PreToolUse CWE scanner (Cortex) | Instructions ignored; policy needs a deterministic veto; sensitive output leaks | Lifecycle interception as **language semantics**: policies intercept *effects* (typed operations), not tool-name strings; `PostToolUse`-style output rewriting = contract-checked/filtered returns | [hooks docs](https://code.claude.com/docs/en/hooks) exit-2/`permissionDecision`; live `python3` block this session; [security-hardening.md](../../../.agents/rules/security-hardening.md) |
| 9 | execpolicy Starlark rules with load-time-validated `match`/`not_match` examples (Codex) | Policies themselves buggy/untested | `policy` declarations carry **embedded examples verified at compile time** — policies are typed, testable program objects with `justification` metadata surfaced in denials | [execpolicy README](https://github.com/openai/codex/blob/main/codex-rs/execpolicy/README.md) read |
| 10 | Harness config self-protection: `.git`/`.agents`/`.codex` read-only even in workspace-write (Codex) | Governed agent edits its own governance | **Meta-policy**: policy/contract declarations are immutable to code running under them; self-healing may propose but never self-authorize policy change | [Codex approvals docs](https://developers.openai.com/codex/agent-approvals-security) |
| 11 | CLAUDE.md / AGENTS.md / Cursor rules / `.claude/rules` path-scoping | Stateless model re-taught conventions every session; >200-line files degrade adherence | Conventions become **checkable declarations** (contracts, policies, semantic traits) attached to scopes/modules; prose only where meaning is genuinely informal — and then as `semantics` predicates the runtime evaluates | "context, not enforced configuration" ([memory docs](https://code.claude.com/docs/en/memory)); "LLMs don't retain memory between completions" ([Cursor](https://cursor.com/docs/context/rules)) |
| 12 | Skills / progressive disclosure (Claude Code); LLM-consumable docs | Context budget vs. knowledge breadth | Brief §6: the language spec authored as model-consumable modules; the compiler serves *lazily loadable, versioned* semantic docs per symbol from the knowledge graph | [skills docs](https://code.claude.com/docs/en/skills); adherence-vs-size warning in memory docs |
| 13 | Subagents with isolated contexts + tool allowlists (Claude Code); role mandates (Cortex §10 workflow loops) | Context pollution; privilege sprawl across tasks | Scoped **execution contexts as values**: spawnable governed contexts with declared capability profiles, budgets, and typed handoff — `policy`-confined closures | [sub-agents docs](https://code.claude.com/docs/en/sub-agents); [instructions.md §10](../../../.agents/instructions.md) |
| 14 | MCP typed tool schemas | Ad-hoc tool integration; schema drift | FFI-grade **tool interface types**: external tools are typed effectful functions; schemas generated from Sema types (interop §5 of brief) | [MCP spec](https://modelcontextprotocol.io) |
| 15 | LSP diagnostics piped to agent (OpenCode) | Model edits without ground-truth program state; sync drift | No pipe needed: the compiler *is* resident; diagnostics, types, references are runtime-queryable values (brief §6 AST-as-artifact) | [OpenCode LSP docs](https://opencode.ai/docs/lsp/) incl. its own sync/memory caveats |
| 16 | Verification gate + "no `\|\| true`" problem-response discipline (Cortex) | Laziness: stubs, skipped checks, misreported green | **Completeness checking** (§3.10): unverified scope is a *type-level* fact; a function without passing gates cannot be marked done; suppression constructs require declared justification | [verification-gate.md](../../../.agents/rules/verification-gate.md), [problem-response.md](../../../.agents/rules/problem-response.md) read |
| 17 | Two-tier enforcement: block high-confidence, warn heuristic (Cortex hook-safety; Claude Code `ask`) | Overblocking kills throughput; underblocking kills safety | The **guarantee map** (§7) in the type system: verdicts are typed `Deterministic(deny/allow)` vs `Statistical(confidence)`; statistical verdicts route to `prompt`/monitor, never silent-block | [hook-safety.md](../../../.agents/rules/hook-safety.md); `permissionDecision: ask` ([hooks docs](https://code.claude.com/docs/en/hooks)) |
| 18 | Prose adversarial-instruction policy (Cortex §9); injection-resistant approvals | Prompt injection via files/issues/logs steers the agent | Injection defense as **information-flow policy**: data provenance is tracked in the knowledge graph; untrusted-origin data cannot elevate capabilities of downstream `simulate`/exec (brief §3.5's "emit text but nothing it produces can ever run") | [instructions.md §9](../../../.agents/instructions.md) read; enforcement gap is [inference] from its prose-only nature |
| 19 | Patch validation phase (Agentless); regression+reproduction test filtering | Plausible-but-wrong patches submitted | Contract-checked outputs of generative constructs (§3.10): a generated artifact is a *candidate* until validators pass — candidature is a type state | [Agentless](https://arxiv.org/abs/2407.01489): 32% at $0.70 with validation as a first-class phase |
| 20 | Distribution awareness — none shipped in any surveyed harness | Silent drift of generative components post-deploy | `monitor` (§3.6) has **no harness precedent** — compile-time distribution capture + runtime drift alarms would be genuinely novel surface | [inference from absence]; closest analogues are MLOps drift tools, outside the coding-agent stack |

---

## 7. Implications for Sema

1. **The brief's thesis is empirically supported, with a sharpening.** Harness deltas of 2–7× are real
   and cited (§2), but the 2025–26 counter-evidence (mini-swe-agent >74% with bash-only) shows the
   *context-shaping* half of harnesses is being absorbed by models. Sema should not compete there.
   Sema's native surface should be the **enforcement half** — confinement, gates, verifiers, grammars,
   provenance — which no model improvement obsoletes because it converts "probably right" into
   "checked." This is exactly the brief's §7 goal (probabilistic under the hood, deterministic at the
   boundary), now with an evidence-based boundary of *which* machinery belongs in the language.

2. **Policies must key on effects, not strings.** Every surveyed gate matches surface text: Claude Code
   hook matchers (`Bash(rm *)`), Codex `prefix_rule` token prefixes, Cortex's `python3` regex (which
   blocked this session's harmless PDF extraction). They are sound but imprecise, and trivially
   bypassable by respelling (`python3` vs `.venv/bin/python3` is a one-token dodge). Sema's `policy`
   should gate **typed effects** (fs-write to path-set, net-connect to domain-set, spawn, codegen-exec)
   carried in the type system — the precision harnesses cannot have because they sit outside program
   semantics. Codex's kernel sandboxes ((deny default) Seatbelt, bwrap+seccomp) remain the correct
   *backstop* below the language.

3. **Adopt execpolicy's best idea: policies with embedded, compile-time-verified examples.**
   `match`/`not_match` as load-time unit tests plus mandatory `justification` surfaced in denial
   messages is the most language-like artifact found in any harness. Sema `policy` declarations should
   require example allow/deny cases checked by the compiler, and denials should always carry the
   policy's justification and sanctioned alternative (the Cortex hook's UX, made mandatory).

4. **Make the SWE-agent lint gate the semantics of *all* mutation.** Transactional,
   validity-gated writes (+3.0 pp from a syntax check alone; error cascades as dominant failure mode)
   generalize to Sema's self-healing: a repair that does not pass parse+type+contract gates *never
   existed* — no partial states, no compounding. Self-healing (§3.8) is then not scary: it is a
   candidate-generation process feeding the same gate every human commit feeds, with provenance logged.

5. **The knowledge graph (§3.9) should be specified as "Aider's repomap, but true."** Concretely:
   incremental symbol/def-ref graph (Aider proves tree-sitter+SQLite cache scales), relevance =
   personalized graph ranking seeded by the *live task* (Aider's chat-file ×50 edges), delivery under a
   hard token budget (Aider's binary search). Sema replaces the heuristics with ground truth the
   compiler already has (resolved references, types, real call graph) plus embeddings (§3.1) and
   provenance. Context assembly for any `simulate`/self-heal call becomes a deterministic, budgeted
   graph query — deleting the single largest chunk of every harness surveyed.

6. **`simulate` = grammar + contract + candidate type-state, with a free-reasoning phase.** Grammar
   masks give syntactic certainty at ~50 μs/token (llguidance) and are proven product-grade (OpenAI
   100%); but constrain only the emission phase, not deliberation ("Let Me Speak Freely" degradation),
   and treat grammar-valid output as a *candidate* until contracts/validators pass (Agentless's
   validation phase as a type state). The ladder grammar→types→contracts→tests→monitor should be one
   composable construct chain, statically visible in the guarantee map.

7. **Encode the two-tier verdict doctrine in types.** Cortex's "block high-confidence, advise
   heuristic" and Claude Code's `allow|deny|ask` are the same discovery: enforcement decisions have a
   confidence class. Sema should type verdicts (`Deterministic` vs `Statistical(confidence)`) and give
   them distinct legal consequences: deterministic verdicts may block silently; statistical ones must
   escalate (`prompt`, log, monitor) — never silently block, never silently pass. This *is* the
   brief's §7 guarantee map, operationalized.

8. **Meta-policy: governance is immutable from below.** Codex making `.git/.agents/.codex` read-only
   even in its most permissive write mode is the pattern: code running under a policy must not be able
   to modify that policy, including self-healing repairs. Policy changes are a distinguished,
   human-approved (or higher-authority) transaction.

9. **Diagnostics are a public API.** The repair-loop evidence (§5) shows the loop's bandwidth is the
   verifier's error message. Sema's compiler should emit structured diagnostics — failing span, expected
   contract, involved types, knowledge-graph neighborhood, suggested-fix schema — as a stable,
   machine-consumable format. This is simultaneously the self-healing input, the LSP payload, and the
   "LLM-consumable language description" of brief §6.

10. **`monitor` is Sema's green field.** Nineteen of twenty mechanisms in the table have harness
    precedents to absorb; runtime distribution tracking has none in any coding harness surveyed.
    That is both an originality claim for the brief's §3.6 and a risk flag: no prior art means no
    borrowed design — it needs its own research track (drift statistics, compile-time distribution
    capture, alarm semantics).

---

## Sources

**Papers**
- SWE-agent: Agent-Computer Interfaces Enable Automated Software Engineering — https://arxiv.org/abs/2405.15793 (ablations extracted from the PDF)
- AlphaCodium: Code Generation with Flow Engineering — https://arxiv.org/abs/2401.08500
- Teaching Large Language Models to Self-Debug — https://arxiv.org/abs/2304.05128
- Agentless: Demystifying LLM-based Software Engineering Agents — https://arxiv.org/abs/2407.01489
- XGrammar: Flexible and Efficient Structured Generation — https://arxiv.org/abs/2411.15100
- Efficient Guided Generation for LLMs (Outlines) — https://arxiv.org/abs/2307.09702
- Let Me Speak Freely? Format Restrictions vs. Reasoning — https://arxiv.org/abs/2408.02442
- Think Inside the JSON: Strict Schema Adherence via RL — https://arxiv.org/pdf/2502.14905

**Vendor docs & reports**
- Claude Code hooks reference — https://code.claude.com/docs/en/hooks
- Claude Code memory (CLAUDE.md / rules / auto memory) — https://code.claude.com/docs/en/memory
- Claude Code skills — https://code.claude.com/docs/en/skills ; subagents — https://code.claude.com/docs/en/sub-agents
- Codex agent approvals & security — https://developers.openai.com/codex/agent-approvals-security
- OpenAI Structured Outputs announcement — https://openai.com/index/introducing-structured-outputs-in-the-api/
- Cognition: SWE-bench technical report (Devin) — https://cognition.com/blog/swe-bench-technical-report
- Anthropic: Raising the bar on SWE-bench Verified — https://www.anthropic.com/research/swe-bench-sonnet
- Cursor rules — https://cursor.com/docs/context/rules
- OpenCode LSP — https://opencode.ai/docs/lsp/
- Aider lint/test loop — https://aider.chat/docs/usage/lint-test.html
- Model Context Protocol — https://modelcontextprotocol.io ; AGENTS.md convention — https://agents.md

**Code read (via shallow clones of the upstream repos, since removed)**
- Aider repo map — [aider/repomap.py](https://github.com/Aider-AI/aider/blob/main/aider/repomap.py)
- Codex sandboxing — [codex-rs/sandboxing/](https://github.com/openai/codex/tree/main/codex-rs/sandboxing) (Seatbelt `.sbpl`, bwrap, landlock) and execpolicy — [codex-rs/execpolicy/README.md](https://github.com/openai/codex/blob/main/codex-rs/execpolicy/README.md)
- SWE-agent lint-gated edit — [tools/windowed_edit_linting/bin/edit](https://github.com/SWE-agent/SWE-agent/blob/main/tools/windowed_edit_linting/bin/edit)
- mini-swe-agent — https://github.com/SWE-agent/mini-swe-agent
- llguidance — https://github.com/guidance-ai/llguidance

**Local (Cortex workspace)**
- Shared instructions — [../../../.agents/instructions.md](../../../.agents/instructions.md)
- Rules — [../../../.agents/rules/verification-gate.md](../../../.agents/rules/verification-gate.md), [hook-safety.md](../../../.agents/rules/hook-safety.md), [problem-response.md](../../../.agents/rules/problem-response.md), [security-hardening.md](../../../.agents/rules/security-hardening.md), [INDEX.md](../../../.agents/rules/INDEX.md)
