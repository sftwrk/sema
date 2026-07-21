from __future__ import annotations

import argparse
import json

from reference_backend import run_reference


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Reproduce the pinned public alanine reference")
    parser.add_argument("--config", default="reference.toml")
    parser.add_argument("--output", required=True)
    args = parser.parse_args()
    result = run_reference(args.config, args.output)
    print(json.dumps({key: result[key] for key in ("artifact_sha256", "slow_timescale_ps", "fast_timescale_ps", "effective_samples", "reproduced", "result_sha256")}, sort_keys=True))
