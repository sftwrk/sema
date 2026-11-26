#!/usr/bin/env python3
"""Select the examples_run test executable from actual Cargo JSON artifacts."""

import json
import sys
from pathlib import Path


def main():
    matches = set()
    with Path(sys.argv[1]).open() as messages:
        for line in messages:
            try:
                message = json.loads(line)
            except json.JSONDecodeError:
                continue
            if (
                message.get("reason") == "compiler-artifact"
                and message.get("target", {}).get("name") == "examples_run"
                and message.get("profile", {}).get("test")
                and message.get("executable")
            ):
                matches.add(message["executable"])
    if len(matches) != 1:
        raise SystemExit("Expected one current examples_run Cargo test artifact; no guessed target path")
    print(matches.pop())


if __name__ == "__main__":
    main()
