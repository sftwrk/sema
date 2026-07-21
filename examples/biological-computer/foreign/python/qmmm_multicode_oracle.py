from __future__ import annotations

import argparse
import json

from qmmm_multicode_backend import write_oracle


if __name__ == "__main__":
    parser = argparse.ArgumentParser(
        description="Run the pinned 6S34 insulin fixed-partition QM/MM direct profile",
    )
    parser.add_argument("--config", default="qmmm_multicode.toml")
    parser.add_argument("--output", default="runs/qmmm/phase7-direct.json")
    args = parser.parse_args()
    result = write_oracle(args.config, args.output)
    keys = (
        "partition_identity_sha256",
        "primary_status",
        "secondary_status",
        "secondary_failure_code",
        "primary_technical_pass",
        "multicode_technical_pass",
        "phase7_validated",
        "scientific_validated",
        "result_sha256",
    )
    print(json.dumps({key: result[key] for key in keys}, sort_keys=True))
