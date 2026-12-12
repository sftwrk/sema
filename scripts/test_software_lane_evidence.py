#!/usr/bin/env python3
"""Consumer-visible receipt boundaries. These are not software qualification runs."""
from __future__ import annotations

import base64
import copy
import hashlib
import io
import json
import os
from pathlib import Path, PureWindowsPath
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
import zipfile
from contextlib import redirect_stderr

import software_lane_evidence as evidence
import software_lane_environment as environment


class ReceiptBoundaries(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.directory = Path(self.temporary.name).resolve()
        self.root = self.directory / "source"
        self.work = self.directory / "work"
        self.root.mkdir()
        self.work.mkdir()
        self.receipt = self.directory / "receipt.json"

    def put(self, path, value):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(evidence.canonical(value))

    def test_lossless_manifest_integers_and_typed_comparison(self):
        value = evidence.loads(b'{"limit":18446744073709551615,"next":18446744073709551614}')
        self.assertNotEqual(value["limit"], value["next"])
        self.assertEqual(evidence.loads(evidence.canonical(value)), value)
        with self.assertRaises(evidence.Incomplete):
            evidence.equal({"count": True}, {"count": 1}, "observation")
        with self.assertRaises(evidence.Incomplete):
            evidence.equal({"count": 1.0}, {"count": 1}, "observation")

    def test_duplicate_nonfinite_and_deep_json_fail_closed(self):
        for raw in (b'{"schema":"a","schema":"b"}', b'{"n":NaN}', b'{"n":1e999}', b'[' * 66 + b'0' + b']' * 66):
            with self.subTest(raw=raw[:30]), self.assertRaises(evidence.Incomplete):
                evidence.loads(raw)

    def test_unknown_receipt_cannot_be_promoted_by_pass_bit(self):
        self.put(self.receipt, {"schema": evidence.SCHEMA, "lane": "graphrag-serving", "pass": True})
        with self.assertRaisesRegex(evidence.Incomplete, "software receipt: unknown/missing"):
            evidence.validate(self.receipt, self.root, self.directory / "missing-binary", verification_tools={})

    def test_cli_rejects_unknown_receipt_without_success_output(self):
        self.put(self.receipt, {"schema": evidence.SCHEMA, "pass": True})
        tools = self.directory / "tools.json"
        self.put(tools, {})
        error = io.StringIO()
        with redirect_stderr(error):
            code = evidence.main(["validate", "--receipt", str(self.receipt), "--root", str(self.root), "--binary", str(self.directory / "none"), "--verification-tools", str(tools)])
        self.assertEqual(code, 1)
        self.assertIn("INCOMPLETE", error.getvalue())

    def test_public_producer_refuses_in_source_work_before_execution(self):
        nested = self.root / "lane"
        nested.mkdir()
        with self.assertRaisesRegex(evidence.Incomplete, "outside source"):
            evidence.produce("graphrag-serving", self.root, nested, self.directory / "binary", {}, self.directory / "build.json", self.receipt, verification_tools={})
        self.assertFalse(self.receipt.exists())
        self.assertEqual(list(nested.iterdir()), [])

    def test_public_producer_does_not_overwrite_or_reuse_work(self):
        (self.work / "prior-failure.log").write_text("retain me")
        with self.assertRaisesRegex(evidence.Incomplete, "fresh empty"):
            evidence.produce("graphrag-serving", self.root, self.work, self.directory / "binary", {}, self.directory / "build.json", self.receipt, verification_tools={})
        self.assertEqual((self.work / "prior-failure.log").read_text(), "retain me")
        self.assertFalse(self.receipt.exists())

    def test_receipt_inside_work_and_input_symlinks_are_rejected(self):
        with self.assertRaisesRegex(evidence.Incomplete, "outside work"):
            evidence.fresh(self.root, self.work, self.work / "receipt.json")
        outside = self.directory / "outside"
        outside.write_bytes(b"artifact")
        link = self.work / "linked"
        try:
            link.symlink_to(outside)
        except OSError as error:
            self.skipTest(f"test host cannot create symlinks: {error}")
        with self.assertRaisesRegex(evidence.Incomplete, "symlink"):
            evidence.inventory(self.work)
        with self.assertRaisesRegex(evidence.Incomplete, "symlink"):
            evidence.relative_file(self.work, "linked")
        with self.assertRaisesRegex(evidence.Incomplete, "unsafe artifact"):
            evidence.relative_file(self.work, "../outside")

    def test_cache_symlink_identity_binds_lexical_target_and_bytes(self):
        cache = self.directory / "cache"
        cache.mkdir()
        payload = cache / "blob"
        payload.write_bytes(b"genuine bytes")
        link = cache / "asset"
        try:
            link.symlink_to(payload)
        except OSError as error:
            self.skipTest(f"test host cannot create symlinks: {error}")
        admitted = evidence.identity(link, allow_link=True, confined=cache)
        self.assertEqual(admitted["path"], str(link))
        self.assertEqual(admitted["resolved"], str(payload))
        self.assertEqual(admitted["links"][-1]["target"], str(payload))
        outside = self.directory / "outside"
        outside.write_bytes(payload.read_bytes())
        link.unlink()
        link.symlink_to(outside)
        with self.assertRaisesRegex(evidence.Incomplete, "escapes admitted root"):
            evidence.identity(link, allow_link=True, confined=cache)

    def test_credential_files_are_refused_before_ingestion(self):
        for name in ("token", ".env", "credentials.json", "private.pem"):
            path = self.directory / name
            path.write_text("not a real credential")
            with self.subTest(name=name), self.assertRaisesRegex(evidence.Incomplete, "credential-like"):
                evidence.identity(path)

    def test_relocation_preserves_original_command_bytes(self):
        command = {"argv": ["/actual/sema", "run", "/original/work/project"], "cwd": "/original/work"}
        self.put(self.work / "command.json", command)
        before = evidence.inventory(self.work)
        relocated = self.directory / "relocated"
        shutil.copytree(self.work, relocated)
        evidence.equal(evidence.inventory(relocated), before, "relocated artifacts")
        self.assertEqual(evidence.load(relocated / "command.json"), command)
        self.put(relocated / "command.json", {**command, "cwd": str(relocated)})
        with self.assertRaises(evidence.Incomplete):
            evidence.equal(evidence.inventory(relocated), before, "rewritten history")

    def test_exact_inventory_rejects_added_missing_and_mutated_artifacts(self):
        path = self.work / "raw.stdout"
        path.write_bytes(b"original output")
        before = evidence.inventory(self.work)
        (self.work / "extra").write_bytes(b"extra")
        with self.assertRaises(evidence.Incomplete):
            evidence.equal(evidence.inventory(self.work), before, "inventory")
        (self.work / "extra").unlink()
        path.write_bytes(b"changed output")
        with self.assertRaises(evidence.Incomplete):
            evidence.equal(evidence.inventory(self.work), before, "inventory")
        path.unlink()
        with self.assertRaises(evidence.Incomplete):
            evidence.equal(evidence.inventory(self.work), before, "inventory")

    def test_retained_build_inputs_reject_switched_payload_and_extra_record(self):
        tool = self.directory / "actual-tool"
        tool.write_bytes(b"actual retained tool payload")
        records = {}
        evidence.retain(self.work, records, tool)
        expected = copy.deepcopy(records)
        evidence.validate_retained(self.work, records, expected)
        artifact = self.work / records[str(tool)]["artifact"]
        artifact.write_bytes(b"different tool payload")
        with self.assertRaisesRegex(evidence.Incomplete, "retained build input changed"):
            evidence.validate_retained(self.work, records, expected)
        artifact.write_bytes(tool.read_bytes())
        records["/not-an-input"] = copy.deepcopy(records[str(tool)])
        with self.assertRaisesRegex(evidence.Incomplete, "exact source/tool/subject"):
            evidence.validate_retained(self.work, records, expected)

    def test_biology_parent_hash_membership_is_not_recursive_validation(self):
        frame = self.directory / "frame-before.response"
        frame.write_bytes(b"not sufficient even when the digest occurs")
        parent = self.directory / "parent.json"
        self.put(parent, {"schema": evidence.SCHEMA, "lane": "biology-live-atomic", "proof": {"artifacts": {frame.name: evidence.sha(frame)}}, "pass": True})
        settings = {"frame": str(frame), "frame_producer_evidence": str(parent)}
        with self.assertRaisesRegex(evidence.Incomplete, "software receipt: unknown/missing"):
            evidence.parent_identity("biology-decode", self.root, self.directory / "binary", settings, {}, {}, set(), {})

    def test_biology_parent_cycles_are_rejected_before_artifact_loading(self):
        with self.assertRaisesRegex(evidence.Incomplete, "cyclic"):
            evidence.validate(self.receipt, self.root, self.directory / "binary", verification_tools={}, _stack={str(self.receipt)})

    def test_required_builds_cannot_be_replaced_by_platform_pass_flags(self):
        with self.assertRaisesRegex(evidence.Incomplete, "compiled prerequisites"):
            evidence.prerequisites_for("scientific-modular-performance", {"builds": {"macos-arm64": str(self.receipt)}, "environments": {}})
        with self.assertRaisesRegex(evidence.Incomplete, "compiled prerequisites"):
            evidence.prerequisites_for("quarks-upstream-oracle", {"builds": {}, "environments": {"quarks_python": {}}})

    def test_interpreter_authorization_is_lexical_not_same_base_binary(self):
        # The guard runs before any metadata subprocess or receipt-selected Git.
        settings = {"quarks_python": str(self.directory / "other-venv/bin/python")}
        prerequisites = {"builds": {}, "environments": {"quarks_python": {"git": "/untrusted/git"}}}
        repo = Path(__file__).resolve().parents[1]
        with self.assertRaisesRegex(evidence.Incomplete, "exact lexical caller authorization"):
            evidence.environment_identities("quarks-upstream-oracle", repo, settings, prerequisites, {"python": str(Path(sys.executable).absolute()), "git": "/trusted/git"})

    def test_copied_biological_parent_cannot_launder_original_receipt(self):
        parent = self.directory / "parent.json"
        frame = self.directory / "frame-before.response"
        parent.write_text('{"actual":"retained parent bytes"}')
        frame.write_bytes(b"actual retained frame bytes")
        shutil.copyfile(parent, self.work / "parent.json")
        shutil.copyfile(frame, self.work / "frame.sepf")
        settings = {"frame_producer_evidence": str(parent), "frame": str(frame)}
        proof = {"producer": "parent.json", "frame": "frame.sepf"}
        evidence.linked_parent_artifacts("biology-decode", self.work, settings, proof)
        (self.work / "parent.json").write_text('{"pass":true,"not":"the recursively validated parent"}')
        with self.assertRaisesRegex(evidence.Incomplete, "copied biological parent differs"):
            evidence.linked_parent_artifacts("biology-decode", self.work, settings, proof)

    def test_scientific_shell_or_diagnostic_command_cannot_supply_build_evidence(self):
        # Command-parser inputs only; neither fixture is a qualification receipt.
        build = {"host": {"system": "Darwin", "machine": "arm64"}, "source_root": "/actual/source", "producer": {"path": "/actual/python"}, "subjects": [{"path": "/actual/target/release/sema"}], "tools": {name: {"path": "/actual/" + name, "sha256": "a" * 64} for name in ("cargo", "rustc")}}
        self.put(self.work / "executor.json", {"tools": {name: {"path": row["path"], "binary_sha256": row["sha256"]} for name, row in build["tools"].items()}})
        self.put(self.work / "attempts.json", [{"command": "command.json", "report": "report.json"}])
        paths = {"executor": "executor.json", "attempts": "attempts.json", "command": "command.json", "report": "report.json", "shard": "shard.json"}
        args = ["/actual/python", "-I", "-B", "/actual/source/benchmarks/scientific-modular/benchmark.py", "--sema", "/actual/target/release/sema", "--rustc", "/actual/rustc", "--cargo", "/actual/cargo", "--json-out", "/actual/shard.json", "--report-out", "/actual/report.json"]
        command = {"argv": args, "cwd": "/actual/source", "pid": 123, "started": 1.0, "finished": 2.0, "exit_code": 0, "timed_out": False, "stdout": "stdout", "stderr": "stderr"}
        changed = copy.deepcopy(command)
        changed["argv"][0] = "/bin/sh"
        self.put(self.work / "command.json", changed)
        with self.assertRaisesRegex(evidence.Incomplete, "source-bound native benchmark producer"):
            evidence.scientific_build_binding("macos-arm64", self.work, paths, build)
        changed = copy.deepcopy(command)
        changed["argv"] += ["--samples", "1"]
        self.put(self.work / "command.json", changed)
        with self.assertRaisesRegex(evidence.Incomplete, "canonical isolated Python"):
            evidence.scientific_build_binding("macos-arm64", self.work, paths, build)

    def test_native_http_receipt_rejects_reserved_unowned_service(self):
        repo = Path(__file__).resolve().parents[1]
        native = evidence.module(repo, False)
        self.put(self.work / "http.json", [])
        (self.work / "server.stdout").write_text("")
        (self.work / "server.stderr").write_text("")
        self.put(self.work / "server.command.json", {"argv": [str(self.directory / "sema"), "run", str(self.work / "project")], "cwd": str(self.work / "project"), "stdout": "server.stdout", "stderr": "server.stderr", "pid": 42523, "port": 8790, "started": 1.0, "finished": 2.0, "exit_code": 0, "port_rebind": 8790})
        proof = {"kind": "http", "requests": "http.json", "lifecycle": "server.command.json", "limitations": [], "artifacts": {row["path"]: row["sha256"] for row in evidence.inventory(self.work)}}
        with self.assertRaisesRegex(RuntimeError, "unowned|reserved|PID|port|lifecycle"):
            native.validate("graphrag-serving", repo, self.work, self.directory / "sema", {}, proof)

    def test_scientific_build_host_cannot_be_relabelled(self):
        with self.assertRaisesRegex(evidence.Incomplete, "scientific native build host"):
            evidence.scientific_build_binding("windows-x86_64", self.work, {}, {"host": {"system": "Linux", "machine": "x86_64"}})

    def test_relocated_nested_identities_reject_unknown_fields_and_malformed_links(self):
        source = self.directory / "retained-source"
        source.write_bytes(b"actual bytes retained independently of original location")
        original = evidence.identity(source)

        def admit(position, row):
            tools, dependencies, packaging, subjects = {}, [], {}, []
            if position == "tool":
                tools["cargo"] = row
            elif position == "subject":
                subjects.append(row)
            elif position == "dependency-manifest":
                dependencies.append({"id": "registry-package", "manifest": row, "files": []})
            else:
                packaging["maturin"] = {"version": "1.14.1", "files": [row]}
            return evidence.retained_origins(tools, dependencies, packaging, {}, subjects, Path)

        for position in ("tool", "subject", "dependency-manifest", "packaging-file"):
            expected = admit(position, copy.deepcopy(original))
            self.assertIn(str(source), expected)
            mutations = [
                {"pass": True},
                {"resolved": "relative/not-an-identity"},
                {"resolved": False},
                {"links": {}},
                {"links": [{"path": str(source)}]},
                {"links": [{"path": str(source), "target": "target", "pass": True}]},
                {"links": [{"path": str(source), "target": False}]},
                {"links": [{"path": str(source), "target": ""}]},
                {"links": [{"path": str(self.directory / "unrelated"), "target": "target"}]},
                {"links": [{"path": str(source), "target": "target"}, {"path": str(source), "target": "target"}]},
            ]
            for mutation in mutations:
                with self.subTest(position=position, mutation=mutation), self.assertRaises(evidence.Incomplete):
                    admit(position, {**copy.deepcopy(original), **mutation})
        # A relocated validator must not need the original file merely to reject
        # malformed nested records; schema admission is independent of live paths.
        source.unlink()
        with self.assertRaises(evidence.Incomplete):
            admit("dependency-manifest", {**original, "links": [{"path": str(source), "target": None}]})

    def test_published_dependency_module_names_are_not_credentials(self):
        # winnow ships src/token/, windows-sys src/Windows/Win32/Security/Credentials/: public module directories.
        package = self.directory / "cargo-home/registry/src/index/winnow-0.7.15"
        (package / "src/token").mkdir(parents=True)
        (package / "Cargo.toml").write_text("[package]\nname = \"winnow\"\n")
        (package / "src/token/mod.rs").write_text("// public module\n")
        file = {"path": "src/token/mod.rs", "bytes": 16, "sha256": "0" * 64}
        dependency = {"id": "winnow", "manifest": evidence.identity(package / "Cargo.toml"), "files": [file]}
        origins = evidence.retained_origins({}, [dependency], {}, {}, [], Path)
        self.assertIn(str(package / "src/token/mod.rs"), origins)
        evidence.identity(package / "src/token/mod.rs", public_within=package)
        # Only the inside of the package is exempt: a credential name on the way to it, or outside it, still fails.
        private = self.directory / "credentials/registry/winnow-0.7.15"
        with self.assertRaisesRegex(evidence.Incomplete, "invalid/private retained input origin"):
            evidence.retained_origins({}, [{**dependency, "manifest": {**dependency["manifest"], "path": str(private / "Cargo.toml"), "resolved": str(private / "Cargo.toml")}}], {}, {}, [], Path)
        with self.assertRaisesRegex(evidence.Incomplete, "credential-like input refused"):
            evidence.identity(package / "src/token/mod.rs")
        with self.assertRaisesRegex(evidence.Incomplete, "outside its published package"):
            evidence.identity(package / "src/token/mod.rs", public_within=self.directory / "elsewhere")

    def test_retained_byte_counts_are_not_pass_booleans(self):
        item = {"path": "/source/tool", "resolved": "/source/tool", "links": [], "bytes": True, "sha256": "0" * 64}
        with self.assertRaisesRegex(evidence.Incomplete, "typed retained byte count"):
            evidence.retained_origins({"tool": item}, [], {}, {}, [], Path)

    def test_windows_build_recipe_uses_explicit_msvc_linker_and_sdk(self):
        tools = {key: rf"C:\tools\{key}.exe" for key in ("node", "git", "cargo", "rustc", "cc", "ar", "linker", "rc", "mt")}
        work, target = PureWindowsPath(r"C:\evidence\work"), PureWindowsPath(r"C:\targets\owned")
        native = {"INCLUDE": r"C:\sdk\include", "LIB": r"C:\sdk\lib\x64", "SystemRoot": r"C:\Windows"}
        actual = evidence.build_environment(work, tools, target, "host: x86_64-pc-windows-msvc\n", native, "Windows")
        self.assertEqual(actual["CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER"], tools["linker"])
        self.assertEqual(actual["INCLUDE"], native["INCLUDE"])
        self.assertEqual(actual["TEMP"], str(work / "tmp"))
        self.assertNotIn("RUSTFLAGS", actual)
        with self.assertRaisesRegex(evidence.Incomplete, "native build environment"):
            evidence.build_environment(work, tools, target, "host: x86_64-pc-windows-msvc\n", {**native, "TOKEN": "no"}, "Windows")

    def test_addon_secondary_subject_must_match_cargo_bytes_and_size(self):
        compiled = self.directory / "cargo-addon"
        compiled.write_bytes(b"actual Cargo addon")
        addon = self.work / "sema.node"
        shutil.copyfile(compiled, addon)
        subject = evidence.identity(addon)
        evidence.addon_subject_binding(self.work, self.work, compiled, subject)
        unrelated = self.directory / "unrelated-addon"
        unrelated.write_bytes(b"not the Cargo addon")
        changed = {**evidence.identity(unrelated), "path": str(addon), "resolved": str(addon)}
        # A content-addressed retained entry can be self-consistent yet unrelated
        # to Cargo. The final subject binding must independently reject it.
        retained = {}
        evidence.retain(self.work, retained, unrelated)
        retained[str(addon)] = retained.pop(str(unrelated))
        expected = evidence.retained_origins({}, [], {}, {}, [changed], Path)
        evidence.validate_retained(self.work, retained, expected)
        for row in (changed, {**subject, "bytes": subject["bytes"] + 1}):
            with self.subTest(row=row), self.assertRaisesRegex(evidence.Incomplete, "addon subject differs"):
                evidence.addon_subject_binding(self.work, self.work, compiled, row)

    def test_copied_performance_receipts_and_history_cannot_launder_originals(self):
        for setting, field in (("scientific_bundles", "bundles"), ("runtime_subjects", "subjects")):
            original = self.directory / setting
            original.mkdir()
            self.put(original / "build.json", {"schema": evidence.BUILD_SCHEMA})
            self.put(original / "command.json", {"argv": ["/actual/command"], "cwd": "/actual/source"})
            copied = self.work / setting
            shutil.copytree(original, copied)
            settings, proof = {setting: str(original)}, {field: setting}
            evidence.linked_performance_artifacts(self.work, settings, proof)
            for name in ("build.json", "command.json"):
                before = (copied / name).read_bytes()
                self.put(copied / name, {"schema": "unknown", "pass": True})
                with self.subTest(setting=setting, name=name), self.assertRaisesRegex(evidence.Incomplete, "retained performance tree differs"):
                    evidence.linked_performance_artifacts(self.work, settings, proof)
                (copied / name).write_bytes(before)

    def test_relocated_dependencies_bind_ids_to_actual_metadata_manifest_paths(self):
        for paths, source, manifest in ((Path, "/original/source", "/original/cache/pkg/Cargo.toml"), (PureWindowsPath, r"C:\original\source", r"C:\original\cache\pkg\Cargo.toml")):
            metadata = {"version": 1, "packages": [{"id": "pkg#1", "manifest_path": manifest}]}
            row = {"id": "pkg#1", "manifest": {"path": manifest}}
            evidence.dependency_metadata_binding(metadata, [row], paths(source), paths)
            changed = copy.deepcopy(row)
            changed["manifest"]["path"] = str(paths(manifest).parent / "unrelated.toml")
            with self.assertRaisesRegex(evidence.Incomplete, "actual Cargo metadata path"):
                evidence.dependency_metadata_binding(metadata, [changed], paths(source), paths)
            metadata["packages"].append(copy.deepcopy(metadata["packages"][0]))
            with self.assertRaisesRegex(evidence.Incomplete, "duplicate resolved Cargo package"):
                evidence.dependency_metadata_binding(metadata, [row], paths(source), paths)

    def test_owned_command_bounds_are_checked_before_execution(self):
        for timeout in (True, 0, 0.5, 3601, float("nan"), float("inf")):
            with self.subTest(timeout=timeout), self.assertRaisesRegex(evidence.Incomplete, "finite within"):
                evidence.owned_command(self.work, "invalid", ["/never/executed"], self.work, {}, timeout_seconds=timeout)
        with self.assertRaisesRegex(evidence.Incomplete, "must be boolean"):
            evidence.owned_command(self.work, "invalid", ["/never/executed"], self.work, {}, allow_failure=1)
        self.assertEqual(list(self.work.iterdir()), [])

    def test_owned_nonzero_requires_explicit_typed_rejection_opt_in(self):
        argv = [sys.executable, "-I", "-S", "-c", "import sys; print('typed rejection'); sys.exit(7)"]
        with self.assertRaisesRegex(evidence.Incomplete, "failed"):
            evidence.owned_command(self.work, "strict", argv, self.work, evidence.clean_env())
        strict = evidence.load(self.work / "strict.command.json")
        self.assertEqual(strict["exit_code"], 7)
        record = evidence.owned_command(self.work, "reject", argv, self.work, evidence.clean_env(), timeout_seconds=10, allow_failure=True)
        self.assertEqual(record["exit_code"], 7)
        self.assertFalse(record["timed_out"])
        self.assertEqual(record, evidence.load(self.work / "reject.command.json"))
        self.assertEqual((self.work / record["stdout"]).read_text().strip(), "typed rejection")

    def test_owned_timeout_fails_even_when_nonzero_is_allowed(self):
        argv = [sys.executable, "-I", "-S", "-c", "import time; print('started',flush=True); time.sleep(30)"]
        with self.assertRaisesRegex(evidence.Incomplete, "failed"):
            evidence.owned_command(self.work, "timeout", argv, self.work, evidence.clean_env(), timeout_seconds=1, allow_failure=True)
        record = evidence.load(self.work / "timeout.command.json")
        self.assertTrue(record["timed_out"])
        self.assertNotEqual(record["exit_code"], 0)
        self.assertGreater(record["pid"], 0)

    def test_owned_output_limit_fails_even_when_nonzero_is_allowed(self):
        argv = [sys.executable, "-I", "-S", "-c", f"import os; os.write(1,b'x'*{evidence.MAX_JSON + 1})"]
        with self.assertRaisesRegex((evidence.Incomplete, RuntimeError), "output exceeds bound"):
            evidence.owned_command(self.work, "overflow", argv, self.work, evidence.clean_env(), timeout_seconds=30, allow_failure=True)
        self.assertTrue((self.work / "overflow.command.json").is_file())

    @unittest.skipUnless(os.name == "posix", "POSIX signal cancellation boundary")
    def test_owned_cancellation_retains_command_and_reaps_child(self):
        marker = self.work / "started"
        code = "import os,pathlib,time; pathlib.Path(" + repr(str(marker)) + ").write_text(str(os.getpid())); time.sleep(30)"
        helper = "import sys,pathlib; sys.path.insert(0," + repr(str(Path(__file__).resolve().parent)) + "); import software_lane_evidence as e; w=pathlib.Path(" + repr(str(self.work)) + "); e.owned_command(w,'cancel',[sys.executable,'-I','-S','-c'," + repr(code) + "],w,e.clean_env(),allow_failure=True)"
        owner = subprocess.Popen([sys.executable, "-I", "-S", "-c", helper], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        try:
            deadline = time.monotonic() + 10
            while not marker.exists() and owner.poll() is None and time.monotonic() < deadline:
                time.sleep(0.02)
            self.assertTrue(marker.exists(), "owned child did not start")
            owner.send_signal(signal.SIGINT)
            owner.communicate(timeout=10)
            self.assertNotEqual(owner.returncode, 0)
            record = evidence.load(self.work / "cancel.command.json")
            self.assertEqual(record["pid"], int(marker.read_text()))
            with self.assertRaises(ProcessLookupError):
                os.kill(record["pid"], 0)
        finally:
            if owner.poll() is None:
                owner.kill()
                owner.communicate(timeout=5)
            if marker.exists():
                try:
                    os.killpg(int(marker.read_text()), signal.SIGKILL)
                except ProcessLookupError:
                    pass


class SourceAndBuildParsing(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name).resolve()
        self.tools = {name: shutil.which(name) for name in ("node", "git")}
        self.assertTrue(all(self.tools.values()), "source identity boundary tests require admitted Node and Git")
        for directory in ("crates/sema-cli/src", "vendor", "scripts", "docs-site/scripts"):
            (self.root / directory).mkdir(parents=True, exist_ok=True)
        (self.root / "Cargo.toml").write_text('[workspace]\nmembers=[]\n')
        (self.root / "Cargo.lock").write_text('version = 4\n')
        (self.root / "crates/sema-cli/src/main.rs").write_text('fn main() {}\n')
        (self.root / "vendor/input").write_bytes(b"vendor source")
        (self.root / "scripts/examples-manifest.json").write_text('{"entries":[],"integer":18446744073709551615}\n')
        original = Path(__file__).resolve().parents[1] / "docs-site/scripts/compiler-identity.mjs"
        shutil.copyfile(original, self.root / "docs-site/scripts/compiler-identity.mjs")
        for name in ("software_lane_evidence.py", "software_lane_environment.py", "software_lane_windows.py"):
            shutil.copyfile(Path(__file__).with_name(name), self.root / "scripts" / name)
        self.git("init", "-q")
        self.git("add", ".")
        self.git("-c", "user.name=Receipt test", "-c", "user.email=receipt@example.invalid", "commit", "-qm", "boundary input")

    def git(self, *args):
        return subprocess.run([self.tools["git"], "-C", str(self.root), *args], check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)

    def test_source_snapshot_catches_untracked_helpers_and_embedded_assets(self):
        first = evidence.source_identity(self.root, self.tools)
        helper = self.root / "scripts/software_lane_adapter.sema"
        helper.write_text("source-bound helper")
        second = evidence.source_identity(self.root, self.tools)
        self.assertNotEqual(first["files"], second["files"])
        embedded = self.root / "crates/sema-cli/src/embedded.bin"
        embedded.write_bytes(b"genuine new embedded input")
        third = evidence.source_identity(self.root, self.tools)
        self.assertNotEqual(second["compiler_sha256"], third["compiler_sha256"])
        (self.root / "scripts/examples-manifest.json").write_text('{"entries":[],"integer":18446744073709551614}\n')
        fourth = evidence.source_identity(self.root, self.tools)
        self.assertNotEqual(third["manifest_canonical_sha256"], fourth["manifest_canonical_sha256"])

    def test_committed_link_binds_its_target_path_and_must_stay_in_the_root(self):
        # The harness materializes skills as committed links into its gitlink (.claude/skills/x -> ../../.harness/...).
        (self.root / ".harness/skill").mkdir(parents=True)
        (self.root / ".harness/skill/SKILL.md").write_text("skill\n")
        (self.root / ".claude/skills").mkdir(parents=True)
        link = self.root / ".claude/skills/skill"
        link.symlink_to("../../.harness/skill", target_is_directory=True)
        self.git("add", ".claude/skills/skill", ".harness/skill/SKILL.md")
        row = next(row for row in evidence.source_identity(self.root, self.tools)["files"] if row["path"] == ".claude/skills/skill")
        target = b"../../.harness/skill"
        self.assertEqual(row, {"path": ".claude/skills/skill", "mode": "120000", "sha256": hashlib.sha256(target).hexdigest(), "bytes": len(target)})
        outside = tempfile.TemporaryDirectory()
        self.addCleanup(outside.cleanup)
        link.unlink()
        link.symlink_to(outside.name, target_is_directory=True)
        self.git("add", ".claude/skills/skill")
        with self.assertRaisesRegex(evidence.Incomplete, "tracked link escapes the source root"):
            evidence.source_identity(self.root, self.tools)

    def test_docs_source_hash_receipt_cannot_attest_software_build(self):
        receipt = self.root.parent / (self.root.name + "-docs-receipt.json")
        self.addCleanup(lambda: receipt.unlink(missing_ok=True))
        receipt.write_bytes(evidence.canonical({"schema": "sema.docs-compiler/v1", "source_sha256": "0" * 64, "binary_sha256": "0" * 64}))
        with self.assertRaisesRegex(evidence.Incomplete, "software build receipt"):
            evidence.validate_build(receipt, self.root, verification_tools=self.tools)

    def test_public_validator_rejects_switched_cli_before_build_admission(self):
        work = self.root.parent / (self.root.name + "-lane")
        work.mkdir()
        self.addCleanup(lambda: shutil.rmtree(work))
        binary = work / "sema"
        binary.write_bytes(b"original compiled subject identity")
        receipt = self.root.parent / (self.root.name + "-lane.json")
        self.addCleanup(lambda: receipt.unlink(missing_ok=True))
        data = {key: {} for key in evidence.RECEIPT_KEYS}
        data.update(schema=evidence.SCHEMA, lane="graphrag-serving", work=str(work), binary=evidence.identity(binary), validator=evidence.verification_identity(self.tools, "graphrag-serving"))
        receipt.write_bytes(evidence.canonical(data))
        binary.write_bytes(b"switched compiled subject")
        with self.assertRaisesRegex(evidence.Incomplete, "compiled CLI subject"):
            evidence.validate(receipt, self.root, binary, verification_tools=self.tools)

    def cargo_row(self):
        return {"reason": "compiler-artifact", "target": {"name": "sema", "src_path": str(self.root / "crates/sema-cli/src/main.rs"), "crate_types": ["bin"]}, "manifest_path": str(self.root / "crates/sema-cli/Cargo.toml"), "profile": {"test": False, "opt_level": "3", "debug_assertions": False}, "fresh": False, "executable": str(self.root / "target/release/sema"), "filenames": [str(self.root / "target/release/sema")]}

    def test_compiler_artifact_parser_rejects_cached_wrong_target_and_profile(self):
        # Synthetic Cargo parser inputs, explicitly not claimed build receipts.
        row = self.cargo_row()
        self.assertEqual(evidence.cargo_subject("cli", [row], self.root)[1], Path(row["executable"]))
        changed = copy.deepcopy(row)
        changed["fresh"] = True
        with self.assertRaisesRegex(evidence.Incomplete, "genuinely rebuilt"):
            evidence.cargo_subject("cli", [changed], self.root)
        changed = copy.deepcopy(row)
        changed["target"]["src_path"] = str(self.root / "unrelated.rs")
        with self.assertRaisesRegex(evidence.Incomplete, "target source"):
            evidence.cargo_subject("cli", [changed], self.root)
        changed = copy.deepcopy(row)
        changed["profile"]["test"] = True
        with self.assertRaisesRegex(evidence.Incomplete, "test/build profile"):
            evidence.cargo_subject("cli", [changed], self.root)
        with self.assertRaisesRegex(evidence.Incomplete, "missing/ambiguous"):
            evidence.cargo_subject("cli", [row, row], self.root)


class EnvironmentPayloadBoundaries(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name).resolve()

    def test_locked_wheel_payload_not_version_metadata_alone(self):
        wheel = self.root / "boundary-1.0-py3-none-any.whl"
        payload = b"VALUE = 'locked payload'\n"
        metadata = b"Metadata-Version: 2.1\nName: boundary\nVersion: 1.0\n"
        with zipfile.ZipFile(wheel, "w") as archive:
            archive.writestr("boundary.py", payload)
            archive.writestr("boundary-1.0.dist-info/METADATA", metadata)
        installed = {name: {"sha256": hashlib.sha256(raw).hexdigest(), "bytes": len(raw), "path": str(self.root / name)} for name, raw in [("boundary.py", payload), ("boundary-1.0.dist-info/METADATA", metadata)]}
        environment.check_wheel(wheel, installed)
        installed["boundary.py"]["sha256"] = hashlib.sha256(b"different implementation").hexdigest()
        with self.assertRaisesRegex(evidence.Incomplete, "differ from locked wheel"):
            environment.check_wheel(wheel, installed)

    def test_installer_launcher_cannot_hide_arbitrary_code(self):
        entries = "[console_scripts]\nboundary = boundary:main\n"
        good = "#!/explicit/python\nimport sys\nfrom boundary import main\nif __name__ == '__main__':\n    sys.exit(main())\n"
        environment.launcher_matches(good, "boundary", entries)
        with self.assertRaisesRegex(evidence.Incomplete, "differs from locked entry-point"):
            environment.launcher_matches(good + "\nimport os\nos.system('not executed')\n", "boundary", entries)

    def test_unhashed_environment_requirement_and_unsafe_wheel_refused(self):
        lock = self.root / "requirements.txt"
        lock.write_text("boundary==1.0\n")
        with self.assertRaisesRegex(evidence.Incomplete, "full transitive"):
            environment.lock_packages(lock)
        wheel = self.root / "bad.whl"
        with zipfile.ZipFile(wheel, "w") as archive:
            archive.writestr("../escape", b"invalid")
            archive.writestr("boundary-1.0.dist-info/METADATA", b"Name: boundary\nVersion: 1.0\n")
        with self.assertRaisesRegex(evidence.Incomplete, "unsafe wheel"):
            evidence.wheel_payload(wheel)

    def git_package(self):
        git = shutil.which("git")
        self.assertIsNotNone(git)
        source = self.root / "checkout"
        source.mkdir()
        def command(*args):
            return subprocess.run([git, "-C", str(source), *args], check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE).stdout
        command("init", "-q")
        (source / "boundary.py").write_bytes(b"VALUE = 'pinned'\n")
        command("add", ".")
        command("-c", "user.name=Boundary", "-c", "user.email=boundary@example.invalid", "commit", "-qm", "pinned")
        revision = command("rev-parse", "HEAD").decode().strip()
        origin = self.root / "direct_url.json"
        origin.write_bytes(evidence.canonical({"vcs_info": {"vcs": "git", "commit_id": revision}}))
        installed = {"boundary.py": evidence.identity(source / "boundary.py"), "boundary-1.dist-info/direct_url.json": evidence.identity(origin)}
        return git, source, revision, installed, command

    def test_git_index_flags_cannot_admit_bytes_outside_pinned_blobs(self):
        git, source, revision, installed, command = self.git_package()
        environment.check_git(source, "git+https://example.invalid/package#" + revision, installed, git)
        for flag in ("assume-unchanged", "skip-worktree"):
            command("update-index", "--" + flag, "boundary.py")
            (source / "boundary.py").write_bytes(b"VALUE = 'unlocked'\n")
            installed["boundary.py"] = evidence.identity(source / "boundary.py")
            self.assertEqual(command("status", "--porcelain", "--untracked-files=no"), b"")
            with self.subTest(flag=flag), self.assertRaisesRegex(evidence.Incomplete, "pinned commit blob"):
                environment.check_git(source, "git+https://example.invalid/package#" + revision, installed, git)
            (source / "boundary.py").write_bytes(b"VALUE = 'pinned'\n")
            command("update-index", "--no-" + flag, "boundary.py")

    def test_git_replacement_refs_cannot_launder_locked_commit(self):
        git, source, revision, installed, command = self.git_package()
        (source / "boundary.py").write_bytes(b"VALUE = 'replacement'\n")
        command("add", ".")
        command("-c", "user.name=Boundary", "-c", "user.email=boundary@example.invalid", "commit", "-qm", "replacement")
        replacement = command("rev-parse", "HEAD").decode().strip()
        command("reset", "--soft", revision)
        command("replace", revision, replacement)
        installed["boundary.py"] = evidence.identity(source / "boundary.py")
        with self.assertRaisesRegex(evidence.Incomplete, "pinned commit blob"):
            environment.check_git(source, "git+https://example.invalid/package#" + revision, installed, git)

    def test_git_object_database_cannot_relabel_modified_blob_bytes(self):
        import zlib
        git, source, revision, installed, command = self.git_package()
        oid = command("rev-parse", "HEAD:boundary.py").decode().strip()
        replacement = b"VALUE = 'forged loose object'\n"
        path = source / ".git/objects" / oid[:2] / oid[2:]
        path.chmod(0o600)
        path.write_bytes(zlib.compress(f"blob {len(replacement)}\0".encode() + replacement))
        (source / "boundary.py").write_bytes(replacement)
        installed["boundary.py"] = evidence.identity(source / "boundary.py")
        with self.assertRaisesRegex(evidence.Incomplete, "pinned object ID|identity command failed"):
            environment.check_git(source, "git+https://example.invalid/package#" + revision, installed, git)

    @unittest.skipUnless(os.name == "posix", "executable Git hook boundary")
    def test_git_fsmonitor_configuration_never_executes_checkout_hook(self):
        git, source, revision, installed, command = self.git_package()
        marker = self.root / "hook-executed"
        hook = self.root / "fsmonitor-hook"
        hook.write_text("#!/bin/sh\nprintf executed > " + repr(str(marker)) + "\n")
        hook.chmod(0o755)
        command("config", "core.fsmonitor", str(hook))
        command("config", "core.hooksPath", str(self.root))
        environment.check_git(source, "git+https://example.invalid/package#" + revision, installed, git)
        self.assertFalse(marker.exists())

    def managed_environment(self):
        prefix = self.root / "managed"
        subprocess.run([sys.executable, "-I", "-S", "-m", "venv", "--without-pip", str(prefix)], check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        python = prefix / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
        discovery = json.loads(evidence.capture([python, "-I", "-B", "-S", "-c", environment.DISCOVER, python], self.root))
        site_root = next(Path(path) for path in discovery["site_roots"] if Path(path).name == "site-packages")
        site_root.mkdir(parents=True, exist_ok=True)
        files = {"boundary.py": b"VALUE = 'locked'\n", "boundary-1.0.dist-info/METADATA": b"Metadata-Version: 2.1\nName: boundary\nVersion: 1.0\n"}
        records = []
        for name, raw in files.items():
            path = site_root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(raw)
            records.append(name + ",sha256=" + base64.urlsafe_b64encode(hashlib.sha256(raw).digest()).decode().rstrip("=") + "," + str(len(raw)))
        (site_root / "boundary-1.0.dist-info/RECORD").write_text("\n".join([*records, "boundary-1.0.dist-info/RECORD,,"]) + "\n")
        archives = self.root / "wheels"
        archives.mkdir()
        wheel = archives / "boundary-1.0-py3-none-any.whl"
        with zipfile.ZipFile(wheel, "w") as archive:
            for name, raw in files.items():
                archive.writestr(name, raw)
        lock = self.root / "requirements.txt"
        lock.write_text("boundary==1.0 --hash=sha256:" + evidence.sha(wheel) + "\n")
        config = {"lock": str(lock), "archives": str(archives), "git_sources": {}, "git": shutil.which("git")}
        return python, site_root, config

    def test_unadmitted_pth_and_sitecustomize_are_rejected_without_execution(self):
        python, site_root, config = self.managed_environment()
        environment.validate_environment(python, config)
        marker = self.root / "startup-executed"
        code = "import pathlib; pathlib.Path(" + repr(str(marker)) + ").write_text('executed')\n"
        for name in ("unrecorded.pth", "sitecustomize.py"):
            payload = site_root / name
            payload.write_text(code)
            with self.subTest(name=name), self.assertRaisesRegex(evidence.Incomplete, "unrecorded installed environment payload"):
                environment.validate_environment(python, config)
            self.assertFalse(marker.exists())
            payload.unlink()

    def test_reviewed_bootstrap_is_hash_checked_but_never_executed(self):
        python, site_root, config = self.managed_environment()
        marker = self.root / "bootstrap-executed"
        bootstrap = site_root / "_virtualenv.pth"
        bootstrap.write_text("import pathlib; pathlib.Path(" + repr(str(marker)) + ").write_text('executed')\n")
        manifest = self.root / "bootstrap.json"
        manifest.write_bytes(evidence.canonical({"_virtualenv.pth": evidence.sha(bootstrap)}))
        config["bootstrap_manifest"] = str(manifest)
        environment.validate_environment(python, config)
        self.assertFalse(marker.exists())
        bootstrap.write_text(bootstrap.read_text() + "# switched payload\n")
        with self.assertRaisesRegex(evidence.Incomplete, "unrecorded installed environment payload"):
            environment.validate_environment(python, config)
        self.assertFalse(marker.exists())


@unittest.skipUnless(os.name == "nt", "native Windows Job Object boundary runs on the genuine Windows host")
class WindowsOwnership(unittest.TestCase):
    def test_owned_timeout_has_actual_pid_logs_and_nonzero_exit(self):
        import software_lane_windows
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with (root / "out").open("wb") as stdout, (root / "err").open("wb") as stderr:
                result = software_lane_windows.run([sys.executable, "-I", "-B", "-c", "import time; print('owned', flush=True); time.sleep(30)"], root, {"SystemRoot": os.environ["SystemRoot"]}, stdout, stderr, 0.5)
            self.assertTrue(result["timed_out"])
            self.assertGreater(result["pid"], 0)
            self.assertNotEqual(result["exit_code"], 0)
            self.assertEqual((root / "out").read_text().strip(), "owned")

    def test_only_standard_handles_are_inherited(self):
        import msvcrt
        import software_lane_windows
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with (root / "unrelated").open("wb") as unrelated, (root / "out").open("wb") as stdout, (root / "err").open("wb") as stderr:
                handle = msvcrt.get_osfhandle(unrelated.fileno())
                os.set_handle_inheritable(handle, True)
                code = "import ctypes,sys; from ctypes import wintypes; k=ctypes.WinDLL('kernel32',use_last_error=True); k.GetHandleInformation.argtypes=[wintypes.HANDLE,ctypes.POINTER(wintypes.DWORD)]; flags=wintypes.DWORD(); ok=k.GetHandleInformation(int(sys.argv[1]),ctypes.byref(flags)); print('stdout retained'); print('stderr retained',file=sys.stderr); sys.exit(9 if ok else 0)"
                result = software_lane_windows.run([sys.executable, "-I", "-S", "-c", code, str(handle)], root, {"SystemRoot": os.environ["SystemRoot"]}, stdout, stderr, 10)
                self.assertTrue(os.get_handle_inheritable(handle))
            self.assertEqual(result["exit_code"], 0)
            self.assertEqual((root / "out").read_text().strip(), "stdout retained")
            self.assertEqual((root / "err").read_text().strip(), "stderr retained")

    def test_windows_cancellation_retains_canonical_outcome(self):
        import _thread
        import threading
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            timer = threading.Timer(1, _thread.interrupt_main)
            timer.start()
            try:
                with self.assertRaises(KeyboardInterrupt):
                    evidence.owned_command(root, "cancel", [sys.executable, "-I", "-S", "-c", "import time; time.sleep(30)"], root, evidence.clean_env(), allow_failure=True)
            finally:
                timer.cancel()
                timer.join()
            record = evidence.load(root / "cancel.command.json")
            self.assertGreater(record["pid"], 0)
            self.assertNotEqual(record["exit_code"], 0)
            self.assertFalse(record["timed_out"])


if __name__ == "__main__":
    unittest.main()
