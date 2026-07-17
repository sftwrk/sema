from __future__ import annotations

import argparse
import json
from pathlib import Path

from scientific_backend import PROJECT_ROOT, run_benchmark


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Run the pinned OpenMM benchmark without Sema mediation"
    )
    parser.add_argument("--config", default=str(PROJECT_ROOT / "benchmark.toml"))
    parser.add_argument("--output", required=True)
    parser.add_argument("--platform", choices=("Reference", "CPU"), required=True)
    parser.add_argument("--nve", action="store_true")
    args = parser.parse_args()
    result = run_benchmark(args.config, args.output, args.platform, args.nve)
    summary = Path(args.output).resolve() / f"{args.platform.lower()}-result.json"
    print(json.dumps({"result": result["result_sha256"], "summary": str(summary)}, sort_keys=True))


if __name__ == "__main__":
    main()
