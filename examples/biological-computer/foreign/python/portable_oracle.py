from __future__ import annotations

import argparse
import json

from portable_backend import write_oracle


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Run direct Phase 9 portability evidence")
    parser.add_argument("--config", default="portable.toml")
    parser.add_argument("--output", default="runs/portable/direct-phase9.json")
    arguments = parser.parse_args()
    result = write_oracle(arguments.config, arguments.output)
    print(
        json.dumps(
            {
                key: result[key]
                for key in (
                    "profile_id",
                    "mps_available",
                    "mps_evidence_status",
                    "bulk_payload_bytes",
                    "bulk_abi_pass",
                    "killed_worker_pid",
                    "killed_worker_exitcode",
                    "recovery_worker_pid",
                    "checkpoint_pass",
                    "worker_loss_failure_validated",
                    "distributed_validated",
                    "device_loss_evidence_kind",
                    "device_loss_failure_validated",
                    "physical_device_loss_validated",
                    "portable_core_validated",
                    "phase9_validated",
                    "result_sha256",
                )
            },
            sort_keys=True,
        )
    )
