from __future__ import annotations

import argparse
import json

from physicell_backend import write_profile


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Run the pinned PhysiCell profile directly")
    parser.add_argument("--config", default="physicell.toml")
    parser.add_argument("--output", default="runs/physicell/direct.json")
    arguments = parser.parse_args()
    result = write_profile(arguments.config, "direct", "", arguments.output)
    print(
        json.dumps(
            {
                key: result[key]
                for key in (
                    "release_asset_sha256",
                    "binary_sha256",
                    "host_architecture",
                    "technical_qualified",
                    "scientific_validated",
                    "result_sha256",
                )
            },
            sort_keys=True,
        )
    )
