from __future__ import annotations

import argparse
import json

from insulin_structure_backend import write_oracle


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Run the direct OpenMM insulin-dimer technical oracle")
    parser.add_argument("--config", default="insulin_structure.toml")
    parser.add_argument("--output", default="runs/insulin/structure-direct.json")
    args = parser.parse_args()
    result = write_oracle(args.config, args.output)
    keys = ("source_sha256", "system_sha256", "atoms", "disulfide_bonds", "technical_pass", "result_sha256")
    print(json.dumps({key: result[key] for key in keys}, sort_keys=True))
