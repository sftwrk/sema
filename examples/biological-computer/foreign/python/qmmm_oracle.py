from __future__ import annotations

import argparse
import json

from qmmm_backend import write_oracle


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Run the direct fixed-partition QM/MM oracle")
    parser.add_argument("--config", default="qmmm.toml")
    parser.add_argument("--output", default="runs/qmmm/direct.json")
    arguments = parser.parse_args()
    result = write_oracle(arguments.config, arguments.output)
    print(
        json.dumps(
            {
                key: result[key]
                for key in (
                    "profile_id",
                    "reaction_span_kj_mol",
                    "energy_symmetry_residual_hartree",
                    "gradient_residual_hartree_per_bohr",
                    "technical_pass",
                    "multicode_validated",
                    "result_sha256",
                )
            },
            sort_keys=True,
        )
    )
