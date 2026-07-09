# 01 — SymbolicAI: Deep-Dive of Sema's Direct Ancestor

> Research input for the Sema design phase (see [../BRIEF.md](../BRIEF.md), §1 Lineage).
> Method: shallow-cloned and read the actual source of [ExtensityAI/symbolicai](https://github.com/ExtensityAI/symbolicai) (v1.18.0, commit `da28e25`, 2026-06-24) and [ExtensityAI/benchmark](https://github.com/ExtensityAI/benchmark); fetched [arXiv:2402.00854v4](https://arxiv.org/abs/2402.00854). All file references below name modules in those repos. Claims are tagged **[verified]** (read in source/paper) or **[inference]** (my analysis).

---

## 1. What SymbolicAI is

SymbolicAI is a Python neuro-symbolic framework (~13k LoC in the `symai/` core package alone, plus `extended/`, `backend/`, `server/`) that treats LLMs as **semantic parsers** and composes generative and classical computation into "computational circuits." Its paper framing: symbols are the set S = ⋃ₙ Lⁿ over a finite alphabet; expressions are mappings ω: ⊕ᵢ Sᵢ → S′; a neuro-symbolic engine is a function 𝒱: Ω × N × 𝒯 → Σ whose production rules generate new symbols; multi-step processes are the composition 𝒱(ωⱼ,·) ∘ … ∘ 𝒱(ω₀,·), with few-shot examples acting as dynamic domain elements **[verified]** ([paper §formalism](https://arxiv.org/abs/2402.00854)).

The founder-stated purpose matches the brief's thesis exactly: reliability machinery (validation, retry, contracts, tool routing) built *around* a stochastic core — but hosted as an opt-in Python library rather than a language. Everything below catalogs what exists, then what breaks because it is a library.

## 2. The Symbol/Expression core (`symai/symbol.py`, 1244 lines)

**[verified]** `Symbol(Generic[T], metaclass=SymbolMeta)` is the universal value wrapper:

- **Value + metadata.** `_value` holds any Python object (nested Symbols are unwrapped recursively in `_unwrap_symbols_args`); `_metadata` is a dynamic attribute bag (`Metadata` class with `__getattr__`/`__setattr__` on `__dict__`) that carries the lazily computed embedding, errors, and engine outputs.
- **Dual context.** Every symbol carries a `static_context` (set by the subclass author; injected into every prompt built from this symbol) and a `dynamic_context` — a **class-level dict** `Symbol._dynamic_context: ClassVar[dict[str, list[str]]]` keyed by `str(type)`, appended to via `sym.adapt(context)` and reset via `sym.clear()`. This is runtime prompt-conditioning as global mutable state (`symbol.py:231, 824-864`).
- **Dependency graph.** Symbols track `_parent`/`_children`; `__post_init__` scans instance attributes and wires any Symbol-valued fields as children; properties `nodes`, `edges`, `graph`, `root` expose the tree (`symbol.py:278-347, 720-764`). `Expression.__call__` additionally transports every intermediate result to the root's `Linker` metadata (`_root_link`, `symbol.py:796-822`) so a finished circuit can be introspected — the seed of the brief's §3.9 "semantic runtime memory," but held as ad-hoc object references, not a queryable store.
- **Mixin composition via metaclass.** `Symbol.__new__` dynamically creates a new class `SymbolMeta(cls.__name__, (cls, *primitives), {})` mixing in ~22 primitive classes from `symai/ops/primitives.py` (`SYMBOL_PRIMITIVES`), and supports per-instance injected callables. Pickling requires a custom `__reduce__`/`_reconstruct_class` dance because the classes don't exist statically (`symbol.py:350-534`).
- **Syntactic vs semantic projections.** `Symbol(x, semantic=True)` sets `__semantic__`; the properties `.sem` and `.syn` re-wrap a symbol into semantic/syntactic views (`ops/primitives.py:1315-1331`, `CastingPrimitives`). Default is **syntactic** — semantic behavior is opt-in per value.
- **`Expression(Symbol)`** is the lazy computation node: `forward(*args, **kwargs)` must be overridden; `__call__` evaluates it. `Result(Expression)` wraps raw engine payloads in `Box` for dot access.

## 3. Operator overloading over LLM calls (`symai/ops/primitives.py`, 3254 lines)

**[verified]** `OperatorPrimitives` overloads essentially all Python operators (`==`, `in`, `+`, `-`, `&`, `|`, `^`, `<<`, `>>`, comparisons, negation, …) with a *dual-dispatch* protocol (`__try_type_specific_func`):

1. Try the ordinary type-specific operation first (e.g. real string containment).
2. Only if the symbol (or operand) has `__semantic__` set, route to the neurosymbolic engine via a `core` decorator (e.g. `@core.contains()`, `@core.equals()`); failures of step 1 store the exception in `_metadata._error` and fall through.

Boolean results from an LLM pass through `_probabilistic_bool` with three strictness modes (STRICT exact "true", MEDIUM word-match, TOLERANT fuzzy; `functional.py:42-64`) — an explicit acknowledgment that even booleans are *distributional* readouts. Fuzzy equality (`==`) with a `context` kwarg is prompted through `FuzzyEquals` (`prompts.py`). Arithmetic `+` becomes semantic composition; `&` is prompted as logical conjunction, `|` disjunction, `^` XOR ([docs/source/FEATURES/primitives.md](https://github.com/ExtensityAI/symbolicai/blob/main/docs/source/FEATURES/primitives.md)).

The remaining primitive mixins are a de-facto **catalog of AI-native "stdlib" verbs** (all class names in `ops/primitives.py`): `CastingPrimitives` (`cast/to/ast/str/int/float/bool`, `.sem/.syn`), `IterationPrimitives` (LLM-backed `__getitem__/__setitem__/__delitem__`), `ValueHandling`, `StringHelper`, `ComparisonPrimitives` (`equals`, `contains`, `isinstanceof` — a *semantic* instance check), `ExpressionHandling` (`interpret`), `DataHandling` (`clean/summarize/outline/filter/modify/replace/remove/include/combine`), `Uniqueness`, `PatternMatching` (`rank/extract/correct/translate/choice`), `QueryHandling` (`query/convert/transcribe`), `ExecutionControl` (`analyze/execute/fexecute/simulate/sufficient/list/foreach/stream/ftry`), `DictHandling`, `TemplateStyling` (`template/style`), `DataClustering` (`cluster`), `Embedding` (`embed/similarity/distance/zip`), `IOHandling` (`input/open/save`), `Indexing` (`config/add/get` on vector index), `Persistence`, `OutputHandling`, `FineTuning`.

## 4. The decorator layer: prompts as typed function contracts (`symai/core.py`, 2182 lines)

**[verified]** Every capability is exposed as a decorator over a *stub function whose body is `pass`* — the signature is the contract, the decorator supplies behavior:

```python
@core.equals(context='contextually')
def _func(_, other) -> bool: pass
```

- `few_shot(prompt, examples, constraints, default, limit, pre_processors, post_processors, **kwargs)` is the general form (`core.py:133`); `zero_shot` is `few_shot` with no examples; `prompt()` is raw passthrough. ~60 specialized decorators follow the same shape: `summarize, equals, sufficient, delitem/setitem/getitem, modify, filtering, map, notify, compare, convert, transcribe, style, analyze, correct, translate, rank, replace, include, combine, negate, contains, isinstanceof, startswith, endswith, case, extract, symbolic, formal, interpret, logic, invert, simulate, code, outline, unique, clean, compose, foreach, dictionary, listing, query, expand, search, opening, embed, cluster, draw, text_vision, ocr, speech_to_text, text_to_speech, output, scrape, userinput, execute, index, command, register, tune, caption` (`core.py` symbol list).
- Each decorator carries **default few-shot example sets** (`symai/prompts.py`, 1327 lines: `FuzzyEquals`, `LogicExpression`, `SimulateCode`, `GenerateCode`, `ExceptionMapping`, …) and default **pre/post-processors** (`pre_processors.py` builds the prompt string from the `Argument`; `post_processors.py` strips/parses output — e.g. `SplitPipePostProcessor`, `TakeLastPostProcessor` for `simulate`).
- An `Argument` object (`core.py:52`) merges decorator kwargs with call-site kwargs and exposes ~20 reserved execution properties (`raw_input/raw_output/return_metadata/logging/verbose/self_prompt/truncation_percentage/response_format/payload/template_suffix/...`).

**[inference]** This is a *prompt-as-signature* ABI: name, docstring, typed return annotation, examples, processors, constraints — precisely the ingredients Sema's brief wants promoted from decorator-convention into declared syntax (`simulate`, descriptors, contracts).

## 5. Execution pipeline, constraints, casting, retry (`symai/functional.py`, 598 lines)

**[verified]** `EngineRepository.query(engine="neurosymbolic", …)` drives every call:

1. `_apply_preprocessors` builds `processed_input` from the `Argument`.
2. `engine.prepare(argument)` then `engine.executor_callback(argument)` executes the model call.
3. `_apply_postprocessors` runs post-processors, then `_cast_return_type` coerces the raw string to the annotated return type — `bool` via probabilistic matching, collections via `ast.literal_eval` (`_cast_collection_response`), Pydantic models via construction; **generic typing annotations are rejected by a runtime `assert "typing" not in str(return_constraint)`** (`functional.py:192-194`).
4. **Constraint check**: each callable in `constraints` runs on the cast value; violation raises `ConstraintViolationException` (`functional.py:134-140`). `symai/constraints.py` ships exactly one reusable validator: `DictFormatConstraint` (JSON key/type shape check).
5. **Retry/fallback**: `trials`-loop; on final failure `_execute_query_fallback` calls the decorated stub *with `error` and `stack_trace` kwargs* so the user function can implement a fallback, else returns `default`, else re-raises (`functional.py:212-235`).

Separately, `core_ext.py` provides `@retry` (exponential backoff + jitter), `@cache` (disk/in-memory memoization of engine results), `@bind` (reach into an engine attribute, e.g. `max_context_tokens`), `@error_logging`, `@deprecated`, and a **process-pool `@parallel`** decorator (`core_ext.py:30-98, 220`).

## 6. Data contracts: Design-by-Contract over LLM I/O (`symai/strategy.py`, 1217 lines; `symai/models/base.py`, 1114 lines)

**[verified]** The `@contract` class decorator wraps an `Expression` subclass's `forward` with a full validation pipeline (docs: [FEATURES/contracts.md](https://github.com/ExtensityAI/symbolicai/blob/main/docs/source/FEATURES/contracts.md); tests: `tests/contract/test_contract.py`):

- I/O must be `LLMDataModel` (Pydantic `BaseModel` subclass that renders itself as LLM-readable structured text, with `Const` fields validated by a `model_validator`, `LengthConstraint`, `CustomConstraint`); plain Python types are auto-wrapped via `build_dynamic_llm_datamodel` (`models/base.py:1114`).
- Lifecycle: **pre(input) → act (optional mutation) → LLM type-materialization → post(output)**, each stage timed into `_contract_timing`.
- **Semantic remedies**: on `pre`/`post` failure with `pre_remedy=True`/`post_remedy=True`, the failed condition's assertion/exception text is fed to a `TypeValidationFunction` that re-prompts the model to *fix its own output against the JSON schema and the violated conditions* (retry policy: tries=8, exponential backoff, `accumulate_errors` option) — validation failures become corrective prompts (`strategy.py:494-700`).
- **The contract never blocks execution**: if remediation fails, the original `forward` still runs and is expected to return a type-compliant fallback; success/failure is only *recorded* on `self.contract_successful` **[verified]** (contracts.md "Fallback Mechanism"). This is DbC as advice, not enforcement.

## 7. Engines, tools, interfaces (`symai/backend/`, `symai/interfaces.py`, `symai/extended/interfaces/`)

**[verified]** `EngineRepository` is a singleton registry mapping engine ids → `Engine` instances, resolvable per-call (`functional.py:401-`); engines are hot-swappable (`Expression.register`, `command()` to reconfigure at runtime, `DynamicEngine` context in `components.py:1678`). Engine categories on disk (`backend/engines/`): `neurosymbolic` (13 provider engines: Anthropic chat/reasoning, OpenAI chat/reasoning/responses, Gemini, DeepSeek, Groq, Cerebras, HuggingFace, llama.cpp, vLLM, OpenRouter), `embedding` (OpenAI, Gemini, llama.cpp, local), `search` (SerpApi/Perplexity/OpenAI), `symbolic` (**WolframAlpha** as the "symbolic engine"), `formal` (**Lean 4** — local server `symai/server/lean4_fastapi.py` and an `engine_axiom.py`), `ocr`, `drawing` (DALL-E/Flux/Gemini image), `index` (vector DB, qdrant server), `scrape`, `speech_to_text`/`text_to_speech`, `text_vision` (CLIP), `files`, `execute` (Python `exec` of generated code), `userinput`, `output`.

`Interface("wolframalpha")` gives dynamic, config-driven facade loading (`interfaces.py:11-33`); `symai/server/` ships FastAPI servers to self-host llama.cpp/vLLM/qdrant/Lean4 — i.e., **on-device model serving already exists as an option**, but as external processes behind HTTP, not runtime-managed residents. A `BatchEngine` base exists for batched scheduling (`backend/base.py:154`) but is not the default execution path.

## 8. Self-healing lineage: `ftry` / `analyze` / `correct`

**[verified]** `ExecutionControlPrimitives.ftry(expr, retries)` (`ops/primitives.py:2395-2473`) is the framework's self-healing loop: run an expression; on exception, call `sym.analyze(exception=e, payload=[original prompt, original data, generated output])` (an LLM diagnosis), then `code.correct(context=…, exception=e, constraints=…)` to regenerate, then retry — carrying the original constraints forward. `fexecute` = `ftry` around code execution. The `Try(Expression)` component wraps this pattern; `analyze`/`correct` decorators use an `ExceptionMapping` prompt (`prompts.py`). This is the brief's §3.8 loop in miniature — but **string-mediated** (the "semantic context" is whatever text was manually packed into `payload`), without AST/call-graph/provenance access, and repairs live only in the transient value, never written back to source **[inference]**.

## 9. Embedding & distribution machinery — the `monitor` ancestor

**[verified]** `EmbeddingPrimitives` (`ops/primitives.py:2581-2977`):

- `sym.embedding` lazily computes and caches an embedding in `_metadata.embedding`; `Symbol.__array__`/`__buffer__` expose it to NumPy.
- `similarity(other, metric=…)` supports `cosine, angular-cosine, product, manhattan, euclidean, minkowski, jaccard`; `distance(other, kernel=…)` supports `gaussian, rbf, laplacian, polynomial, sigmoid, linear, cauchy, t-distribution, inverse-multiquadric, cosine, angular-cosine, frechet, mmd` — with `calculate_frechet_distance` and `calculate_mmd` implemented in `ops/measures.py`. Distribution-vs-distribution comparison of generative outputs is thus already a library capability, used by the benchmark to score whole trajectories (below). What is missing for the brief's §3.6 `monitor` is only the *lifecycle*: nothing captures a reference distribution at build time or watches drift at runtime **[inference]**.
- `components.Metric` normalizes/aggregates embedding scores over nested symbols (`components.py:364`).

## 10. Composition: computational circuits (`symai/components.py`, 1949 lines)

**[verified]** Circuit combinators, all `Expression`s: `Sequence` (pipe results through sub-expressions), `Parallel` (process-pool over expressions), `Stream` (context-window-aware chunked map, using `@core_ext.bind` to read the engine's `max_context_tokens`), `Try` (ftry wrapper), `Any/All` (boolean aggregation), `Choice` (LLM case-selection), `Lambda`, `Template` (slot-filling), `Function` (ad-hoc prompt-defined callable with `return_type`), `FunctionWithUsage` (token accounting), `Map/Filter(Include/Exclude)`, `Translate`, `Query`, `Outline`, `Clean`, `Execute`, `Convert`, `Embed`, `Cluster`, `Compose`, `FileReader/FileWriter/FileQuery`, `Indexer` (RAG), `SimilarityClassification`, `InContextClassification`, `SelfPrompt`, `MetadataTracker` (usage tracing across engines), `PrimitiveDisabler`, `GraphViz` (render the symbol graph), `ChonkieChunker`. `extended/` adds ~20 task programs (`api_builder`, `solver`, `os_command` — which pipes generated text into `subprocess.run(["bash","-c", …])` — `repo_cloner`, `arxiv_pdf_parser`, `conversation`, `graph`, personas, etc.).

**[verified]** Package ecosystem: `Import("user/repo")` clones a GitHub repo into `~/.symai/packages`, reads `package.json` (`expressions`, `run` entry point, `dependencies` on other symai packages), and loads its `Expression` classes; CLI tools `sympkg` (install/remove/update) and `symrun` (execute a package entry point) (`symai/imports.py`, [FEATURES/import.md](https://github.com/ExtensityAI/symbolicai/blob/main/docs/source/FEATURES/import.md), `pyproject.toml` entry points). **There is no signing, sandboxing, permissioning, or policy layer — installing a package is `git clone` + arbitrary Python import** **[verified]** (`imports.py:93-160`).

## 11. The paper: formal framing and VERTEX (arXiv:2402.00854)

**[verified]** (fetched v4 HTML):

- **Framing.** LLMs as semantic parsers executing tasks from mixed natural/formal-language instruction; in-context learning as function composition; "situation-specific, context-sensitive grammar" via DSL-ish prompt scaffolds rather than a fixed Chomsky-class grammar; domain associations anchored on tokens like `=`.
- **VERTEX score** ("Vector Embedding for Relational Trajectory Evaluation through Cross-similarity"): quality of a *multi-step trajectory* is the time-integral of a distance between generated and reference embedding distributions along the computational graph. Theoretically a Fréchet-distance path integral d(N(mₜ,Cₜ), N(m_{w,t},C_{w,t})); practically approximated by MMD² with a Gaussian kernel over `all-mpnet-base-v2` embeddings, Monte-Carlo discretized, then normalized: s := ∫ min(max(0, (1/z)·MMD̃² − z_rand), 1) dt, where z_rand subtracts the similarity a *random sequence* achieves and z rescales so the reference solution ≈ 1. Failures enter as Bernoulli zeros.
- **Benchmark implementation of that normalization** (read in `benchmark/src/utils.py:normalize_score`): `score·z − z_rand` clipped to [0,1] with `z = 1/max(base_score − rand_score, ε)`; random baselines are `string.printable`, its reverse, and a canned "worthless AI Mockup model" response (`RANDOMNESS` list). Default measure = gaussian-kernel `distance`; Fréchet and MMD variants provided (`utils.py:63-99`).
- **Limitations acknowledged in the paper**: reliance on meaningful string representations; relaxed domain/codomain alignment in composition can introduce type incompatibilities; auxiliary embedding model may miss domain semantics; intermediate failures halt multi-step procedures without robust recovery; hallucination/fallacious reasoning; early-stage sequential-only scheduling — future work named non-sequential planning/scheduling and AST-level structural kernels.

## 12. The benchmark repo (ExtensityAI/benchmark)

**[verified]** Five suites (`src/evals/`, mapped in `src/func.py:BENCHMARK_NAME_MAPPING`) exercising the framework end-to-end against GPT-3.5/4 Turbo, Gemini 1.0/1.5 Pro, LLaMA-2 13B / LLaMA-3 8B/70B, Mistral 7B, Zephyr 7B (llama.cpp client engine for local models; a `MockupEngine` produces the random baseline):

1. **`eval_in_context_associations`** — zero/few-shot association and operator-overloading correctness (e.g. adding `Symbol("two hundred and thirty four") + 7000`).
2. **`eval_multimodal_bindings`** — tool classification/routing across WolframAlpha, search, OCR, scraping.
3. **`eval_program_synthesis`** — LaTeX templating, API-call code generation, building symai `Expression`s; **code is scored both by conversational-embedding similarity and by an AST measure** using `parso` parse trees with a random-AST baseline (`eval_program_synthesis.py:43-55`) — an early "semantic diff" of programs.
4. **`eval_logic_components`** — SymPy factorization, AND/OR/XOR logic expressions, custom DSL extraction from natural-language puzzles, **Z3 theorem proving**.
5. **`eval_computation_graphs`** — the VERTEX protocol: a `SequentialScheduler` unfolds a goal into a plan (`PlanGenerator` from a plan template), a `TaskExtractor` picks next tasks, a `ToolKit` picks/applies tools, `Memory` (sliding window + optional vector index) carries state; the `Evaluator` scores predicted plan vs expected plan, predicted interface pick, predicted next-task pick, and per-step execution — each normalized against random baselines, streamed into an `Aggregator` via a `| aggregate.metric` operator idiom (`eval_computation_graphs.py:303-357`). Notably: after scoring the *predicted* step, execution continues from the *expected* result, isolating per-stage capability from error compounding **[verified]** (`_execute` note "we use the ideal result to continue").

**[inference]** The benchmark's most transferable ideas for Sema: (a) trajectory-level distributional scoring with explicit random-baseline calibration; (b) scoring plans/tool-choices/type-conformance as separate channels; (c) teacher-forced continuation to decompose long-horizon reliability. These belong in Sema's `testable`/`monitor` compile-time harness and in the toolchain's "distribution-aware test reports" (brief §6).

## 13. Full mechanism → language-construct catalog

| SymbolicAI mechanism (module) | What it is | Sema construct it prefigures |
|---|---|---|
| `Symbol` value+embedding+metadata (`symbol.py`, `ops/primitives.py` Embedding) | universal wrapper, lazy cached embedding | §3.1 native embeddings on all values |
| `.sem`/`.syn`, `semantic=True` | per-value semantic/syntactic dispatch mode | semantic operator set (`~=`), typed at compile time |
| Operator dual-dispatch, probabilistic bool | syntactic-first, LLM fallback | graded-similarity operators with defined truth thresholds |
| `static_context`/`dynamic_context`/`adapt` | prompt conditioning per type/instance | descriptor/conditioning declarations in `simulate` |
| ~60 `core.py` decorators + default prompts/processors | prompt-as-typed-signature ops | stdlib of semantic verbs with fixed contracts |
| `constraints=[…]`, `DictFormatConstraint`, return-type casting | post-hoc output validation | §3.10 contracts checked before values flow on |
| `@contract` pre/act/post + LLM remedy (`strategy.py`) | DbC with self-correcting re-prompt | native contract clauses; violation → typed exception + governed remedy |
| `LLMDataModel`, `build_dynamic_llm_datamodel` | schema ↔ prompt-rendering bridge | struct declarations that *are* the model conditioning |
| `ftry/analyze/correct`, fallback-with-stack-trace (`functional.py`) | LLM-driven repair loop | §3.8 self-healing with runtime-held semantic context |
| similarity/distance metrics incl. Fréchet/MMD (`ops/measures.py`) | distribution comparison | §3.6 `monitor` drift detection kernels |
| `EngineRepository`, `Interface`, `DynamicEngine`, `BatchEngine`, `symserver` | swappable model/tool backends, self-hosted servers | §3.11 models as native values under a runtime scheduler |
| `Sequence/Parallel/Stream/Try/Choice/…` (`components.py`) | circuit combinators | parallel-by-default circuit branches (§4) |
| symbol graph + `Linker` root results | trajectory introspection | §3.9 knowledge-graph runtime memory |
| `Import`/`sympkg`/`symrun` (`imports.py`) | GitHub package manager for expressions | §3.5 governed package manager (currently zero governance) |
| `formal` Lean4 engine, Z3/SymPy in benchmark | formal-methods escape hatch | verified-boundary constructs in the guarantee map (§7) |
| VERTEX + benchmark normalization (`benchmark/src/utils.py`) | trajectory quality measure | compile-time distribution capture + test reports |
| `MetadataTracker`, `FunctionWithUsage` | token/cost accounting | native observability (§4) |
| `@cache`, `@retry`, `@parallel` (`core_ext.py`) | memoization, backoff, process pool | runtime-managed caching/scheduling, not decorators |

## 14. What breaks because it is a Python library

Each item below is grounded in read code; the "only-language-native fixes it" judgment is **[inference]** unless noted.

1. **Everything is opt-in; nothing is enforced.** Semantic checking happens only if you pass `constraints=`, decorate with `@contract`, or call `.ftry`. The contract explicitly *never prevents* `forward` from executing and merely sets `contract_successful` **[verified]**. A library cannot make validation non-bypassable; a compiler/runtime can refuse to run un-contracted generative output (brief §3.10 completeness checking).
2. **No compile-time checking — even the type system is stringly and partially runtime-asserted.** Return annotations are restricted to base types by a runtime `assert "typing" not in str(return_constraint)` (`functional.py:193`) **[verified]**; collections are parsed with `ast.literal_eval` from model text; `bool` is a fuzzy word-match. Errors like a wrong `static_context` or a bad few-shot example surface only when the call executes. Sema's compiler can type-check descriptors, contracts, and semantic predicates statically and synthesize the parsers.
3. **Dynamic metaclass/mixin machinery defeats tooling and serialization.** Classes are minted per-instance at `__new__` (`SymbolMeta(cls.__name__, (cls, *primitives), {})`), which required custom `__reduce__` machinery to pickle at all and a `TODO` in `symbol.py:997-999` documents a Python-level lambda-binding bug workaround **[verified]**. IDEs, `mypy`, and debuggers see none of the ~200 mixed-in methods **[inference]**. In a language, these are just… methods.
4. **Global mutable state instead of scoped semantics.** `Symbol._dynamic_context` is a class-level dict shared across every instance keyed by `str(type)`; `EngineRepository` is a process-wide singleton; `Metadata` at class level is shared **[verified]**. Concurrent circuits with different conditioning contexts can silently cross-contaminate **[inference]**. A language gives conditioning lexical scope.
5. **GIL + process-pool parallelism.** True parallelism only via `multiprocessing` (`core_ext._parallel`, `components.Parallel`), paying pickling of dynamically-minted classes per task **[verified]**; there is no async engine path in the core call pipeline (`functional._execute_query` is synchronous; batching exists only as the opt-in `BatchEngine`) **[verified]**. Independent circuit branches therefore serialize by default — exactly what brief §4 "parallel-by-default, non-blocking model calls" targets.
6. **Embedding compute is CPU NumPy at the value layer.** `Symbol.embedding` caches a `np.asarray` per symbol; similarity kernels are per-pair NumPy expressions (`ops/primitives.py:2702-2778`) **[verified]** — no batching across symbols, no GPU/Metal kernels, no interning of identical values **[inference]**. Native runtime = shared embedding cache + vectorized/batched device kernels.
7. **No capability confinement at all.** `extended/os_command.py` runs generated text through `bash -c`; the `execute` engine `exec`s generated Python; `Import` executes arbitrary cloned GitHub code with the host process's full authority **[verified]**. Python cannot confine downstream effects of a value; Sema's §3.5 `policy` (taint every artifact produced under a policy so it can never reach an executor) requires runtime-level provenance, i.e., language support.
8. **Self-healing is string-mediated and ephemeral.** `ftry` packs prompt/data/output text into `payload`; it has no access to the AST, the call graph, or typed stack state, and a successful repair is not persisted anywhere **[verified code shape; consequence inference]**. The brief's "software that grows" needs the runtime knowledge graph (§3.9) that the library only gestures at via `_root_link`.
9. **Cost/latency of the reliability stack is invisible.** Contract remedies default to 8 backoff retries (`_default_retry_params`, `strategy.py:38-45`), `ftry` adds analyze+correct calls per failure — multiplying hidden model calls with only opt-in `MetadataTracker` accounting **[verified defaults]**. A runtime scheduler with budgets (§4 resource manager) makes this visible and governable.
10. **Distribution knowledge exists but has no lifecycle.** Fréchet/MMD machinery and reference-vs-random normalization live in the benchmark, outside the deployed program **[verified]**. `monitor` (§3.6) is precisely: compile that harness into the artifact.

## 15. Implications for Sema

Opinionated consequences, in decreasing order of leverage:

1. **Keep the dual-dispatch semantics, but make the mode a static type, not a runtime flag.** SymbolicAI's syntactic-first / semantic-fallback protocol is the right default; `semantic=True`/`.sem`/`.syn` shows the mode is really a *view type*. In Sema, `~=` and semantic guards should be distinct operators with compile-time-known engine obligations, so the compiler can batch, cache, and cost-model every semantic site.
2. **Promote `Argument` + decorator-defaults into the function type.** Prompt, descriptors, few-shot examples, pre/post-processing, constraints, `default`, retry policy are *already* a fixed per-op tuple in `core.py` — Sema should make this the declared signature of `simulate` blocks, checked and serialized by the compiler (also giving the LLM-consumable spec of brief §6 for free).
3. **Contracts must gate dataflow, not annotate it.** Invert SymbolicAI's "forward runs anyway" fallback: in Sema, a value that failed its contract is *typed as failed* (`SemanticsViolation` or a `Result`-like sum type) and cannot flow into non-error-handling code. Keep the remedy loop — it demonstrably works as corrective prompting — but as governed, budgeted runtime behavior with visible accounting.
4. **Adopt probabilistic-boolean honesty as language semantics.** `ProbabilisticBooleanMode` (strict/medium/tolerant) should become explicit: semantic predicates return graded values with declared decision thresholds in the guarantee map (§7) — never a bare `bool` cast hidden in a library.
5. **Build `monitor` from VERTEX's parts.** Reference-trajectory capture at compile/test time (teacher-forced, per-stage channels like the benchmark's plan/interface/next-task/execution scores), MMD/Fréchet drift kernels at runtime, random-baseline normalization to make scores comparable across sites. The benchmark's per-stage decomposition with expected-value continuation is the right template for `testable` on generative functions.
6. **The engine registry becomes the runtime's model table.** `EngineRepository` + `symserver` (llama.cpp/vLLM/qdrant/Lean4) is the prototype of §3.11; Sema replaces HTTP side-cars with runtime-resident quantized models, and `BatchEngine`-style batching becomes the default scheduler path, not an opt-in subclass.
7. **Package manager with authority, since `sympkg` shows the zero-governance failure mode.** `package.json` + GitHub distribution is a fine skeleton; Sema adds signed manifests carrying *capability requirements* checked against installation policy (brief §3.5) — the one Cortex-layer feature with no SymbolicAI analog at all.
8. **Preserve the dependency-graph/Linker idea as the seed of runtime memory, but make it a compact native structure** (AST + call graph + embeddings + provenance, brief §3.9) instead of Python object trees that pickling and GC fight over.
9. **Keep the formal-engine escape hatch.** WolframAlpha/Z3/SymPy/Lean4 integration shows "statistical core, verified boundary" is practical today; Sema's guarantee map should classify each stdlib semantic verb by whether a formal engine can discharge it deterministically.
10. **Name the composition model honestly.** The paper's own limitation — relaxed domain/codomain alignment in composition — is the type-theory work item for Sema: circuit composition must check descriptor compatibility (semantic domain/codomain), not just Python types.

## Sources

- SymbolicAI repository (read at commit `da28e25`, v1.18.0): https://github.com/ExtensityAI/symbolicai — key files: [`symai/symbol.py`](https://github.com/ExtensityAI/symbolicai/blob/main/symai/symbol.py), [`symai/ops/primitives.py`](https://github.com/ExtensityAI/symbolicai/blob/main/symai/ops/primitives.py), [`symai/ops/measures.py`](https://github.com/ExtensityAI/symbolicai/blob/main/symai/ops/measures.py), [`symai/core.py`](https://github.com/ExtensityAI/symbolicai/blob/main/symai/core.py), [`symai/core_ext.py`](https://github.com/ExtensityAI/symbolicai/blob/main/symai/core_ext.py), [`symai/functional.py`](https://github.com/ExtensityAI/symbolicai/blob/main/symai/functional.py), [`symai/strategy.py`](https://github.com/ExtensityAI/symbolicai/blob/main/symai/strategy.py), [`symai/models/base.py`](https://github.com/ExtensityAI/symbolicai/blob/main/symai/models/base.py), [`symai/components.py`](https://github.com/ExtensityAI/symbolicai/blob/main/symai/components.py), [`symai/constraints.py`](https://github.com/ExtensityAI/symbolicai/blob/main/symai/constraints.py), [`symai/imports.py`](https://github.com/ExtensityAI/symbolicai/blob/main/symai/imports.py), [`symai/interfaces.py`](https://github.com/ExtensityAI/symbolicai/blob/main/symai/interfaces.py), [`symai/backend/base.py`](https://github.com/ExtensityAI/symbolicai/blob/main/symai/backend/base.py), [`symai/extended/os_command.py`](https://github.com/ExtensityAI/symbolicai/blob/main/symai/extended/os_command.py), [`symai/server/`](https://github.com/ExtensityAI/symbolicai/tree/main/symai/server)
- SymbolicAI docs: [contracts](https://github.com/ExtensityAI/symbolicai/blob/main/docs/source/FEATURES/contracts.md), [primitives](https://github.com/ExtensityAI/symbolicai/blob/main/docs/source/FEATURES/primitives.md), [import/packages](https://github.com/ExtensityAI/symbolicai/blob/main/docs/source/FEATURES/import.md), [error handling](https://github.com/ExtensityAI/symbolicai/blob/main/docs/source/FEATURES/error_handling.md)
- Paper: Dinu, Leoveanu-Condrei, Holzleitner, Zellinger, Hochreiter, *SymbolicAI: A framework for logic-based approaches combining generative models and solvers*, arXiv:2402.00854 (v4, Aug 2024): https://arxiv.org/abs/2402.00854 (HTML: https://arxiv.org/html/2402.00854v4)
- Contracts design post (linked from docs): https://futurisold.github.io/2025-03-01-dbc/
- Benchmark repository: https://github.com/ExtensityAI/benchmark — key files: [`src/utils.py`](https://github.com/ExtensityAI/benchmark/blob/main/src/utils.py) (normalization, measures), [`src/func.py`](https://github.com/ExtensityAI/benchmark/blob/main/src/func.py) (suites/models), [`src/evals/eval_computation_graphs.py`](https://github.com/ExtensityAI/benchmark/blob/main/src/evals/eval_computation_graphs.py) (VERTEX protocol, scheduler/plan/toolkit), [`src/evals/eval_program_synthesis.py`](https://github.com/ExtensityAI/benchmark/blob/main/src/evals/eval_program_synthesis.py) (AST-measure scoring)
- Embedding model used by VERTEX: Song et al., MPNet, arXiv:2004.09297: https://arxiv.org/abs/2004.09297
- Sema requirements: [../BRIEF.md](../BRIEF.md)
