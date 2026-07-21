from __future__ import annotations

import argparse
import json

from insulin_structure_backend import fetch_structure


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Fetch the pinned zinc-free human-insulin dimer assembly")
    parser.add_argument("--config", default="insulin_structure.toml")
    print(json.dumps(fetch_structure(parser.parse_args().config), sort_keys=True))
