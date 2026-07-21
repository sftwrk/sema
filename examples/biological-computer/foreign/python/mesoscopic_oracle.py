from __future__ import annotations

import argparse
import json

from mesoscopic_backend import write_oracle


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Run the direct Phase 8 mesoscopic qualification")
    parser.add_argument("--config", default="mesoscopic.toml")
    parser.add_argument("--output", default="runs/mesoscopic/phase8-direct.json")
    arguments = parser.parse_args()
    result = write_oracle(arguments.config, arguments.output)
    print(
        json.dumps(
            {
                key: result[key]
                for key in (
                    "profile_id",
                    "observed_kd_micromolar",
                    "mass_relative_residual",
                    "spatial_cv",
                    "transfer_pass",
                    "readdy_validated",
                    "readdy_status",
                    "readdy_version",
                    "readdy_association_events",
                    "readdy_dissociation_events",
                    "physicell_status",
                    "physicell_validated",
                    "scientific_validated",
                    "result_sha256",
                )
            },
            sort_keys=True,
        )
    )
