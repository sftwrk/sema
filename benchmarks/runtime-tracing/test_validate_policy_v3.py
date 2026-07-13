import copy
from pathlib import Path
import tempfile
import unittest

import validate_policy_v3 as validator


ROOT = Path(__file__).resolve().parent
POLICY = ROOT / "performance-policy-v3.json"
GATES = ROOT / "gates.json"
BUDGETS = ROOT / "budgets.json"


class PolicyV3Tests(unittest.TestCase):
    def policy(self) -> dict[str, object]:
        return validator.load_policy(POLICY)

    def issues(self, policy: dict[str, object]) -> list[str]:
        return validator.validate_policy(policy, GATES, BUDGETS)

    def test_reviewed_policy_and_superseded_files_pass(self) -> None:
        policy = self.policy()
        self.assertEqual(validator.canonical_policy_id(policy), validator.EXPECTED_POLICY_ID)
        self.assertEqual(self.issues(policy), [])

    def test_recomputed_looser_policy_cannot_self_authorize(self) -> None:
        policy = self.policy()
        rules = policy["rules"]
        assert isinstance(rules, list)
        rule = next(item for item in rules if item["id"] == "kernel-standard-median")
        rule["max"] = 200
        policy["policy_id"] = validator.canonical_policy_id(policy)
        issues = self.issues(policy)
        self.assertIn("policy identity is not the reviewed immutable v3 document", issues)
        self.assertIn("rule kernel-standard-median differs from the reviewed threshold", issues)

    def test_unknown_missing_duplicate_and_nonfinite_rules_fail(self) -> None:
        unknown = self.policy()
        unknown["rules"][0]["extra"] = True
        self.assertTrue(any("fields must be exactly" in issue for issue in self.issues(unknown)))

        missing = self.policy()
        missing["rules"] = missing["rules"][:-1]
        self.assertIn("rule manifest length mismatch", self.issues(missing))

        duplicate = self.policy()
        duplicate["rules"][1]["id"] = duplicate["rules"][0]["id"]
        self.assertTrue(any("duplicate" in issue for issue in self.issues(duplicate)))

        nonfinite = self.policy()
        nonfinite["rules"][0]["max"] = float("inf")
        self.assertTrue(any("non-finite" in issue for issue in self.issues(nonfinite)))

    def test_duplicate_json_fields_and_nonfinite_json_fail_loading(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "policy.json"
            for raw, message in (
                (b'{"schema":"a","schema":"b"}', "duplicate JSON field"),
                (b'{"max":NaN}', "non-finite JSON number"),
            ):
                path.write_bytes(raw)
                with self.assertRaisesRegex(validator.PolicyError, message):
                    validator.load_policy(path)

    def test_oversized_and_deep_documents_fail_closed(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "policy.json"
            path.write_bytes(b" " * (validator.MAX_POLICY_BYTES + 1))
            with self.assertRaisesRegex(validator.PolicyError, "exceeds"):
                validator.load_policy(path)

        policy = self.policy()
        nested = []
        for _ in range(validator.MAX_DEPTH + 2):
            nested = [nested]
        policy["unexpected"] = nested
        self.assertTrue(any("exceeds depth" in issue for issue in self.issues(policy)))

    def test_superseded_file_content_is_verified_not_only_declared(self) -> None:
        policy = self.policy()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            gates = root / "gates.json"
            budgets = root / "budgets.json"
            gates.write_text(GATES.read_text() + " ")
            budgets.write_text(BUDGETS.read_text() + " ")
            issues = validator.validate_policy(policy, gates, budgets)
        self.assertIn("superseded gates file digest mismatch", issues)
        self.assertIn("superseded budgets file digest mismatch", issues)

    def test_scope_and_migration_contracts_are_exact(self) -> None:
        policy = copy.deepcopy(self.policy())
        policy["migration"]["first_qualification"]["complete_matrices"] = 1
        del policy["workload_scopes"]["event_dense_standard"]["durability"]
        issues = self.issues(policy)
        self.assertIn("first qualification contract mismatch", issues)
        self.assertTrue(
            any("workload_scopes.event_dense_standard fields" in issue for issue in issues)
        )

    def test_noise_lane_and_controlled_host_contract_are_required(self) -> None:
        policy = self.policy()
        self.assertEqual(policy["required_lanes"][0], "noise_control")
        self.assertIn("noise_control", policy["workload_scopes"])
        rules = {rule["id"]: rule for rule in policy["rules"]}
        self.assertEqual(rules["noise-p95-absolute-delta"]["max"], 2.0)
        self.assertEqual(rules["noise-baseline-drift"]["max"], 2.0)

        invalid = copy.deepcopy(policy)
        invalid["controlled_host_preconditions"]["cpu_idle_min_pct"] = 89.9
        self.assertIn("controlled host precondition contract mismatch", self.issues(invalid))

    def test_debug_endpoint_thresholds_and_retained_counts_are_exact(self) -> None:
        policy = self.policy()
        rules = {rule["id"]: rule for rule in policy["rules"]}
        expected = {
            "debug-health-p95": (2.0, 120),
            "debug-manifest-p95": (5.0, 120),
            "debug-sources-p95": (5.0, 120),
            "debug-cold-first-page-p95": (25.0, 121),
            "debug-warm-event-pages-p95": (10.0, 1920),
        }
        self.assertEqual(rules["debug-web-p95-delta"]["max"], 7.5)
        self.assertEqual(
            {
                rule_id: (rules[rule_id]["max"], rules[rule_id]["minimum_retained_samples"])
                for rule_id in expected
            },
            expected,
        )

        invalid = copy.deepcopy(policy)
        endpoint = next(rule for rule in invalid["rules"] if rule["id"] == "debug-health-p95")
        endpoint["minimum_retained_samples"] = 119
        self.assertIn(
            "rule debug-health-p95 minimum retained samples mismatch",
            self.issues(invalid),
        )


if __name__ == "__main__":
    unittest.main()
