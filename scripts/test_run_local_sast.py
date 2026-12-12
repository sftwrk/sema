#!/usr/bin/env python3
"""Pure adapter/policy tests and real temporary Git inventory tests; no scanner mocks."""
import copy
import datetime as dt
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock
import zipfile

import run_local_sast as sast


class ReportAdapters(unittest.TestCase):
    def setUp(self):
        self.row = {"path": "tools/transport.mjs", "scan_path": "tools/transport.mjs.js", "language": "javascript-typescript", "sha256": "a" * 64}
        self.expected = {self.row["scan_path"]: self.row}
        self.report = {"version": "1.30.2", "errors": [], "paths": {"scanned": list(self.expected)}, "results": []}

    def adapt(self, report=None):
        return sast.adapt_pattern_engine(report or self.report, self.expected, Path("/work/snapshot"), {"sema.javascript.dynamic-evaluation"}, "opengrep", "1.30.2")

    def add_finding(self):
        self.report["results"] = [{"check_id": "sema.javascript.dynamic-evaluation", "path": self.row["scan_path"], "start": {"line": 7}, "extra": {"message": "Dynamic evaluation", "severity": "ERROR", "is_ignored": False}}]

    def test_complete_clean_report(self):
        self.assertEqual(self.adapt(), [])

    def test_finding_preserves_original_mjs_and_content_binding(self):
        self.add_finding()
        result = self.adapt()[0]
        self.assertEqual(result["path"], "tools/transport.mjs")
        self.assertEqual(result["source_sha256"], "a" * 64)
        self.assertEqual(result["line"], 7)
        self.assertEqual(result["fingerprint"], sast.digest(sast.encoded({k: v for k, v in result.items() if k != "fingerprint"})))

    def test_separate_occurrences_on_one_line_have_separate_dispositions(self):
        self.add_finding()
        first = self.report["results"][0]
        first["start"]["col"] = 1
        first["end"] = {"line": 7, "col": 12}
        second = copy.deepcopy(first)
        second["start"]["col"] = 20
        second["end"]["col"] = 31
        self.report["results"].append(second)
        findings = self.adapt()
        self.assertNotEqual(findings[0]["fingerprint"], findings[1]["fingerprint"])
        triaged = sast.dispositions(findings, {"schema": "sema.sast-dispositions/v1", "reviews": []})
        self.assertEqual({row["location"]["column"] for row in triaged}, {1, 20})
        self.assertTrue(all(row["disposition"] == "untriaged" for row in triaged))

    def test_missing_extra_duplicate_and_skipped_source_fail(self):
        for paths in ({"scanned": []}, {"scanned": list(self.expected) + ["extra.js"]}, {"scanned": list(self.expected) * 2}, {"scanned": list(self.expected), "skipped": [{"path": "other.js"}]}):
            with self.subTest(paths=paths), self.assertRaises(sast.Incomplete):
                self.adapt({**self.report, "paths": paths})

    def test_semgrep_requires_explicit_empty_skipped_inventory(self):
        report = {**self.report, "version": "1.180.0", "paths": {"scanned": list(self.expected), "skipped": []}}
        self.assertEqual(sast.adapt_pattern_engine(report, self.expected, Path("/work/snapshot"), set(), "semgrep", "1.180.0"), [])
        errored = {"path": self.row["scan_path"], "reason": "analysis_failed_parser_or_internal_error"}
        for paths in ({"scanned": list(self.expected)}, {"scanned": list(self.expected), "skipped": [errored]}):
            with self.subTest(paths=paths), self.assertRaises(sast.Incomplete):
                sast.adapt_pattern_engine({**report, "paths": paths}, self.expected, Path("/work/snapshot"), set(), "semgrep", "1.180.0")

    def test_errors_schema_version_and_suppression_fail(self):
        for change in ({"errors": [{"type": "ParseError"}]}, {"version": "0.0.0"}, {"results": None}, {"paths": {}}):
            with self.subTest(change=change), self.assertRaises(sast.Incomplete):
                self.adapt({**self.report, **change})
        self.add_finding()
        self.report["results"][0]["extra"]["is_ignored"] = True
        with self.assertRaises(sast.Incomplete):
            self.adapt()

    def test_unknown_rule_and_outside_snapshot_fail(self):
        self.add_finding()
        for key, value in (("check_id", "fake.rule"), ("path", "/etc/source.js")):
            report = copy.deepcopy(self.report)
            report["results"][0][key] = value
            with self.subTest(key=key), self.assertRaises(sast.Incomplete):
                self.adapt(report)

    def test_zizmor_sarif_zero_exit_is_not_no_findings(self):
        row = {"path": ".github/workflows/build.yml", "scan_path": ".github/workflows/build.yml", "sha256": "b" * 64, "language": "actions"}
        report = {"version": "2.1.0", "runs": [{"tool": {"driver": {"name": "zizmor", "version": "1.30.1", "rules": [{"id": "zizmor/template-injection"}]}}, "invocations": [{"executionSuccessful": True}], "results": [{"ruleId": "zizmor/template-injection", "level": "error", "message": {"text": "Untrusted input"}, "locations": [{"physicalLocation": {"artifactLocation": {"uri": row["path"]}, "region": {"startLine": 11}}}]}]}]}
        findings = sast.adapt_zizmor(report, {row["path"]: row}, Path("/work/snapshot"), "1.30.1")
        self.assertEqual(len(findings), 1)
        triaged = sast.dispositions(findings, {"schema": "sema.sast-dispositions/v1", "reviews": []})
        self.assertEqual(triaged[0]["disposition"], "untriaged")
        report["runs"][0]["invocations"][0]["executionSuccessful"] = False
        with self.assertRaises(sast.Incomplete):
            sast.adapt_zizmor(report, {row["path"]: row}, Path("/work/snapshot"), "1.30.1")

    def test_zizmor_clean_file_sarif_has_no_rules(self):
        row = {"path": ".github/workflows/build.yml", "scan_path": ".github/workflows/build.yml", "sha256": "b" * 64, "language": "actions"}
        report = {"version": "2.1.0", "runs": [{"tool": {"driver": {"name": "zizmor", "version": "1.30.1"}}, "invocations": [{"executionSuccessful": True}], "results": []}]}
        self.assertEqual(sast.adapt_zizmor(report, {row["path"]: row}, Path("/work/snapshot"), "1.30.1"), [])
        report["runs"][0]["results"] = [{"ruleId": "zizmor/template-injection", "level": "error", "message": {"text": "Untrusted input"}, "locations": [{"physicalLocation": {"artifactLocation": {"uri": row["path"]}, "region": {"startLine": 11}}}]}]
        with self.assertRaises(sast.Incomplete):
            sast.adapt_zizmor(report, {row["path"]: row}, Path("/work/snapshot"), "1.30.1")


class WheelPayload(unittest.TestCase):
    PREFIX = "semgrep-1.180.0.data/purelib/semgrep/bin/"

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)

    def wheel(self, label, members, symlink=None):
        path = Path(self.temp.name) / (label + ".whl")
        with zipfile.ZipFile(path, "w") as archive:
            for name, data in members.items():
                archive.writestr(name, data)
            if symlink is not None:
                info = zipfile.ZipInfo(symlink)
                info.external_attr = 0o120777 << 16
                archive.writestr(info, "/usr/lib/libz.so.1")
        return path

    def row(self, libraries):
        return {"member": self.PREFIX + "semgrep-core", "library_prefix": self.PREFIX + "libs/", "libraries": libraries}

    def test_exact_executable_and_library_set(self):
        path = self.wheel("exact", {self.PREFIX + "semgrep-core": b"core", self.PREFIX + "libs/libpcre2-8.so.0": b"pcre"})
        self.assertEqual(sast.wheel_payload(path, self.row({"libpcre2-8.so.0": "a" * 64})), (b"core", {"libpcre2-8.so.0": b"pcre"}))

    def test_library_drift_and_nonregular_members_fail(self):
        core = {self.PREFIX + "semgrep-core": b"core"}
        # Unlocked libraries could shadow, and missing ones fall back to, host search paths.
        cases = (("extra", self.wheel("extra", {**core, self.PREFIX + "libs/libextra.so": b"x"}), {}),
                 ("missing", self.wheel("missing", core), {"libz.so.1": "a" * 64}),
                 ("symlink", self.wheel("symlink", core, symlink=self.PREFIX + "libs/libz.so.1"), {"libz.so.1": "a" * 64}))
        for label, path, libraries in cases:
            with self.subTest(label=label), self.assertRaises(sast.Incomplete):
                sast.wheel_payload(path, self.row(libraries))


class FindingDispositions(unittest.TestCase):
    def setUp(self):
        row = {"path": "app.py", "sha256": "a" * 64, "language": "python"}
        self.finding = sast.finding("sema.python.dynamic-evaluation", row, 2, "Dynamic evaluation", "ERROR")
        self.today = dt.date(2026, 10, 13)
        self.review = {"fingerprint": self.finding["fingerprint"], "language": "python", "status": "false-positive", "reviewer": "security-reviewer", "rationale": "Exact input is a compiler-owned constant with no external input path.", "reviewed": "2026-10-13", "expires": "2026-11-13"}

    def disposition(self, reviews, findings=None, language="all"):
        return sast.dispositions(findings if findings is not None else [self.finding], {"schema": "sema.sast-dispositions/v1", "reviews": reviews}, self.today, language)

    def test_exact_review_keeps_finding_visible(self):
        self.assertEqual(self.disposition([self.review])[0]["disposition"], "reviewed-false-positive")

    def test_expired_future_blanket_and_risk_acceptance_fail(self):
        for change in ({"expires": "2026-10-12"}, {"reviewed": "2026-10-14"}, {"expires": "2027-10-13"}, {"status": "accepted-risk"}, {"rationale": "ignore"}, {"language": "unknown"}, {"rule": "*"}):
            with self.subTest(change=change), self.assertRaises(sast.Incomplete):
                self.disposition([{**self.review, **change}])

    def test_stale_source_and_unknown_or_duplicate_reviews_fail(self):
        changed = sast.finding("sema.python.dynamic-evaluation", {"path": "app.py", "sha256": "b" * 64, "language": "python"}, 2, "Dynamic evaluation", "ERROR")
        for reviews, findings in (([self.review], [changed]), ([self.review], []), ([self.review, self.review], [self.finding])):
            with self.subTest(reviews=reviews), self.assertRaises(sast.Incomplete):
                self.disposition(reviews, findings)

    def test_language_lane_rejects_stale_own_review(self):
        with self.assertRaises(sast.Incomplete):
            self.disposition([self.review], [], "python")
        self.assertEqual(self.disposition([self.review], [], "rust"), [])


class SourceInventory(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.git("init", "--quiet")
        self.git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "--allow-empty", "-m", "inventory fixture", "--quiet")
        revision = self.git("rev-parse", "HEAD").strip()
        declarations = []
        for i, name in enumerate(sorted(sast.SUBMODULES)):
            declarations.append(f'[submodule "fixture-{i}"]\n path = {name}\n url = https://example.invalid/{i}\n')
            self.git("update-index", "--add", "--cacheinfo", f"160000,{revision},{name}")
            (self.root / name).mkdir(parents=True)
        (self.root / ".gitmodules").write_text("\n".join(declarations))
        for name in ("src/lib.rs", "scripts/tool.py", "tools/start.mjs", "tools/stop.cjs", "tools/types.mts", "tools/types.cts", "debug-ui/src/app.tsx", ".github/workflows/build.yml", "actions/local/action.yaml"):
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("# fixture\n")

    def tearDown(self):
        self.temp.cleanup()

    def git(self, *args):
        return subprocess.check_output(["git", "-C", str(self.root), *args], stderr=subprocess.PIPE, text=True, timeout=30)

    def test_all_firstparty_extensions_and_actions_included(self):
        rows = sast.inventory(self.root)["sources"]
        self.assertEqual({r["language"] for r in rows}, set(sast.LANGUAGES))
        self.assertEqual(next(r for r in rows if r["path"] == "tools/start.mjs")["scan_path"], "tools/start.mjs.js")

    def test_untracked_new_source_and_stale_bytes_change_inventory(self):
        before = sast.inventory(self.root)
        (self.root / "scripts/tool.py").write_text("print('changed')\n")
        self.assertNotEqual(before, sast.inventory(self.root))
        (self.root / "tools/new.cjs").write_text("export const value = 1;\n")
        created = next(row for row in sast.inventory(self.root)["sources"] if row["path"] == "tools/new.cjs")
        self.assertEqual(created["sha256"], sast.sha(self.root / "tools/new.cjs"))

    def test_generated_boundary_cannot_hide_tracked_source(self):
        target = self.root / "node_modules/owned.js"
        target.parent.mkdir()
        target.write_text("owned\n")
        self.assertNotIn("node_modules/owned.js", {row["path"] for row in sast.inventory(self.root)["sources"]})
        self.git("add", "node_modules/owned.js")
        admitted = next(row for row in sast.inventory(self.root)["sources"] if row["path"] == "node_modules/owned.js")
        self.assertEqual(admitted["sha256"], sast.sha(target))
        target.write_text("changed committed source\n")
        changed = next(row for row in sast.inventory(self.root)["sources"] if row["path"] == "node_modules/owned.js")
        self.assertNotEqual(admitted["sha256"], changed["sha256"])
        target.unlink()
        target.symlink_to(self.root / "tools/start.mjs")
        with self.assertRaises(sast.Incomplete):
            sast.inventory(self.root)

    def test_unreadable_authored_directory_cannot_disappear_from_coverage(self):
        blocked = self.root / "authored"
        blocked.mkdir()
        (blocked / "consumer.py").write_text("eval(input())\n")
        self.git("add", "authored/consumer.py")
        original = os.scandir

        def unavailable(path):
            if Path(path) == blocked:
                raise PermissionError("injected filesystem enumeration failure")
            return original(path)

        with mock.patch.object(os, "scandir", side_effect=unavailable):
            with self.assertRaises(sast.Incomplete):
                sast.inventory(self.root)

    def test_non_gitlink_or_symlink_boundary_rejected(self):
        (self.root / "external").symlink_to(self.root / "tools", target_is_directory=True)
        with self.assertRaises(sast.Incomplete):
            sast.inventory(self.root)
        (self.root / "external").unlink()
        self.git("update-index", "--force-remove", "flymatter")
        with self.assertRaises(sast.Incomplete):
            sast.inventory(self.root)

    def test_committed_link_into_the_source_root_is_recorded_not_traversed(self):
        # The harness materializes skills as committed links into its gitlink (.claude/skills/x -> ../../.harness/...).
        (self.root / ".harness/skill").mkdir()
        (self.root / ".harness/skill/hidden.py").write_text("eval(input())\n")
        (self.root / ".claude/skills").mkdir(parents=True)
        link = self.root / ".claude/skills/skill"
        link.symlink_to("../../.harness/skill", target_is_directory=True)
        self.git("add", ".claude/skills/skill")
        result = sast.inventory(self.root)
        self.assertNotIn(".claude/skills/skill/hidden.py", {row["path"] for row in result["sources"]})
        recorded = next(row for row in result["excluded"] if row["path"] == ".claude/skills/skill")
        self.assertIn("committed link to ../../.harness/skill", recorded["reason"])
        outside = tempfile.TemporaryDirectory()
        self.addCleanup(outside.cleanup)
        link.unlink()
        link.symlink_to(outside.name, target_is_directory=True)
        self.git("add", ".claude/skills/skill")
        with self.assertRaises(sast.Incomplete):
            sast.inventory(self.root)

    def test_artifact_traversal_and_symlink_rejected(self):
        (self.root / "link.py").symlink_to(self.root / "scripts/tool.py")
        for name in ("../outside.py", "/etc/passwd", "link.py"):
            with self.subTest(name=name), self.assertRaises(sast.Incomplete):
                sast.relative_file(self.root, name)


class InterpreterLibrary(unittest.TestCase):
    """The scrubbed child environment drops LD_LIBRARY_PATH; a shared libpython must still load in the vendor child."""

    def library_dir(self, system, shared, present=(), libdir="/opt/hostedtoolcache/Python/3.12.12/x64/lib"):
        """`present`: directories (under a temporary root) that hold libpython; the base prefix is <root>/tool."""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in present:
                (root / name).mkdir(parents=True)
                (root / name / "libpython3.12.so.1.0").write_bytes(b"")
            config = {"Py_ENABLE_SHARED": shared, "INSTSONAME": "libpython3.12.so.1.0",
                      "LIBDIR": str(root / libdir.lstrip("/"))}
            with mock.patch.object(sast.platform, "system", return_value=system), \
                    mock.patch.object(sast.sysconfig, "get_config_var", config.get), \
                    mock.patch.object(sast.sys, "base_prefix", str(root / "tool")):
                found = sast.interpreter_library_dir()
            return None if found is None else found.relative_to(root)

    def test_a_relocated_tool_cache_hands_its_own_lib_to_the_child(self):
        # setup-python's builds are configured for /opt/hostedtoolcache; a self-hosted runner unpacks them under
        # _work/_tool, where the build-time LIBDIR does not exist.
        self.assertEqual(self.library_dir("Linux", 1, present=["tool/lib"]), Path("tool/lib"))

    def test_a_library_only_at_the_build_libdir_is_found_there(self):
        self.assertEqual(self.library_dir("Linux", 1, present=["opt/hostedtoolcache/Python/3.12.12/x64/lib"]),
                         Path("opt/hostedtoolcache/Python/3.12.12/x64/lib"))

    def test_no_known_location_sets_no_override(self):
        self.assertIsNone(self.library_dir("Linux", 1))

    def test_static_or_non_linux_builds_need_no_override(self):
        self.assertIsNone(self.library_dir("Linux", 0, present=["tool/lib"]))
        self.assertIsNone(self.library_dir("Darwin", 1, present=["tool/lib"]))

    def test_the_vendor_check_runs_with_the_interpreter_library(self):
        with mock.patch.object(sast, "interpreter_library_dir", return_value=Path("/lib/python")), mock.patch.object(sast, "run", return_value={"exit_code": 0}) as run:
            sast.vendor_check(Path("/src"), Path("/work"))
        self.assertEqual(run.call_args.kwargs["library_dir"], Path("/lib/python"))
        self.assertEqual(run.call_args.args[0], [sys.executable, "/src/scripts/validate_rust_vendor.py"])

    def test_the_child_loads_with_that_environment(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            command = sast.run([sys.executable, "-I", "-c", "import sys; print(sys.version_info[:2])"], work, work, "probe", 60, library_dir=sast.interpreter_library_dir())
            self.assertEqual(command["exit_code"], 0, (work / "logs/probe.log").read_text())


@unittest.skipUnless(os.name == "posix", "local SAST engines are supported on Darwin/Linux")
class CancellationOwnership(unittest.TestCase):
    def test_termination_reaps_the_scanner_and_its_owned_child(self):
        worker = """
import json, os, subprocess, sys
from pathlib import Path
child = subprocess.Popen([sys.executable, '-I', '-B', '-c', 'import time; time.sleep(60)'])
Path(sys.argv[1], 'ready.json').write_text(json.dumps([os.getpid(), child.pid]))
child.wait(timeout=60)
"""
        supervisor = """
import sys
from pathlib import Path
sys.path.insert(0, sys.argv[1])
import run_local_sast as sast
work = Path(sys.argv[2])
try:
    with sast.cancellation_signals():
        sast.run([sys.executable, '-I', '-B', '-c', sys.argv[3], str(work)], work, work, 'cancel', timeout=30)
except InterruptedError:
    (work / 'cancelled').write_text('owned execution interrupted')
"""
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            argv = [sys.executable, "-I", "-B", "-c", supervisor, str(Path(sast.__file__).parent), str(work), worker]
            with subprocess.Popen(argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True) as owner:
                try:
                    deadline = time.monotonic() + 10
                    while not (work / "ready.json").exists() and owner.poll() is None and time.monotonic() < deadline:
                        time.sleep(0.01)
                    self.assertTrue((work / "ready.json").exists(), "owned process tree did not become ready")
                    children = json.loads((work / "ready.json").read_text())
                    owner.send_signal(signal.SIGTERM)
                    stdout, stderr = owner.communicate(timeout=10)
                    self.assertEqual(owner.returncode, 0, (stdout, stderr))
                    self.assertTrue((work / "cancelled").is_file())
                    for pid in children:
                        deadline = time.monotonic() + 10
                        while time.monotonic() < deadline:
                            try:
                                os.kill(pid, 0)
                            except ProcessLookupError:
                                break
                            time.sleep(0.01)
                        else:
                            self.fail(f"owned process {pid} survived cancellation")
                finally:
                    if owner.poll() is None:
                        owner.kill()
                        owner.wait(timeout=10)


if __name__ == "__main__":
    unittest.main()
