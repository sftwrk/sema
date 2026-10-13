---
title: Long-Stream Processing
description: Distinguish finite eager generators and model token emission from the intended Stream transport, and process long documents with bounded folds.
---

Some data must never be resident all at once: a ten-hour audio file, a 200 MB
document, a token stream, a dataset larger than memory. The reference executor
currently **collects `stream def` yields eagerly**; it does not implement the
lazy-frame, affine-escape or backpressure guarantees of the Stream transport
design. `parallel stream` is rejected, not an eager-list alias.

This guide distinguishes that design from the shipped finite generator, live
model-token callback and `stream` module document-fold surfaces. Do not use the
eager generator as an unbounded producer.

## The unit doctrine

In the Stream transport design, the **element type `T` is the unit of
meaning** — `AudioFrame`, `Row`, `Utterance`, `Bytes` — and declaring a stream
*is* choosing that unit. Transport framing (packet coalescing, chunking oversized
elements) belongs to the runtime and is invisible to programs. Re-unitizing for
consumption — 30-second audio windows, sliding text windows — happens at the
consumer via windowing adapters, never by a producer guessing.

## Generators: `stream def`

`stream def` declares a generator with return type `Stream[U]`. In the current
reference executor, `yield` accumulates values eagerly and a bare `return` ends
the producer. Keep the source finite, as in this complete ten-unit sum:

**Complete executable project — [`guides-streams-1`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture.

```sema
stream def rows(values: list[int]) -> Stream[int] !{}:
    for value in values:
        yield value

def main() -> None !{observe.record}:
    mut total = 0
    for value in rows([2, 3, 5]):
        total += value
    ensure total == 10
    print(total)
```

The intended transport has an `O(queue + window)` resident-memory law.
That is a design obligation, **not** a guarantee of the current eager generator.

:::note
`stream def` is **not** an asynchronous background task. The design calls for
pull-time effect accounting; the eager executor runs its body when invoked.
Do not rely on unimplemented suspension or credit-based backpressure.
:::

## Pipelines: the adapter chain

The following adapter chain describes the **intended** lazy transport surface.
It is not a runnable reference-executor pipeline; `follow`, the feed and the
windowed adapters are not supplied by the finite example above:

**Non-runnable sketch.** Transport-design sketch, not runnable in the reference executor: follow/feed and these lazy adapters describe the intended Stream transport. Parentheses keep the multiline chain one expression; they do not implement missing adapters.

```text
clean = (follow(feed)
    .filter(a => a.lang == "en", label="english")
    .distinct(within=10_000, label="dedupe")      # sliding dedupe; bound in the signature
    .map(normalize)
    .window(size=256, stride=256)
)
```

The design vocabulary includes `map` / `filter` / `flat_map` / `scan` / `take` /
`take_while` / `distinct(within=)`; `batch(n) -> Stream[list[T]]`;
`window(size=, stride=, by=)` where `by` is an optional measure
(`by=f => f.duration` for time windows); `lift()` for the error channel;
`buffer(n)` to override the queue bound; and `collect() -> list[T]` as the one
explicit materialization point.

:::caution[Grouping and sorting are bounded-scope operations]
`group_by` and sorting exist on `list` — and therefore inside a window or batch
(`w.items.group_by(key)`) — **not** on a raw stream. The fix-it is always "window
first". `distinct(within=)` is the sliding exception, its bound in the signature.
:::

## Fallibility, without hiding it

The intended transport represents fallibility in its element type. A producer
that *can* fail types its elements `Result[T, E]`, so "can this pipe break?" is
answered by the type. The **terminator law**: a producer that cannot continue
yields exactly one terminal `Err`, then ends — a stream never just stops silently.
Consumers stop by leaving the `for`, satisfying `.take(n)`, or scope exit;
cancellation propagates upstream.

The transport design requires **affine scoped resources**: single consumption,
producer cancellation on release and no escaping live stream inside data. The
reference eager executor does not establish these affine/escape guarantees;
ordinary resource cleanup is not proof of that future transport contract.

## Live model streaming

Two ready-to-use streaming builtins let a program show partial output instead of
blocking. `generate_stream` streams an LLM completion token-by-token — each
decoded piece is emitted live and the chunks are returned as a list:

**Complete executable project — [`guides-streams-3`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture. Explicit `[engine] deterministic = true` is test mode, not real model inference.

```sema
def main() -> None !{model.invoke, observe.record}:
    streamed = generate_stream("Summarize the logistics plan", 24)
    log.info("streamed", chunks=len(streamed))
    ensure len(streamed) > 0
    print("stream chunks returned")
```

`transcribe_stream(audio)` transcribes a file in 30-second windows, emitting each
window's transcript live and returning the segment list — so a long recording
transcribes progressively. `generate(prompt, max_tokens)` is the non-streaming
form. The real GGUF backend streams true model tokens on-device; with no model
configured streaming fails typed (`ModelUnavailable`); under the opt-in
deterministic engine a word-by-word deterministic stream keeps tests hermetic.
The [`ai-console`](/reference/examples-api/ai-console/) example
exercises `generate_stream` alongside batched generation.

:::note
The tree-walking interpreter is single-threaded, so these builtins are eager (the
chunk list is materialized) — "streaming" means live incremental emission via a
callback during generation, the observable win without coloring callers.
:::

## Long-document folds with compaction

The classic LLM problem — a document larger than the model's context window — is a
language primitive. `import stream` gives you a **streaming fold with automatic
compaction**, so processing an entire book with an 8k-context model is one call at
constant memory:

**Complete executable project — [`guides-streams-4`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture. Explicit `[engine] deterministic = true` is test mode, not real model inference.

```sema
import stream

def main() -> None !{fs.read, model.invoke, model.embed, observe.record}:
    text = "Ada studies solar energy. Ben studies grid storage. Apple GPU inference uses accelerators."
    file_digest = stream.fold_file("book.txt", window=8, budget=16)
    digest = stream.fold(text, window=8, budget=16)
    hits = stream.search(text, "apple gpu inference", window=8, k=2)
    names = stream.map(text, lambda w: semantic.extract(w, "person names"), window=8)
    ensure len(file_digest) > 0 and len(digest) > 0
    ensure len(hits) <= 2
    ensure len(names) > 0
    print("bounded document processed")
```

`fold` walks the text in `window`-token pieces, keeps a running digest, and **the
moment the digest exceeds `budget` it compacts it** — so memory is
`O(window + budget)`, independent of input length. `fold_file` streams from disk,
holding only a line plus the current window plus the digest. Measured: an 11 MB /
2.8-million-token book folds to a 127-token digest at 3.4 MB peak RSS.

The compaction is driven by the *configured engine* — a real model summarizes
semantically; the opt-in deterministic engine gives a reproducible proxy so
tests are stable. It is model-agnostic: the same code works whether the engine is a 360M
local model or a frontier API, and `window` / `budget` adapt it to any context
size. Set the defaults once in `sema.toml` (see
[Packaging & Providers](/guides/packaging/)):

**Foreign/configuration example — not standalone Sema.** TOML configuration fragment, not executable Sema; merge into the named project configuration.

```toml
[stream]
window = 1000
budget = 4000
```

## Run and verify

Streaming builtins and the `stream` module check like any project:

**Foreign/configuration example — not standalone Sema.** Shell command example, not standalone Sema; substitute project/run identifiers and satisfy the stated prerequisites before running.

```bash
sema check <your-project>
SEMA_STRICT=1 sema run <your-project>
```

The stream module uses character-safe truncation, saturating arithmetic and
clamped windows. These implementation precautions are not a crash-proofness
claim. `SEMA_STRICT=1` makes recoverable degradations fail loudly; choose recovery
policy explicitly rather than treating skipped windows as successful processing.

:::caution[Materializing defeats the point]
There is no `sema doctor` command that checks this. Bound sources explicitly
and inspect actual allocations before making memory claims. The current eager
generator must be finite even if downstream code only wants a prefix.
:::

## Variations

- **Sliding windows into a generative function.** Use the shipped
  `stream.windows(text, window=4096)` or a bounded `stream.map`; the lazy
  `text.window(..., by=tok)` form belongs to the transport design.
- **Progressive speech-to-speech.** `transcribe_stream` → `generate_stream` →
  per-sentence TTS makes a spoken exchange responsive.
- **Search before you fold.** `stream.search` finds the relevant windows of a huge
  document so you only fold the parts that matter.

## See also

- [ai-console example (generated)](/reference/examples-api/ai-console/)
- [Packaging & Providers](/guides/packaging/) · [Multimodal](/guides/multimodal/)
- [Building an Agent Loop](/guides/agent-loops/)
