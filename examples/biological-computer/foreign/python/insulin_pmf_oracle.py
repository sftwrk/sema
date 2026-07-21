from __future__ import annotations

import argparse
import json

from insulin_pmf_backend import write_oracle


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Run the direct OpenMM insulin association PMF profile")
    parser.add_argument("--config", default="insulin_pmf.toml")
    parser.add_argument("--output", default="runs/insulin-pmf/direct.json")
    args = parser.parse_args()
    result = write_oracle(args.config, args.output)
    keys = (
        "config_sha256",
        "source_sha256",
        "system_sha256",
        "evidence_sha256",
        "sampling_converged",
        "scientific_validated",
        "failure_type",
        "runtime_seconds",
        "result_sha256",
    )
    print(json.dumps({key: result[key] for key in keys}, sort_keys=True))
