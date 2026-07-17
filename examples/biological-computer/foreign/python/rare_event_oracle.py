from __future__ import annotations

import argparse
import json
from pathlib import Path

from rare_event_backend import PROJECT_ROOT, run_metadynamics


def main() -> None:
    parser = argparse.ArgumentParser(description="Run the pinned rare-event benchmark directly")
    parser.add_argument("--config", default=str(PROJECT_ROOT / "rare_event.toml"))
    parser.add_argument("--output", required=True)
    args = parser.parse_args()
    result = run_metadynamics(args.config, str(Path(args.output).resolve()))
    print(
        json.dumps(
            {
                "result_sha256": result["result_sha256"],
                "left_population_mean": result["left_population_mean"],
                "free_energy_difference_mean_kj_mol": result["free_energy_difference_mean_kj_mol"],
                "min_transitions": result["min_transitions"],
                "converged": result["converged"],
            },
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    main()
