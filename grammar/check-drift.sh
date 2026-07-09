#!/bin/sh
# Fails if grammar/sema.ebnf drifts from the canonical block in LANGUAGE.md §6.
cd "$(dirname "$0")/.."
awk '/^## 6\. Core grammar sketch/,0' docs/LANGUAGE.md \
  | awk '/^```ebnf$/{f=1;next} f&&/^```$/{exit} f' \
  | diff - grammar/sema.ebnf \
  && echo "grammar/sema.ebnf: in sync with LANGUAGE.md §6"
