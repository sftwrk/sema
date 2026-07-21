from __future__ import annotations

import argparse
import json

from mace_off_backend import write_oracle


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Run direct MACE-OFF23 held-out molecular validation")
    parser.add_argument("--config", default="mace_off.toml")
    parser.add_argument("--output", required=True)
    args = parser.parse_args()
    result = write_oracle(args.config, args.output)
    print(json.dumps({key: result[key] for key in ("heldout_energy_rmse_mev_per_atom", "heldout_force_rmse_mev_per_angstrom", "conformal_coverage", "ood_uncertainty_ratio", "molecular_validated", "result_sha256")}, sort_keys=True))
