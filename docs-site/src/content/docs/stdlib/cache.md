---
title: std.cache
description: Memoization as ordinary Sema decorators, with explicit wrapped and cache effects.
sidebar:
  order: 3
---

`std.cache` provides `memoize` (ambient in-run memory) and `memoize_disk`
(JSON files under `.sema/cache/`). Cache only operations whose result can safely
be reused for the same callee and arguments. Caching an effectful operation does
not make that operation pure or remove its authority requirements.

## In-run embeddings

Complete executable project: put this source in `src/main.sema` and use a normal
`[project]` manifest. No generation model or deterministic test-engine opt-in is
needed for the built-in hash embedder. The default embedding is deterministic,
not a claim of learned semantic quality. `embed` returns a `Tensor`, and its
`model.embed` effect remains explicit. The caller also admits the decorator's
`memory.read` and `memory.write` effects. The decorator keeps that explicit row;
it does not need `!{*}`. During this invocation, its `call(fn, args)` proceed
handle forwards only the admitted inner callable chain's effects. Caller and
helper rows, module authority and policies still constrain execution, including
cache hits. The original `require`/`ensure`/`check` contracts remain enforced.
Proceed expires when the wrapper exits; it is not reusable ambient authority.
The strict fixture gate exercises this actual compiler/stdlib contract.

Complete executable program — `cache-memory`; [source and assertions](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).

```sema
from std.cache import memoize

@memoize
def encode(text: str) -> Tensor !{model.embed}:
    return embed(text)

def main() -> None !{model.embed, memory.read, memory.write, observe.record}:
    first = encode("hello")
    repeated = encode("hello")
    changed = encode("different input")
    ensure sum((first - repeated) ** 2.0) == 0.0
    ensure sum((first - changed) ** 2.0) > 0.0
    print("repeated embedding agrees; changed input differs")
```

Run `sema check .` then `SEMA_STRICT=1 sema run .`. The program requires identical
values for repeated input and different values for a changed input, then prints
`repeated embedding agrees; changed input differs`. It does not claim a measured
speedup or second-call backend count.

## Persistent, serializable values

Complete executable project (separate from the previous one) with the real native
HTTP client. `http` exposes server operations, not `http.get`; `net.get` below
returns the response body and accepts an optional positional options dictionary.
It needs `net.connect`, not a Python/FFI dependency. Pass the base URL of an owned service with `sema run . -- --base-url http://127.0.0.1:8765`.
The explicit local fixture service returns `report one: 3 accepted` at
`/report/one` and `report two: 5 accepted` at `/report/two`. Its synthetic data is
input-sensitive; the network request and cache are real, not a model fallback.

Complete executable program — `cache-disk`; [source and assertions](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).

```sema
from std.cache import memoize_disk

args CacheArgs:
    base_url: str = option("--base-url", default="http://127.0.0.1:8765")

@memoize_disk
def fetch_report(url: str) -> str !{net.connect}:
    return net.get(url, {"timeout_ms": 1000})

def main() -> None !{net.connect, fs.read, fs.write, observe.record}:
    first = fetch_report(CacheArgs.base_url + "/report/one")
    repeated = fetch_report(CacheArgs.base_url + "/report/one")
    changed = fetch_report(CacheArgs.base_url + "/report/two")
    ensure first == "report one: 3 accepted"
    ensure repeated == first
    ensure changed == "report two: 5 accepted"
    print("disk cache preserves distinct HTTP report bodies")
```

This prints `disk cache preserves distinct HTTP report bodies`. The fixture gate
starts an actual loopback HTTP service, runs this project twice and requires
exactly one request per distinct URL across both runs. That checks cache misses,
input-sensitive keys, hits and persistent reuse. The service is closed afterward.
The cache is JSON-backed; the returned text is serializable. The caller declares
both the cache effects and the wrapped `net.connect` authority; the
cache cannot widen a restricting caller policy.

## Applying the pattern to remote data

A native HTTP wrapper declares `net.connect` and runs beneath a caller and
policy that admit the endpoint as well as the cache effects. `net.get` returns
bodies even for HTTP error statuses; use `net.request` and inspect `status` when
your application needs status admission before caching.
A decorator cannot widen its caller's authority. Define expiry and invalidation for
your actual remote data; `memoize_disk` does not supply TTL semantics. Do not cache
permissions, mutable authorization decisions, or secrets merely because a function
has repeated arguments.

Decorators resume the wrapped call with `call(fn, args)`. Read the actual
[std.cache API](/reference/stdlib-api/cache/) and its embedded source before
building variants; the API reference is generated, not a separately maintained copy.
