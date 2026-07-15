from __future__ import annotations

import hashlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import install_models as installer

REVISION = "1" * 40


class Response:
    def __init__(self, payload: bytes, length: int | None = None, url: str | None = None):
        self.payload = payload
        self.length = length
        self.stream = io.BytesIO(payload)
        self.headers = {} if length is None else {"Content-Length": str(length)}
        self.url = url

    def clone(self):
        return Response(self.payload, self.length, self.url)

    def read(self, amount: int = -1) -> bytes:
        return self.stream.read(amount)

    def geturl(self) -> str:
        return self.url or "https://huggingface.co/owner/model/resolve/" + REVISION + "/model.bin"

    def __enter__(self):
        return self

    def __exit__(self, *args):
        return False


def manifest(payload: bytes = b"model") -> dict:
    model_source = f"https://huggingface.co/owner/model/resolve/{REVISION}/model.gguf"
    tokenizer_source = f"https://huggingface.co/owner/tokenizer/resolve/{REVISION}/tokenizer.json"
    return {
        "schema": installer.SCHEMA,
        "bundle": "fixture",
        "version": 1,
        "release_complete": False,
        "gaps": ["embed", "ocr", "stt", "tts", "vision", "vqa"],
        "artifacts": [
            {
                "id": "model",
                "capability": "generate",
                "config_key": "generate",
                "backend": "candle-quantized-llama",
                "serialization": "gguf",
                "repository": "owner/model",
                "revision": REVISION,
                "filename": "model.gguf",
                "target": "model.gguf",
                "source": model_source,
                "size": len(payload),
                "sha256": hashlib.sha256(payload).hexdigest(),
                "license": "Apache-2.0",
                "license_source": f"https://huggingface.co/owner/model/blob/{REVISION}/README.md",
                "provenance": model_source.replace("/resolve/", "/blob/"),
            },
            {
                "id": "tokenizer",
                "capability": "generate",
                "config_key": "tokenizer",
                "backend": "candle-quantized-llama",
                "serialization": "json",
                "repository": "owner/tokenizer",
                "revision": REVISION,
                "filename": "tokenizer.json",
                "target": "tokenizer.json",
                "source": tokenizer_source,
                "size": len(payload),
                "sha256": hashlib.sha256(payload).hexdigest(),
                "license": "Apache-2.0",
                "license_source": f"https://huggingface.co/owner/tokenizer/blob/{REVISION}/README.md",
                "provenance": tokenizer_source.replace("/resolve/", "/blob/"),
            },
        ],
    }


class ModelInstallerTests(unittest.TestCase):
    def setUp(self) -> None:
        self.original_open = installer._open
        self.addCleanup(setattr, installer, "_open", self.original_open)

    def serve(self, response: Response) -> None:
        installer._open = lambda request: response.clone()

    def serve_many(self, responses: list[Response]) -> None:
        iterator = iter(responses)
        installer._open = lambda request: next(iterator)

    def root_descriptor(self, root: Path) -> int:
        descriptor = os.open(root, os.O_RDONLY | os.O_DIRECTORY)
        self.addCleanup(os.close, descriptor)
        return descriptor

    def test_download_publish_cache_and_offline_verification(self) -> None:
        payload, data = b"trusted-model", manifest(b"trusted-model")
        self.serve(Response(payload, len(payload)))
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            installed = installer.install(root, data, False, True)
            self.assertEqual(installed[0].read_bytes(), payload)
            generation = installer.generation_name(data)
            self.assertIn(
                f'bundle = "models/bundles/{generation}/manifest.json"',
                (root / "sema.toml").read_text(),
            )
            installer._open = lambda request: self.fail("offline/cache path touched network")
            installer.install(root, data, True, False)

    @unittest.skipIf(os.name == "nt", "descriptor-relative import is Unix-only")
    def test_clean_cache_offline_source_install_copies_and_reverifies(self) -> None:
        payload, data = b"offline-release-media", manifest(b"offline-release-media")
        installer._open = lambda request: self.fail("offline import touched network")
        with tempfile.TemporaryDirectory() as temporary:
            parent = Path(temporary)
            source, root = parent / "release-media", parent / "project"
            source.mkdir()
            root.mkdir()
            for artifact in data["artifacts"]:
                (source / artifact["target"]).write_bytes(payload)
            installed = installer.install(root, data, True, True, source)
            self.assertEqual([path.read_bytes() for path in installed], [payload, payload])
            self.assertNotEqual(
                (
                    source.joinpath(data["artifacts"][0]["target"]).stat().st_dev,
                    source.joinpath(data["artifacts"][0]["target"]).stat().st_ino,
                ),
                (installed[0].stat().st_dev, installed[0].stat().st_ino),
            )
            for artifact in data["artifacts"]:
                (source / artifact["target"]).write_bytes(b"mutated")
            self.assertEqual([path.read_bytes() for path in installed], [payload, payload])
            installer.install(root, data, True, False)

    @unittest.skipIf(os.name == "nt", "descriptor-relative import is Unix-only")
    def test_offline_source_is_strictly_local_regular_and_verified(self) -> None:
        payload, data = b"trusted", manifest(b"trusted")
        with tempfile.TemporaryDirectory() as temporary:
            parent = Path(temporary)
            source, root = parent / "source", parent / "project"
            source.mkdir()
            root.mkdir()
            for artifact in data["artifacts"]:
                (source / artifact["target"]).write_bytes(payload)
            with self.assertRaisesRegex(installer.ModelBundleError, "requires --offline"):
                installer.install(root, data, False, False, source)
            (source / data["artifacts"][0]["target"]).write_bytes(b"corrupt")
            with self.assertRaisesRegex(installer.ModelBundleError, "size|SHA-256"):
                installer.install(root, data, True, False, source)
            self.assertEqual(list((root / "models/bundles").glob(".*.stage.*")), [])
            (source / data["artifacts"][0]["target"]).unlink()
            outside = parent / "outside.gguf"
            outside.write_bytes(payload)
            (source / data["artifacts"][0]["target"]).symlink_to(outside)
            with self.assertRaisesRegex(installer.ModelBundleError, "non-symlink file"):
                installer.install(root, data, True, False, source)

    def test_existing_config_is_never_overwritten(self) -> None:
        payload, data = b"x", manifest(b"x")
        self.serve(Response(payload, 1))
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "sema.toml").write_text("user = true\n")
            installer.install(root, data, False, True)
            self.assertEqual((root / "sema.toml").read_text(), "user = true\n")

    @unittest.skipIf(os.name == "nt", "directory-relative publication is Unix-only")
    def test_handle_config_partial_write_race_and_sync_failure_are_transactional(self) -> None:
        original_write, original_link, original_fsync = (
            installer.write_all,
            installer.os.link,
            installer.os.fsync,
        )
        self.addCleanup(setattr, installer, "write_all", original_write)
        self.addCleanup(setattr, installer.os, "link", original_link)
        self.addCleanup(setattr, installer.os, "fsync", original_fsync)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            root_descriptor = self.root_descriptor(root)

            def fail_after_prefix(descriptor: int, payload: bytes) -> None:
                os.write(descriptor, payload[:8])
                raise OSError("injected write failure")

            installer.write_all = fail_after_prefix
            with self.assertRaisesRegex(OSError, "injected"):
                installer.write_config_at(root_descriptor, "generation")
            installer.write_all = original_write
            self.assertFalse((root / "sema.toml").exists())

            def race(source, target, **kwargs) -> None:
                descriptor = os.open(
                    target,
                    os.O_WRONLY | os.O_CREAT | os.O_EXCL,
                    0o600,
                    dir_fd=kwargs["dst_dir_fd"],
                )
                try:
                    os.write(descriptor, b"winner = true\n")
                finally:
                    os.close(descriptor)
                original_link(source, target, **kwargs)

            installer.os.link = race
            self.assertFalse(installer.write_config_at(root_descriptor, "generation"))
            installer.os.link = original_link
            self.assertEqual((root / "sema.toml").read_text(), "winner = true\n")
            (root / "sema.toml").unlink()

            failed = False

            def fail_root_once(descriptor: int) -> None:
                nonlocal failed
                if descriptor == root_descriptor and not failed:
                    failed = True
                    raise OSError("injected directory sync failure")
                original_fsync(descriptor)

            installer.os.fsync = fail_root_once
            with self.assertRaisesRegex(OSError, "injected"):
                installer.write_config_at(root_descriptor, "generation")
            self.assertFalse((root / "sema.toml").exists())
            self.assertEqual(list(root.glob(".sema.toml.*")), [])
        installer.write_all = original_write
        installer.os.link = original_link
        installer.os.fsync = original_fsync

    @unittest.skipIf(os.name == "nt", "directory-relative publication is Unix-only")
    def test_parent_substitution_never_writes_outside_and_fails_closed(self) -> None:
        payload, data = b"trusted", manifest(b"trusted")
        self.serve(Response(payload, len(payload)))
        original = installer.open_directory_at
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            outside = root / "outside"
            held = root / "held-models"
            outside.mkdir()
            swapped = False

            def swap_after_open(parent, name, label, create=False):
                nonlocal swapped
                descriptor = original(parent, name, label, create)
                if label == "models directory" and not swapped:
                    (root / "models").rename(held)
                    (root / "models").symlink_to(outside, target_is_directory=True)
                    swapped = True
                return descriptor

            installer.open_directory_at = swap_after_open
            self.addCleanup(setattr, installer, "open_directory_at", original)
            with self.assertRaisesRegex(installer.ModelBundleError, "models directory"):
                installer.install(root, data, False, False)
            self.assertEqual(list(outside.iterdir()), [])
            self.assertTrue((held / "bundles" / installer.generation_name(data)).is_dir())

    @unittest.skipIf(os.name == "nt", "directory-relative publication is Unix-only")
    def test_root_substitution_before_open_fails_without_writes(self) -> None:
        data = manifest(b"trusted")
        original = installer.os.open
        with tempfile.TemporaryDirectory() as temporary:
            parent = Path(temporary)
            root = parent / "project"
            held = parent / "held-project"
            replacement = parent / "replacement"
            root.mkdir()
            replacement.mkdir()
            swapped = False

            def swap_root(path, flags, *args, **kwargs):
                nonlocal swapped
                if Path(path) == root and kwargs.get("dir_fd") is None and not swapped:
                    root.rename(held)
                    replacement.rename(root)
                    swapped = True
                return original(path, flags, *args, **kwargs)

            installer.os.open = swap_root
            self.addCleanup(setattr, installer.os, "open", original)
            with self.assertRaisesRegex(installer.ModelBundleError, "project root changed"):
                installer.install(root, data, False, False)
            self.assertEqual(list(root.iterdir()), [])
            self.assertEqual(list(held.iterdir()), [])

    def test_windows_installation_fails_closed_until_handle_gate_exists(self) -> None:
        original = installer.os.name
        installer.os.name = "nt"
        self.addCleanup(setattr, installer.os, "name", original)
        with tempfile.TemporaryDirectory() as temporary:
            with self.assertRaisesRegex(installer.ModelBundleError, "Windows.*unqualified"):
                installer.install(Path(temporary), manifest(), True, False)
        installer.os.name = original

    def test_offline_corruption_fails_without_network(self) -> None:
        data = manifest(b"expected")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "models").mkdir()
            (root / "models/model.json").write_bytes(b"corrupt!")
            installer._open = lambda request: self.fail("offline path touched network")
            with self.assertRaisesRegex(installer.ModelBundleError, "missing or corrupt"):
                installer.install(root, data, True, False)

    def test_failed_replacement_preserves_existing_bytes_and_cleans_stage(self) -> None:
        data = manifest(b"expected")
        self.serve(Response(b"tampered", len(b"tampered")))
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            bundles = root / "models/bundles"
            generation = bundles / installer.generation_name(data)
            generation.mkdir(parents=True)
            target = generation / "model.gguf"
            target.write_bytes(b"old")
            with self.assertRaisesRegex(installer.ModelBundleError, "SHA-256 mismatch"):
                installer.install(root, data, False, False)
            self.assertEqual(target.read_bytes(), b"old")
            self.assertEqual(list(bundles.glob(".*.stage.*")), [])

    def test_failed_multi_artifact_stage_preserves_prior_generation(self) -> None:
        old = manifest(b"old")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            self.serve(Response(b"old", 3))
            old_path = installer.install(root, old, False, False)[0]
            new = manifest(b"first")
            installer.validate_manifest(new)
            self.serve_many([Response(b"first", 5), Response(b"bad")])
            with self.assertRaisesRegex(installer.ModelBundleError, "truncated"):
                installer.install(root, new, False, False)
            self.assertEqual(old_path.read_bytes(), b"old")
            destination = root / "models/bundles" / installer.generation_name(new)
            self.assertFalse(destination.exists())
            self.assertEqual(list((root / "models/bundles").glob(".*.stage.*")), [])

    def test_truncated_oversized_and_digest_mismatch_fail(self) -> None:
        expected = b"expected"
        for response, message in [
            (Response(b"short"), "truncated"),
            (Response(expected + b"!"), "exceeds"),
            (Response(b"tampered"), "SHA-256 mismatch"),
        ]:
            with self.subTest(message=message), tempfile.TemporaryDirectory() as temporary:
                self.serve(response)
                with self.assertRaisesRegex(installer.ModelBundleError, message):
                    installer.install(Path(temporary), manifest(expected), False, False)

    def test_symlinked_models_and_target_are_rejected(self) -> None:
        if not hasattr(Path, "symlink_to"):
            self.skipTest("symlinks unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            outside = root / "outside"
            outside.mkdir()
            (root / "models").symlink_to(outside, target_is_directory=True)
            with self.assertRaisesRegex(installer.ModelBundleError, "non-symlink directory"):
                installer.install(root, manifest(), True, False)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            generation = root / "models/bundles" / installer.generation_name(manifest())
            generation.mkdir(parents=True)
            (generation / "manifest.json").write_bytes(installer.canonical_manifest(manifest()))
            outside = root / "outside"
            outside.write_bytes(b"model")
            (generation / "model.gguf").symlink_to(outside)
            with self.assertRaisesRegex(installer.ModelBundleError, "non-symlink file"):
                installer.install(root, manifest(), True, False)

    def test_manifest_rejects_mutable_unknown_duplicate_and_traversal_fields(self) -> None:
        cases = []
        mutable = manifest()
        mutable["artifacts"][0]["revision"] = "main"
        cases.append((mutable, "revision"))
        unknown = manifest()
        unknown["surprise"] = True
        cases.append((unknown, "keys differ"))
        false_complete = manifest()
        false_complete["release_complete"] = True
        false_complete["gaps"] = []
        cases.append((false_complete, "cannot declare"))
        traversal = manifest()
        traversal["artifacts"][0]["filename"] = "../model.json"
        cases.append((traversal, "filename"))
        understated = manifest()
        understated["gaps"].remove("vqa")
        cases.append((understated, "missing capabilities"))
        duplicate = manifest()
        duplicate["artifacts"].append(dict(duplicate["artifacts"][0], id="other"))
        cases.append((duplicate, "duplicates"))
        missing_tokenizer = manifest()
        missing_tokenizer["artifacts"].pop()
        cases.append((missing_tokenizer, "requires exactly"))
        wrong_backend = manifest()
        wrong_backend["artifacts"][0]["backend"] = "fixture"
        cases.append((wrong_backend, "role-matched"))
        wrong_serialization = manifest()
        wrong_serialization["artifacts"][0]["serialization"] = "json"
        wrong_serialization["artifacts"][0]["filename"] = "model.json"
        wrong_serialization["artifacts"][0]["target"] = "model.json"
        wrong_serialization["artifacts"][0]["source"] = wrong_serialization["artifacts"][0][
            "source"
        ].replace("model.gguf", "model.json")
        wrong_serialization["artifacts"][0]["provenance"] = wrong_serialization["artifacts"][0][
            "provenance"
        ].replace("model.gguf", "model.json")
        cases.append((wrong_serialization, "role-matched"))
        oversized_version = manifest()
        oversized_version["version"] = 2**64
        cases.append((oversized_version, "unsigned 64-bit"))
        wrong_target = manifest()
        wrong_target["artifacts"][0]["target"] = "model.json"
        cases.append((wrong_target, "target/serialization"))
        for value, message in cases:
            with self.subTest(message=message):
                with self.assertRaisesRegex(installer.ModelBundleError, message):
                    installer.validate_manifest(value)
        raw = '{"schema":"x","schema":"y"}'
        with self.assertRaisesRegex(installer.ModelBundleError, "duplicate JSON key"):
            json.loads(raw, object_pairs_hook=installer.fail_duplicates)

    def test_redirect_policy_rejects_downgrade_and_limit(self) -> None:
        handler = installer.HttpsRedirectHandler()
        request = installer.urllib.request.Request("https://huggingface.co/a")
        with self.assertRaisesRegex(installer.ModelBundleError, "not HTTPS"):
            handler.redirect_request(request, None, 302, "", {}, "http://example.com/x")
        with self.assertRaisesRegex(installer.ModelBundleError, "not an approved"):
            handler.redirect_request(request, None, 302, "", {}, "https://example.com/x")
        with self.assertRaisesRegex(installer.ModelBundleError, "credential-free"):
            handler.redirect_request(request, None, 302, "", {}, "https://user@huggingface.co/x")
        with self.assertRaisesRegex(installer.ModelBundleError, "port 443"):
            handler.redirect_request(request, None, 302, "", {}, "https://huggingface.co:444/x")
        with self.assertRaisesRegex(installer.ModelBundleError, "invalid port"):
            handler.redirect_request(request, None, 302, "", {}, "https://huggingface.co:99999/x")
        request.redirect_count = installer.REDIRECT_LIMIT
        with self.assertRaisesRegex(installer.ModelBundleError, "redirect count"):
            handler.redirect_request(request, None, 302, "", {}, "https://us.aws.cdn.hf.co/x")

    def test_checked_in_manifest_is_valid(self) -> None:
        data = installer.load_manifest(installer.DEFAULT_MANIFEST)
        self.assertFalse(data["release_complete"])
        self.assertEqual(len(data["artifacts"]), 2)


if __name__ == "__main__":
    unittest.main()
