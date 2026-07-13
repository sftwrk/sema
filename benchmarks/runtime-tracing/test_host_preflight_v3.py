import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import host_preflight_v3


POLICY = {
    "power_mode": "performance",
    "cpu_idle_min_pct": 90.0,
    "cpu_idle_window_s": 60,
    "load_per_logical_cpu_1m_max": 0.10,
    "swap_growth_bytes_max": 0,
    "pageout_growth_pages_max": 0,
}


def command(output: str, returncode: int = 0) -> dict[str, object]:
    return {"command": ["probe"], "returncode": returncode, "output": output, "error": None}


def valid_host() -> dict[str, object]:
    host = {
        "system": "Darwin",
        "architecture": "arm64",
        "hardware_model": "Mac14,6",
        "os_product_version": "15.5",
        "os_build_version": "24F74",
        "logical_cpus": 10,
        "load_per_logical_cpu_1m": 0.05,
        "commands": {
            "hardware_model": command("hw.model: Mac14,6\n"),
            "os_product_version": command("15.5\n"),
            "os_build_version": command("24F74\n"),
            "power": command("Now drawing from 'AC Power'\n"),
            "power_mode": command(
                "Battery Power:\n lowpowermode 1\nAC Power:\n lowpowermode 0\n highpowermode 1\n"
            ),
            "thermal": command("Note: No thermal warning level has been recorded\n"),
            "memory_pressure": command("vm.memory_pressure: 0\n"),
            "swap_before": command("vm.swapusage: total = 1024.00M used = 1.00M free = 1023.00M\n"),
            "vm_before": command("Pageouts: 12.\n"),
            "cpu_window": command("CPU usage: 2.0% user, 3.0% sys, 95.0% idle\n"),
            "swap_after": command("vm.swapusage: total = 1024.00M used = 1.00M free = 1023.00M\n"),
            "vm_after": command("Pageouts: 12.\n"),
        },
    }
    identity = {
        field: host[field]
        for field in (
            "system",
            "architecture",
            "hardware_model",
            "os_product_version",
            "os_build_version",
        )
    }
    host["identity_sha256"] = host_preflight_v3.hashlib.sha256(
        host_preflight_v3.canonical_json(identity).encode()
    ).hexdigest()
    return host


class HostPreflightTests(unittest.TestCase):
    def test_valid_darwin_arm64_host_passes(self) -> None:
        self.assertEqual(host_preflight_v3.evaluate_host(valid_host(), POLICY), [])

    def test_unified_high_power_mode_passes_and_automatic_fails(self) -> None:
        host = valid_host()
        commands = host["commands"]
        assert isinstance(commands, dict)
        commands["power_mode"] = command("AC Power:\n powermode 2\n")
        self.assertEqual(host_preflight_v3.evaluate_host(host, POLICY), [])

        commands["power_mode"] = command("AC Power:\n powermode 0\n")
        issues = host_preflight_v3.evaluate_host(host, POLICY)
        self.assertTrue(any("high-power" in issue for issue in issues))
        self.assertFalse(any("low-power" in issue for issue in issues))

    def test_each_control_is_fail_closed(self) -> None:
        host = valid_host()
        host["architecture"] = "x86_64"
        host["load_per_logical_cpu_1m"] = 0.11
        commands = host["commands"]
        assert isinstance(commands, dict)
        commands["power"] = command("Now drawing from 'Battery Power'\n")
        commands["power_mode"] = command(
            "Battery Power:\n lowpowermode 0\nAC Power:\n lowpowermode 1\n highpowermode 0\n"
        )
        commands["thermal"] = command("Thermal warning level: 1\n")
        commands["memory_pressure"] = command("urgent", 1)
        commands["cpu_window"] = command("CPU usage: 20.0% user, 10.0% sys, 70.0% idle\n")
        commands["swap_after"] = command(
            "vm.swapusage: total = 1024.00M used = 2.00M free = 1022.00M\n"
        )
        commands["vm_after"] = command("Pageouts: 13.\n")

        issues = host_preflight_v3.evaluate_host(host, POLICY)

        self.assertGreaterEqual(len(issues), 8)
        self.assertTrue(any("Darwin arm64" in issue for issue in issues))
        self.assertTrue(any("swap growth" in issue for issue in issues))
        self.assertTrue(any("pageout growth" in issue for issue in issues))

    def test_missing_high_power_mode_and_host_build_are_invalid(self) -> None:
        host = valid_host()
        host["os_build_version"] = ""
        commands = host["commands"]
        assert isinstance(commands, dict)
        commands["power_mode"] = command(
            "Battery Power:\n lowpowermode 1\nAC Power:\n lowpowermode 0\n"
        )

        issues = host_preflight_v3.evaluate_host(host, POLICY)

        self.assertTrue(any("high-power" in issue for issue in issues))
        self.assertTrue(any("os_build_version" in issue for issue in issues))

    def test_probe_failure_writes_invalid_evidence(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            policy = root / "policy.json"
            output = root / "preflight.json"
            policy.write_text(json.dumps({"controlled_host_preconditions": POLICY}))
            argv = [
                "host_preflight_v3.py",
                "--policy",
                str(policy),
                "--json-out",
                str(output),
            ]
            with (
                mock.patch.object(sys, "argv", argv),
                mock.patch.object(
                    host_preflight_v3, "collect_host", side_effect=OSError("probe failed")
                ),
            ):
                self.assertEqual(host_preflight_v3.main(), 1)

            evidence = json.loads(output.read_text())
            self.assertEqual(evidence["schema"], host_preflight_v3.SCHEMA)
            self.assertEqual(evidence["status"], "INVALID")
            self.assertIn("probe failed", evidence["issues"][0])


if __name__ == "__main__":
    unittest.main()
