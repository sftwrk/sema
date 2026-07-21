from __future__ import annotations

import argparse
import json

from insulin_backend import write_oracle


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Reproduce the pinned human-insulin thermodynamics model")
    parser.add_argument("--config", default="insulin.toml")
    parser.add_argument("--output", default="runs/insulin/direct.json")
    result = write_oracle(parser.parse_args().config, parser.parse_args().output)
    print(
        json.dumps(
            {
                key: result[key]
                for key in (
                    "profile_id",
                    "modeled_binding_free_energy_kj_mol",
                    "free_energy_residual_kj_mol",
                    "combined_z_score",
                    "validated",
                    "result_sha256",
                )
            },
            sort_keys=True,
        )
    )
