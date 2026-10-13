---
title: "§7. Worked example — the article-embedding tracker"
description: "Sema language specification — §7 Worked example — the article-embedding tracker."
sidebar:
  order: 70
---
> Generated from `docs/LANGUAGE.md` §7. This is the normative specification; for a guided tour see the Language and Neurosymbolic sections. Citation keys like `05 §4.4` resolve on [Citations & Sources](/reference/citations/).

End-to-end project exercising the implemented composition: read and parse an explicit finite JSON feed,
deduplicate semantically, extract typed summaries, quarantine empty entries through a domain
event, persist outputs, attach a drift monitor, and run under a policy and supervision.
The sample feed is concrete project input in `feed.json`, not a fabricated network adapter. The mock manifest below
is only a hermetic wiring test. For real summaries, remove the mock opt-in and configure
a generation backend plus the semantic judge; fail rather than silently replace unavailable
models. Automatic healing acceptance is deliberately denied; the separate §5.11 project
exercises restart exhaustion and the declared fallback.

**Complete executable project — `language-news-pipeline`.** Save the Sema block as `src/main.sema` in a project with `sema.toml`; use the manifest/context described below. Its assertions are acceptance criteria, not a claim of a run in this document.

```sema
model writer = model("summary-writer")

enum Sentiment:
    pos
    neg
    neutral

struct Article:
    title: str
    body: str
    source: str

struct Summary:
    headline: str
    topics: list[str]
    sentiment: Sentiment

policy FeedIngest:
    allow:
        fs.read, fs.write, model.invoke, model.embed
        event.emit, observe.record, ui.render, code.patch
    forbid cap:
        code.exec, proc.spawn, code.gen
    justification "Feed text is data, never execution authority."

simulate def summarize(article: Article) -> Summary by writer:
    sem "Summarize for a news-tracking dashboard; keep the article's facts."
    budget model_calls=4, tokens=4096
    ensure len(result.topics) >= 1
    check semantics("headline is supported by the article body", article, result)

def is_duplicate(article: Article, seen: list[Article]) -> bool !{model.embed}:
    for prior in seen:
        if article.title ~= prior.title and article.body ~= prior.body:
            return true
    return false

monitor summary_drift on summarize:
    capture result.headline
    test conformal_martingale(alpha=0.01)
    on drifted: alert("summary distribution drifted")
    on undecided: log.debug("insufficient evidence")

event ArticleQuarantined:
    article: Article
    reason: str

subscriber quarantine_audit on ArticleQuarantined:
    handle event !{fs.write}:
        fs.write_text("quarantine.txt", event.reason)

@FeedIngest
def track(articles: list[Article]) -> list[Summary] !{fs.read, fs.write, model.invoke, model.embed, event.emit, observe.record, ui.render, code.patch}:
    mut seen: list[Article] = []
    mut summaries: list[Summary] = []
    supervise tracker:
        restart limit=1, window=60s
        fallback list()
        heal attempts=1, window=1h:
            require false # This demo grants no automatic patch acceptance authority.
        for article in articles:
            if len(article.title) == 0 or len(article.body) == 0:
                emit ArticleQuarantined(article=article, reason="empty article")
                continue
            if is_duplicate(article, seen):
                continue
            summaries.append(summarize(article))
            seen.append(article)
        fs.write_text("summaries.json", json.dumps(summaries))
        return summaries

def main() -> int !{fs.read, fs.write, model.invoke, model.embed, event.emit, observe.record, ui.render, code.patch}:
    articles = [Article.parse(row)? for row in json.loads(fs.read_text("feed.json"))]
    ensure len(articles) == 3
    fs.write_text("quarantine.txt", "")
    summaries = track(articles)
    ensure len(summaries) == 1
    ensure len(summaries[0].topics) >= 1
    ensure fs.read_text("summaries.json") == json.dumps(summaries)
    ensure fs.read_text("quarantine.txt") == "empty article"
    return len(summaries)
```

**Named-real-context fragment — `language-news-pipeline/sema.toml` (TOML configuration, not standalone Sema).**

```toml
[engine]
deterministic = true # Explicit mock/test mode, not factual model-quality evidence.
```

**Named-real-context fragment — `language-news-pipeline/feed.json` (JSON input, not Sema).** Save this as the project’s `feed.json`.

```json
[
  {
    "title": "Library opens",
    "body": "The town opened its public library on Monday.",
    "source": "town-bulletin"
  },
  {
    "title": "Library opens",
    "body": "The town opened its public library on Monday.",
    "source": "town-bulletin"
  },
  {
    "title": "",
    "body": "",
    "source": "empty-feed-entry"
  }
]
```

For real generation, remove `[engine] deterministic = true`, build the CLI with `real-model`, and set `[models] generate` and `tokenizer` to the installed compatible GGUF and tokenizer files (§5.38). Configure the judge/provider needed by the semantic check as well. Keep asset digests and calibration evidence with the project; do not copy abbreviated revisions or claim that mock output proves grounding.

The executable assertions cover duplicate suppression, structured output, quarantine delivery
and persistence. `is_duplicate` admits `model.embed`, not generation. The policy forbids
code execution; the healing gate is explicitly closed rather than a fabricated passing
safety oracle. A deterministic mock run does not establish summary truth, calibrated α,
monitor false-alarm rates, or accepted-patch safety. Those require the real model, evaluation
sets and retained runtime evidence described in [the guarantee map](https://github.com/Xpitfire/sema/blob/main/docs/research/05-pl-theory-guarantees.md).
The older all-in-one tracker mixed deployment placeholders and design-level statistical
guarantees; it is not the execution contract for this project.

---
