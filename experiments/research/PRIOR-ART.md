# Prior Art — Context Compaction & Tool Calling in Coding-Agent Harnesses

> **Topic:** How production coding-agent harnesses handle (A) long-context compaction and (B) tool
> calling / MCP — distilled into concrete, adoptable mechanics for a language runtime that wants to
> make this machinery *native* rather than bolt it on.
> **Audience:** implementers. Favors algorithm names, constants, data shapes, and failure-handling
> over prose.
> **Date:** 2026-07-08. Sources fetched on this date; code citations link upstream.
> **Tags:** **[verified]** = read directly (official docs, or source on the named branch);
> **[reverse-engineered]** = decompiled-source blog / community RE, not a vendor doc — treat cautiously;
> **[inference]** = author's reasoning. Numbers without a `[verified]` source are RE and flagged.

---

## PART A — Long-Context Compaction

### A.1 Comparison table

| Harness | Trigger | Token counting | Chunking / what is preserved | What is dropped | Recovery on overflow / error |
|---|---|---|---|---|---|
| **OpenCode** (sst/opencode) [verified: source, `dev` branch] | **Absolute headroom**, not a %: compact when `estimate(system+messages+tools) > context − max(output, buffer)`, `buffer = DEFAULT_BUFFER = 20_000` tok. Older path `isOverflow`: `count ≥ context − ~20K`. **The circulating "75%" is NOT in the source.** | **char/4 heuristic only** for the trigger: `Math.round(JSON.stringify(v).length / 4)`. No tiktoken. Live running total uses provider-reported `usage` (input/output/cache) when available. | Keep newest turns verbatim up to `DEFAULT_KEEP_TOKENS = 8_000` (walks backward, splits a boundary message mid-string at the exact budget). Older turns → one structured summary in a fixed `SUMMARY_TEMPLATE` (Objective / Important Details / Work State{Completed,Active,Blocked} / Next Move / Relevant Files). Summary is **incremental**: prior summary fed as `<previous-summary>` and updated. `skill` tool outputs protected from pruning. | Older history → summary. Tool outputs truncated to `TOOL_OUTPUT_MAX_CHARS = 2_000` before summarizing. Media (image/PDF/file) → text placeholders `[Attached {mime}: {name}]`. Separate `prune` step clears stale tool outputs, protecting newest `PRUNE_PROTECT = 40_000` tok, only if prunable mass > `PRUNE_MINIMUM = 20_000`. | **Compact/strip-then-replay-once.** On real overflow: clone last non-compaction user msg, strip its media, restart turn from the fresh summary. If still too big → `ContextOverflowError` with a distinct message, `finish="error"`, stops cleanly (never silently drops state). Summary LLM call failure → returns `false` (no partial summary committed). No infinite retry of the oversized request. |
| **Claude Code** [verified: behavior/errors; **[reverse-engineered]**: constants] | Auto-compact **ON by default** (`DISABLE_AUTO_COMPACT` to turn off). **Exact % not documented.** RE source: threshold ≈ `context − max_output − 13K buffer` ≈ **~84% (167K/200K)**; other RE says 87–90%. **The popular "95%" is unverified.** | `/context` shows live breakdown (system/tools/memory/messages); `/usage` computed locally. MCP tool defs **deferred** (names only until first use). Prompt caching avoids re-billing prefix. | Full compaction → structured `<summary>` (RE: 9 sections incl. All User Messages, Files/Code, Errors/Fixes, Pending Tasks, Current Work). **Rehydration** (RE): re-read ≤5 recently-used files (50K budget, 5K/file), re-inject skills (5K each, 25K total), todo/plan state, deferred tools. CLAUDE.md is base context, not summarized away. | The `<analysis>` reasoning block (generated then stripped), full original messages, verbose tool results, images→`[image]`, docs→`[document]`. | Documented failure: `/compact` can deadlock when the window is already full (summary can't fit) → "Esc twice to step back, then /compact" or `/clear`+`/resume`. RE: `MAX_CONSECUTIVE_AUTOCOMPACT_FAILURES = 3`, ≤3 retries. 1M→200K auto-recompact on plan limit (v2.1.172+). Summarizer runs on a *smaller* model → can fail below the primary's window. |
| **Claude Code — microcompaction cascade** [reverse-engineered] | Runs **before** full compaction to reclaim space cheaply. | — | **L0 large-result offload:** a tool result > **50,000 chars** (`DEFAULT_MAX_RESULT_SIZE_CHARS`) is **written to disk, only ~2KB preview + path kept**; model can re-`Read` (Read tool exempted). Aggregate ~200K char cap. **L1 cached microcompact:** delete old tool results via server-side `cache_edits` w/o busting prompt cache. **L2 time-based:** on cold cache (>60min) clear old tool results + thinking (keep ≥1). **L3 session notes:** background agent maintains a markdown notes file (12K tok) → free summary. | Old tool results / thinking blocks. | Cascade degrades gracefully L0→L4 before the expensive LLM summarization. |
| **OpenAI Codex CLI** [verified: config keys; **[reverse-engineered]**: values] | **Absolute-token** `model_auto_compact_token_limit` (unset = model default). **Hard 90% clamp** since v0.100.0: `context_limit = context_window*9/10`, effective `= min(user_limit, context_limit)` — values >90% silently ignored. Fires **pre-turn** and **at tool-loop boundaries**. RE default `180000` on a 200K window. | `model_context_window` config; `tool_output_token_limit` caps a single tool result in history (RE ~16000). | **Two paths:** (1) **server-side** `POST /v1/responses/compact` → opaque AES-encrypted "compaction item" passed back verbatim; (2) **local** → summarization prompt + plaintext `_summary`. Survivors (RE): **one summary msg + ~20,000 tok of most recent user messages**. Custom `compact_prompt` affects local path only. | "Everything else — previous assistant responses, tool-call results, earlier file contents — discarded." **Summarize-then-discard (lossy), NOT drop-oldest-turn.** | **Session persisted to disk** as `rollout-*.jsonl` under `~/.codex/sessions/YYYY/MM/DD/` (full transcript). `codex resume [--last]` restores. Retries: `stream_max_retries=5`, `request_max_retries=4`, `stream_idle_timeout_ms=300000` (5min), exponential backoff. Compacts **before** the hard limit to avoid the raw API error; no graceful compact-then-retry on an already-overflowed window (RFC #8573 exists because summarization fails at capacity). Known: recursive summarization loss / "compaction death spiral". |

Sources — OpenCode: [compaction.ts (core)](https://github.com/sst/opencode/blob/dev/packages/core/src/session/compaction.ts) · [overflow.ts](https://github.com/sst/opencode/blob/dev/packages/opencode/src/session/overflow.ts) · [compaction.ts (opencode)](https://github.com/sst/opencode/blob/dev/packages/opencode/src/session/compaction.ts) · [token.ts](https://github.com/sst/opencode/blob/dev/packages/core/src/util/token.ts) · [transform.ts](https://github.com/sst/opencode/blob/dev/packages/opencode/src/provider/transform.ts). Claude Code: [costs](https://code.claude.com/docs/en/costs) · [errors](https://code.claude.com/docs/en/errors) · [SDK auto-compaction cookbook](https://platform.claude.com/cookbook/tool-use-automatic-context-compaction) · RE: [finisky](https://finisky.github.io/en/claude-code-context-compaction/) · [harrisonsec](https://harrisonsec.com/blog/claude-code-context-engineering-compression-pipeline/). Codex: [config-reference](https://developers.openai.com/codex/config-reference) · [compaction API](https://developers.openai.com/api/docs/guides/compaction) · [90% clamp #11805](https://github.com/openai/codex/issues/11805) · RE: [danielvaughan](https://codex.danielvaughan.com/2026/03/31/codex-cli-context-compaction-architecture/).

### A.2 General RAG/agent chunking & summarization vocabulary [verified: LangChain source/docs]

- **`RecursiveCharacterTextSplitter`** — try separators in order `["\n\n", "\n", " ", ""]`: split on the first that occurs; any piece still > `chunk_size` **recurses on the remaining finer separators**; `""` (per-char) guarantees termination; adjacent good splits merged back up to `chunk_size`. Defaults `chunk_size=4000` **chars** (footgun: chars not tokens), `chunk_overlap=200`, `keep_separator=True`. Validates `overlap ≤ size`. [character.py](https://github.com/langchain-ai/langchain/blob/master/libs/text-splitters/langchain_text_splitters/character.py) · [base.py](https://github.com/langchain-ai/langchain/blob/master/libs/text-splitters/langchain_text_splitters/base.py). Use `.from_tiktoken_encoder(...)` for structural separators + token-accurate sizing.
- **`TokenTextSplitter`** — splits on the tokenizer stream (units = tokens); use `cl100k_base` (GPT-4) / `o200k_base` (GPT-4o). Use token-based when the hard limit is a context window; recursive-char for structural fidelity.
- **`SemanticChunker`** — sentence split `r"(?<=[.?!])\s+"`, combine each with `buffer_size=1` neighbors, embed, `distance = 1 − cosine_sim` between consecutive groups, split where distance exceeds a threshold. `breakpoint_threshold_type`: `percentile`/**95** (default), `standard_deviation`/**3**, `interquartile`/**1.5**, `gradient`/**95**. [SemanticChunker](https://python.langchain.com/api_reference/experimental/text_splitter/langchain_experimental.text_splitter.SemanticChunker.html). **Sentence-window** (LlamaIndex, `window_size=3`): node = one sentence for retrieval, metadata carries the window for generation (small-to-large).
- **Overlap:** 10–20% of `chunk_size` is the baseline (LangChain's 200/4000 = 5% is low); mechanism = retain the tail `chunk_overlap` units as the head of the next chunk. [Databricks guide](https://community.databricks.com/t5/technical-blog/the-ultimate-guide-to-chunking-strategies-for-rag-applications/ba-p/113089).
- **The four combine-documents strategies** [LangChain summarization](https://python.langchain.com/docs/tutorials/summarization/):
  - **`stuff`** — concat all → **1 LLM call**. Cheapest, most coherent; fails when it doesn't fit. *Default when it fits.*
  - **`map_reduce`** — summarize each chunk in **parallel** (map), then summarize the summaries (reduce), **recursively collapsing** if intermediates overflow. Scales/unbounded; loses cross-chunk context.
  - **`refine`** — **sequential**: `summary = f(summary, next_chunk)`. Best for ordered/narrative; slowest (no parallelism).
  - **`map_rerank`** — score each chunk, **return the single best-scored chunk's answer** (`sorted(..., -rank)[0]`). Extractive QA, **NOT synthesis**. [map_rerank.py](https://github.com/langchain-ai/langchain/blob/master/libs/langchain/langchain_classic/chains/combine_documents/map_rerank.py).
  - Heuristic: `stuff` if it fits → `map_reduce` for speed/scale → `refine` for ordered quality → `map_rerank` only for single-chunk extraction.
- **Sliding window + running summary** (`ConversationSummaryBufferMemory`, the pattern every harness re-implements): `max_token_limit=2000` default; on save, `prune()` = **while over limit, pop the *oldest* message** and fold it into `moving_summary_buffer` via an LLM `predict_new_summary(pruned, old_summary)`; load returns `[rolling summary] + [last N turns verbatim]`. Summarize only the overflow, not the whole history every turn. [summary_buffer.py](https://github.com/langchain-ai/langchain/blob/master/libs/langchain/langchain_classic/memory/summary_buffer.py).

### A.3 Tokenization robustness [verified]

- **tiktoken ≈ 0.2% error; chars÷4 ≈ 27.8% error; words×1.3 ≈ 16.4%.** English rule of thumb ~1 tok ≈ 4 chars ≈ 0.75 words. [Galileo](https://galileo.ai/blog/tiktoken-guide-production-ai).
- chars/4 **breaks worst on exactly a coding agent's payloads**: source code (punctuation/indent/camelCase), non-English (~1.4× in Korean), and JSON (pretty-print vs TSV moved cost ~62%). [jangwook JSON experiment](https://jangwook.net/en/blog/en/llm-token-cost-data-format-experiment/).
- **Error asymmetry:** under-shoot → overflow/silent truncation (**dangerous**); over-shoot → wasted budget (**safe**). So: (1) count with the real tokenizer when available (tiktoken for OpenAI; the provider count-tokens API for Claude — tiktoken is not accurate for non-OpenAI); (2) treat heuristics as an **upper bound** (bias to chars/3 or a fudge multiplier) for "will it fit?" checks; (3) reserve a safety margin — pack to 80–90% of the window, never 100%, to absorb estimator error + output tokens.

### A.4 The 3–5 strategies worth adopting

1. **Absolute-headroom trigger, not a magic percentage.** Both OpenCode and Codex converge on `compact when estimate > context − reserve`, where `reserve = max(max_output_tokens, fixed_buffer)` (OpenCode `buffer=20K`; Codex a 90% clamp; Claude `context − max_output − 13K`). This automatically scales with the model's window and reserves output space. Adopt this; expose the buffer as config.
2. **Keep-recent-verbatim + summarize-the-rest, with an *incremental*, *templated* summary.** Walk history backward, keep the newest N tokens (OpenCode 8K, Codex ~20K) exact for tool-call fidelity; collapse the rest into a fixed-section markdown summary; on the next compaction, *update* the prior summary rather than re-summarize from scratch (avoids Codex's recursive-loss "death spiral"). Force a schema (Objective / State{done,active,blocked} / Next / Files) and mandate preserving exact paths, symbols, commands, error strings.
3. **A cheap microcompaction tier before the LLM tier.** Claude Code's biggest win: reclaim space *without an LLM call* first — offload oversized tool results to disk (keep a preview + a re-readable reference), clear stale tool outputs/thinking, maintain running notes in the background. Only fall to full LLM summarization as a last resort. This is cheaper, faster, and cache-friendly.
4. **Compact/strip-then-replay-once on overflow, and never silently lose state.** On a real context error: strip media → replay the original user turn against a fresh summary; if that still overflows, fail with a *typed error* (not a crash, not a silent drop). Persist the full transcript to disk (Codex `rollout-*.jsonl`) so a crash or a failed compaction is always recoverable via resume.
5. **Real tokenizer with a safe-fallback heuristic and a margin.** Count with the true tokenizer when present; fall back to a *conservative* char/token estimate (upper bound) when not; always keep an 80–90% pack ceiling. Never let a bad estimate throw — clamp and degrade.

---

## PART B — Tool Calling & MCP

### B.1 The common-denominator tool model [verified across providers]

Every format shares: a **named tool** (stable string), a **JSON-Schema parameter spec**, an up-front **tool declaration list**, a **call carrying name + arguments**, a **result carrying a correlation id + content (+ optional error flag)**, a **call-vs-answer choice control**, and the **agentic loop**. Minimal abstraction that captures all of them:

```
Tool       { name, description, json_schema }
ToolCall   { id, name, args: object }          // normalize away string-vs-object
ToolResult { call_id, content, is_error }
choice ∈ { auto, required/any, none, named }
```

### B.2 Per-provider format differences [verified]

| Provider | Declaration | Call shape | Result shape | Choice control | Notes |
|---|---|---|---|---|---|
| **OpenAI** ([docs](https://developers.openai.com/api/docs/guides/function-calling)) | `tools:[{type:"function",function:{name,description,parameters:JSONSchema,strict?}}]` | assistant `tool_calls:[{id,type:"function",function:{name, **arguments: JSON STRING**}}]` | **separate message** `{role:"tool", tool_call_id, content}` | `tool_choice`: `"auto"`/`"required"`/`"none"`/`{type:"function",name}` | `arguments` is a **string** (must parse). Parallel on by default; `parallel_tool_calls:false` to force ≤1. Responses API: `function_call` item + `function_call_output{call_id,output}`. |
| **Anthropic** ([docs](https://platform.claude.com/docs/en/docs/build-with-claude/tool-use)) | flat `tools:[{name,description, **input_schema**:JSONSchema}]` (no `function` wrapper) | assistant **content block** `{type:"tool_use", id, name, **input: OBJECT**}`; `stop_reason:"tool_use"` | **content block in a `user` msg** `{type:"tool_result", tool_use_id, content, is_error}` | `tool_choice`: `{type:"auto"}`/`{type:"any"}`/`{type:"tool",name}`/`{type:"none"}`; `disable_parallel_tool_use` | `input` is an **object**. First-class `is_error`. Server tools (`web_search`) run Anthropic-side w/ versioned `type`. |
| **Hermes / Nous** ([repo](https://github.com/NousResearch/Hermes-Function-Calling)) | ChatML; `<tools>[OpenAI-style defs]</tools>` in system | `<tool_call>{"name":..,"arguments":OBJECT}</tool_call>` | `tool` role turn `<tool_response>{...}</tool_response>` | prompt-driven | XML-ish tags inside ChatML; **name-matched** (no id). One call per block (repeatable). |
| **Qwen / qwen-agent** ([docs](https://qwen.readthedocs.io/en/latest/framework/function_call.html)) | Hermes `<tools>`; template in `tokenizer_config.json` | Hermes `<tool_call>{name,arguments}` | OpenAI-mode `{role:"tool",tool_call_id}` or native `{role:"function",name}` | vLLM `--enable-auto-tool-choice --tool-call-parser hermes` | Hermes convention; framework surface presents OpenAI-shaped objects (arguments string). |
| **Mistral** ([docs](https://docs.mistral.ai/cookbooks/concept-deep-dive-tokenization-tool_calling)) | `[AVAILABLE_TOOLS]…[/AVAILABLE_TOOLS]` (control tokens) | `[TOOL_CALLS] [{name,arguments:OBJECT,id}]` | `[TOOL_RESULTS] {content,call_id} [/TOOL_RESULTS]` | maps to OpenAI messages | Single **control tokens**, not strings; spacing significant (Tekken). `id`=`call_id`. |
| **Llama 3.1–3.3** ([format](https://github.com/meta-llama/llama-models/blob/main/models/llama3_3/prompt_format.md)) | built-ins via `Environment: ipython` + `Tools: …`; custom = OpenAI-style defs | built-in: `<\|python_tag\|>brave_search.call(...)<\|eom_id\|>`; custom: `{"type":"function","name",**"parameters"**:OBJECT}` | tool output in an **`ipython`** role turn | prompt-driven | Field is **`parameters`** not `arguments`. Distinct built-in DSL vs custom JSON. |
| **GGUF / llama.cpp** ([docs](https://github.com/ggml-org/llama.cpp/blob/master/docs/function-calling.md)) | OpenAI `tools` at `POST /v1/chat/completions` | OpenAI `tool_calls` (intended `arguments` **string**; bug #20198 sometimes object) | OpenAI `{role:"tool",tool_call_id}` | OpenAI `tool_choice`; `parallel_tool_calls` off by default | **`--jinja`** drives the model's embedded `chat_template` → renders one OpenAI request into each family's native tokens. Per-family parsers (Llama/Hermes/Qwen/Mistral/…); Generic fallback if unrecognized. |

**Key normalizations a runtime must perform:** (1) `arguments` string (OpenAI/llama.cpp/Qwen-fw) vs object (Anthropic/Hermes/Mistral) vs `parameters` (Llama) → one object field; (2) separate messages (OpenAI/Mistral) vs content blocks in assistant+*user* turns (Anthropic/Hermes) → one internal message model; (3) correlation key `tool_call_id`/`tool_use_id`/`call_id`/name-match → one `id`; (4) `is_error` (Anthropic only) vs error-as-content → one error flag; (5) tool-choice vocab `required`(OpenAI) vs `any`(Anthropic); (6) control tokens vs XML tags vs pure JSON → the `chat_template` (shipped in GGUF/HF) is the bridge for local models.

### B.3 MCP tool lifecycle [verified: spec]

Stateful JSON-RPC 2.0 session. Ordered handshake ([lifecycle](https://modelcontextprotocol.io/specification/2025-03-26/basic/lifecycle)):
`initialize` (request; MUST be first; `protocolVersion`+`capabilities`+`clientInfo`) → server echoes/negotiates `protocolVersion` + returns `capabilities`+`serverInfo` → client `notifications/initialized` → `tools/list` → `tools/call`.

- **Tool object** (from `tools/list`, [2025-06-18 tools](https://modelcontextprotocol.io/specification/2025-06-18/server/tools)): `name` (req), `title?`, `description`, `inputSchema` (JSON Schema), `outputSchema?`, `annotations?` (**untrusted unless trusted server**). Pagination via `cursor`→`nextCursor`.
- **`tools/call`:** req `{name, arguments:object}`; result `{content:[...], isError:bool}` (+ `structuredContent?`). Content blocks: `text`, `image`, `audio`, `resource_link` (URI ref — the built-in **store-and-reference** for large payloads), embedded `resource`.
- **Registration into a model's tool set:** call `tools/list`, map each MCP Tool → provider schema (`name`→name, `description`→desc, `inputSchema`→`parameters`/`input_schema`); aggregate all servers into one toolkit. **Namespacing is mandatory** — MCP's tool namespace is flat with no required prefix, so two servers' `search` collide; prefix client-side (`slack.search` vs `atlassian.search`); also a security concern (a malicious server can shadow a trusted name). [collisions](https://www.letsdodevops.com/p/fixing-mcp-tool-name-collisions-when).
- **Transports:** **stdio** (subprocess; newline-delimited JSON on stdin/stdout, no embedded newlines; stderr for logs) — prefer for local. **Streamable HTTP** (single endpoint, POST+GET; server replies `application/json` one-shot **or** `text/event-stream` SSE; `Mcp-Session-Id` header; SSE `id`+`Last-Event-ID` for resumability; `MCP-Protocol-Version` header). Legacy HTTP+SSE deprecated.
- **Two error channels:** protocol-level JSON-RPC `error{code,message}` (unknown tool `-32602`, malformed args, version mismatch) vs **tool-execution error = a *successful* result with `isError:true`** and the failure text in `content` — so the model sees and reacts to it. Don't conflate them.
- **Dynamic tools:** if `tools.listChanged:true`, server emits `notifications/tools/list_changed` → client re-runs `tools/list`.

### B.4 The canonical agent loop with guardrails [verified]

```
loop:
  resp = model(messages, tools, tool_choice)
  if resp has no tool calls: return resp            # terminal (end_turn / final message)
  for each call in resp.tool_calls (parallel where safe):
      result = execute(call)                          # id-matched, timed, truncated
      append ToolResult{call_id: call.id, ...}
  append assistant turn + all tool results
  if ++iterations > MAX: stop("iteration cap"), report state
```

- **Exit:** model returns a final answer with no tool calls (Anthropic `stop_reason ∈ {end_turn,max_tokens,stop_sequence,refusal}`; OpenAI: output is a `message` not a function call).
- **Hard iteration cap is mandatory.** Reference points: **LangGraph `recursion_limit` default = 25** (raises `GraphRecursionError`) [docs](https://docs.langchain.com/oss/python/langgraph/errors/GRAPH_RECURSION_LIMIT); OpenAI Agents SDK `max_turns`→`MaxTurnsExceeded`; LangChain `ToolCallLimitMiddleware` (`thread_limit`/`run_limit`, `exit_behavior` default `continue`).
- **Loop / no-progress detection:** track recent calls; if the same tool + **identical arguments** repeats, bail with a diagnostic. Illustrative wild thresholds: `exact_failure:5`, `same_tool_failure:8`, `idempotent_no_progress:5` (a broken tool was called **400× in 5 min**). [loop engineering](https://datasciencedojo.com/blog/agentic-loops-explained-from-react-to-loop-engineering-2026-guide/).
- **Per-tool timeout:** MCP says set a per-request timeout, send a cancellation on expiry, MAY reset on progress notifications, MUST enforce a max.
- **Parallel calls:** execute concurrently, return **ALL** results before re-invoking; **every result must carry its call id** (Anthropic `tool_use_id`, OpenAI `tool_call_id`/`call_id`); correctness is by id, not order. **Practical rule:** parallelize read-only tools (read/grep/glob), **serialize** side-effecting ones (edit/write/bash). Reasoning models often emit dependent sequential calls that can't be parallelized.
- **Truncating huge results:** placeholder-marker clear (LangChain `ClearToolUsesEdit`: replace old outputs with `"[cleared]"`, keep newest `keep=3`, fire at `trigger=100000` tok); summarize (`SummarizationMiddleware`, keep `("messages",20)`); or **store-and-reference** — return an MCP `resource_link` / write to disk + keep a preview (Claude Code's 50K-char offload). Detect `stop_reason:"max_tokens"` on the *model's* output and append an "incomplete" notice.

---

## Gap List — what a robust implementation needs that a naive one misses

- **Never crash on a bad token estimate.** Count with the real tokenizer when present; else a *conservative upper-bound* heuristic (chars/3, not chars/4 — chars/4 under-counts code/JSON by ~28%). Clamp and degrade, never throw. Keep an 80–90% pack ceiling to absorb estimator error + output tokens.
- **Trigger compaction on absolute headroom, not a hardcoded %.** `estimate > context − max(max_output, buffer)`. The "95%" folklore is wrong even for Claude Code (RE says ~84–90%).
- **Reserve output space before deciding to compact.** Subtract `max_output_tokens` (plus a fixed buffer) from the window — otherwise you compact too late and the response itself overflows.
- **Recover when a *tool result* exceeds remaining budget** — truncate with an explicit marker (head+tail or `[cleared]`/`[truncated]`), or offload to disk and keep a preview + re-readable reference (MCP `resource_link`). Don't inline a 500KB blob and blow the window.
- **Cap tool-call iterations** (≈25) AND detect no-progress loops (same tool + identical args) — a broken tool otherwise burns the budget in a tight loop.
- **Cheap microcompaction before LLM summarization.** Clear stale tool outputs / thinking, offload big results, keep background notes — reclaim space without an LLM call and without busting the prompt cache.
- **Incremental, templated summaries — never re-summarize from scratch.** Feed the prior summary in and update it; a fixed schema prevents drift. Naive re-summarization compounds loss (Codex's "compaction death spiral").
- **Compact-then-replay-once, then fail *typed*.** Strip media → replay the original turn → if still overflowing, raise a typed `ContextOverflowError`; never silently drop the user's request or corrupt the session.
- **Persist the full transcript to disk** (`rollout-*.jsonl` style) so a crash, a stream drop, or a failed compaction is recoverable via resume — don't hold conversation state only in memory.
- **Retry policy for streams vs requests, with backoff** (Codex: `stream_max_retries=5`, `request_max_retries=4`, 5-min idle timeout) — and parse provider retry-after hints, but never infinitely retry an oversized request (compact first).
- **The summarizer may run on a smaller model** with a smaller window than the primary — size the summary input to *its* limit, or compaction fails below the primary's window (a real Claude Code bug).
- **Normalize tool wire formats behind one internal model** — arguments string↔object, `parameters`↔`arguments`↔`input`, separate-message↔content-block, `tool_call_id`↔`tool_use_id`↔`call_id`, `is_error`↔error-as-content. Parse OpenAI's `arguments` string defensively (it can be malformed JSON).
- **Namespace MCP tools per server** (flat namespace → collisions + shadowing attack) and dedup identical schemas before handing the toolset to the model.
- **Separate the two MCP error channels** — protocol JSON-RPC `error` (fail the call) vs `isError:true` result (surface to the model to react). Refresh tools on `notifications/tools/list_changed`.
- **Match every parallel tool result to its call id** and return them all before re-invoking; parallelize read-only tools, serialize side-effecting ones to avoid races.
- **Protect load-bearing content from pruning** (skill outputs, the newest turn, todo/plan state) and re-hydrate essentials after compaction (recently-used files, active skills) rather than leaving the model amnesiac.

---

### Verifiability note

**[verified]** = official docs or source on the named branch/spec: all OpenCode constants (source), Claude Code auto-compact existence + error flows + config, Codex config keys + retry defaults + the 90% clamp + rollout persistence, all tool-calling wire shapes, the full MCP spec, LangChain splitter/chain/memory source. **[reverse-engineered]** (treat cautiously — decompiled-source blogs, not vendor docs): Claude Code's exact auto-compact % (the popular "95%" is **unverified**; RE clusters ~84–90%), the microcompaction cascade constants (50K char offload, 5-layer names), Codex's per-model defaults (180K) and the 20K recent-message survivor buffer. OpenCode's circulating "75%" threshold is **not in the source** and should not be cited.

---

## Sema implementation status vs. this prior art (2026-07-08)

How the Sema runtime (`stream` §5.37, robustness §5.40, `tools` §5.41) maps to the
gap list above. **Done** = implemented + tested; **Partial** = working core, noted
limits; **Future** = designed, not built.

| Prior-art requirement | Sema status |
|---|---|
| Streaming fold + incremental (not from-scratch) summary | **Done** — `stream.fold` keeps an incremental digest (anchor + key terms + recent), never re-summarizes from scratch (avoids the "death spiral") |
| Constant memory over huge input | **Done** — `fold_file` streams from disk, O(window+budget); 2.8M-token book → 127-token digest at 3.4 MB RSS |
| Never crash on a bad token estimate | **Done** — char-safe truncation + saturating/clamped math + `catch_unwind` net; regression-tested on the inputs that panicked |
| Degrade, never silent-drop; surface everything | **Done** — every degradation journaled + stderr; `SEMA_STRICT=1` hard-fails for debug |
| Persist a resumable transcript | **Done (basic)** — the run journal streams to `.sema/journal.jsonl` |
| Keep-recent-verbatim + summarize-the-rest split | **Partial** — the digest is incremental; a separate verbatim-recent tail is not yet a distinct tier |
| Microcompaction cascade (offload huge tool results to disk, keep preview) | **Partial** — tool results are truncated with a marker; disk-offload-with-preview is Future |
| Conservative token count / real tokenizer / 80–90% ceiling | **Partial** — mock uses chars/4; guidance encoded, real-tokenizer wiring is Future |
| Headroom-based trigger (`ctx − max_out − buffer`) | **Future** — applies to a full conversation context manager (not yet a runtime object) |
| Tool schema {name, description, json_schema} | **Done** — introspected from the Sema function (name/params/`sem`-doc) |
| Agent loop (call → exec → feed back → repeat) | **Done** — `tools.run`, model-agnostic `<tool_call>` text protocol |
| Iteration cap | **Done** — `max_steps` (clamped 1–100) |
| Same-tool + identical-args loop detection | **Done** |
| Unknown-tool / tool-error recovery (typed, not crash) | **Done** — logged degradation, error fed back as a tool_result |
| Truncate huge tool results with a marker | **Done** |
| Per-provider format normalization (OpenAI/Anthropic/GGUF) | **Future (adapter designed)** — text protocol is the working default |
| MCP lifecycle (initialize→list→call), namespaced tools | **Done** — real stdio JSON-RPC client; `mcp:`-prefixed names |
| Parallel read-only vs serialized side-effecting calls | **Future** — loop is currently sequential |
| Real model driving the loop (vs mock policy) | **Done** — GGUF via config registry `agent_generate` seam (real-model feature); mock fallback |

**Net:** the robustness bar (no crashes, no silent drops, typed recovery, debug
strictness) is met or exceeded; the tool-calling loop with its core guardrails is
complete; the remaining items (verbatim-recent tier, disk-offload microcompaction,
real-tokenizer counting, per-provider adapters, parallel tool calls, wiring the
real model into the loop) are the next increment, each scoped above.

### Gap-list follow-up (2026-07-08, later)

Implemented since the review above:
- **Persistent MCP sessions** — `mcp.connect`/`call`/`close` reuse one live server
  process (was spawn-per-call). **Done.**
- **Real model driving the loop** — the config registry (`sema.toml [models]
  generate`) wires a real GGUF model on the GPU into the agent loop + compaction
  via the `agent_generate` seam; mock fallback. **Done** (verified end-to-end).
- **Node/TypeScript in-process bridge** — a napi addon mirroring the Python
  extension (`require('./sema.node')`). **Done.**
- **Sema → Python** — `python.call(module, func, args)` reuses Python libraries
  (subprocess v0; embedded-CPython is the next increment). **Done (v0).**

Still future: per-provider tool-format adapters (OpenAI/Anthropic), parallel tool
calls, the verbatim-recent compaction tier + disk-offload microcompaction,
real-tokenizer token counting, embedded-CPython (zero-copy Sema→Python), and the
non-text multimodal model adapters (vision/OCR/STT/TTS weights + towers) — each
plugs into the same config-registry seam that `generate` now proves.
