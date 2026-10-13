---
title: Your First Program
description: A ten-minute runnable walkthrough — create a Sema project, check it, run it, then add a neurosymbolic touch and re-check.
---

This is a ten-minute, hands-on walkthrough. You will create a Sema **project**,
statically check it, run it, then add one neurosymbolic construct and check again.
Everything here runs on the default build — no models to download.

If you have not built the toolchain yet, do [Installation](/start/installation/)
first.

## What a Sema project is

A Sema project is a directory with a `src/` folder. The entry point is
`src/main.sema`, and execution begins at its `main()` function. That is the whole
convention:

**Non-runnable sketch.** Reference/output diagram, not executable source.

```
hello/
└── src/
    └── main.sema        # defines main()
```

A `sema.toml` manifest at the project root is optional — with no manifest you get
sensible defaults (see [Project Layout](/start/project-layout/)). We will start
without one and add it later.

## Step 1 — create the project

Make the directory and the source file:

**Non-runnable foreign/configuration example.** Shell command recipe, not Sema source; run only after supplying the project paths, installed tools and external resources described in the surrounding instructions.

```bash
mkdir -p hello/src
```

Now put this in `hello/src/main.sema`. It uses a `struct`, immutable bindings,
a comprehension, and an f-string. `greeting` is pure; `main` declares the
observable console effect it uses:

**Complete executable program — `start-first-program-3`.** Finite inputs and hard assertions are supplied by the named fixture. [Complete fixture files and assertions](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).

```sema
"""A first Sema program — greet a few users, deterministically."""

struct User:
    name: str
    admin: bool

def greeting(u: User) -> str !{}:
    role = "admin" if u.admin else "member"
    return f"Hello, {u.name} ({role})!"

def main() -> str !{observe.record}:
    users = [
        User(name="Ada", admin=true),
        User(name="Grace", admin=false),
        User(name="Linus", admin=false),
    ]
    lines = [greeting(u) for u in users]
    out = "\n".join(lines)
    print(out)
    return out
```

A few things to notice, because they are load-bearing:

- **`struct`, not `class`.** Sema has no classes and no inheritance; you model
  data with `struct` and `enum`, and shared behavior with traits.
- **Effects describe behavior.** `!{}` keeps `greeting` pure; `main` declares
  `!{observe.record}` because it prints. Neither function invokes a model.
- **Bindings are immutable** (`role`, `users`, `lines`, `out`). Use `mut x = …`
  when you need to rebind.
- **`if … else` is an expression** (`"admin" if u.admin else "member"`), and
  `[greeting(u) for u in users]` is a comprehension.

## Step 2 — check it

`sema check` runs the static checks — it parses, resolves every name and type
annotation, catches rebinding a non-`mut` name, verifies arity and struct fields,
enforces the effect-row discipline (`print` needs `observe.record`), and flags any
directive it does not recognize. Run it after every edit:

**Non-runnable foreign/configuration example.** Shell command recipe, not Sema source; run only after supplying the project paths, installed tools and external resources described in the surrounding instructions.

```bash
sema check hello
```

A clean run reports no diagnostics. If you misspell a variable, function, type, or
field name (in a constructor or on a value of a known struct type), or call a
function with the wrong number of arguments, `sema check` catches it here — with a
"did you mean" suggestion — before anything executes.

## Step 3 — run it

`sema run` executes `main()`:

**Non-runnable foreign/configuration example.** Shell command recipe, not Sema source; run only after supplying the project paths, installed tools and external resources described in the surrounding instructions.

```bash
sema run hello
```

You should see:

**Non-runnable sketch.** Reference/output diagram, not executable source.

```
Hello, Ada (admin)!
Hello, Grace (member)!
Hello, Linus (member)!
```

:::tip[Verify strictly]
While developing, run with `SEMA_STRICT=1 sema run hello`. Strict mode turns
recoverable degradation into a typed failure, making it useful for verification.
Generation and judging still require an explicit backend or deterministic test mode;
strict mode does not supply one.
:::

## Step 4 — add a neurosymbolic touch

Now for a neurosymbolic operation. `semantic.dedup` removes duplicate or sufficiently
similar items using embedding similarity rather than exact string matching alone.
The default build has a deterministic hash embedder; this is reproducible, but it
does not establish the calibrated semantic accuracy of a learned model.

Edit `hello/src/main.sema` to collapse a list of roughly-duplicate tags before
greeting. Add a helper and call it from `main`:

**Complete executable program — `start-first-program-7`.** Finite inputs and hard assertions are supplied by the named fixture. [Complete fixture files and assertions](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).

```sema
"""A first Sema program — greet a few users, then de-duplicate their interests."""

struct User:
    name: str
    admin: bool

def greeting(u: User) -> str !{}:
    role = "admin" if u.admin else "member"
    return f"Hello, {u.name} ({role})!"

def unique_tags(tags: list[str]) -> list[str] !{model.embed}:
    """Collapse duplicate or sufficiently similar tags through embeddings."""
    return semantic.dedup(tags, 0.9)

def main() -> str !{model.embed, observe.record}:
    users = [
        User(name="Ada", admin=true),
        User(name="Grace", admin=false),
        User(name="Linus", admin=false),
    ]
    lines = [greeting(u) for u in users]

    tags = ["databases", "databases", "compilers"]
    interests = unique_tags(tags)

    out = "\n".join(lines) + f"\nInterests: {interests}"
    print(out)
    return out
```

`semantic.dedup(tags, 0.9)` takes the list and a similarity threshold. The two
`"databases"` entries collapse to one, and `"compilers"` stays — so `interests`
is `["databases", "compilers"]`.

`unique_tags` declares `model.embed`, and `main` inherits that effect through its
call. Determinism and purity are different: a reproducible embedding operation
still has a model capability. `model.invoke` is used for generation, not embedding.

## Step 5 — check and run again

**Non-runnable foreign/configuration example.** Shell command recipe, not Sema source; run only after supplying the project paths, installed tools and external resources described in the surrounding instructions.

```bash
sema check hello
sema run hello
```

The output now ends with:

**Non-runnable sketch.** Reference/output diagram, not executable source.

```
Interests: ["databases", "compilers"]
```

That is the loop you will use for everything: **edit → `sema check` → `sema run`**
(with `SEMA_STRICT=1` while verifying). When you are ready to add contracts and
tests, `sema assure` grades the verification — see the toolchain page.

## Where to go next

- [Toolchain](/start/toolchain/) — every command, including `sema assure` for
  verification and `sema doc` for reflected documentation.
- [Language Overview](/language/overview/) — the full tour of types, effects,
  traits, enums, generics, and pattern matching.
- [Project Layout](/start/project-layout/) — splitting into modules, imports and
  visibility, `sema.toml`, and dependencies.
