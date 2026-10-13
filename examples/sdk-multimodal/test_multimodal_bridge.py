import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import multimodal_bridge as bridge


class MultimodalBridgeTest(unittest.TestCase):
    def setUp(self) -> None:
        self.fixture_env = patch.dict(os.environ, {bridge._BACKEND_ENV: "fixture"})
        self.fixture_env.start()
        self.addCleanup(self.fixture_env.stop)
        self.image = Path(__file__).with_name("text.png")

    def test_fixture_exercises_every_operation(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            audio = Path(directory, "spoken.wav")
            self.assertEqual(bridge.profile(), "fixture")
            self.assertEqual(
                bridge.caption(str(self.image)),
                "a red outlined box beside the text HELLO SEMA",
            )
            self.assertEqual(bridge.ocr(str(self.image)), "HELLO SEMA")
            self.assertEqual(
                bridge.vqa(str(self.image), "what color is the box?"), "red"
            )
            self.assertEqual(bridge.speak(bridge._FIXTURE_TEXT, str(audio)), str(audio))
            self.assertEqual(bridge.transcribe(str(audio)), bridge._FIXTURE_TEXT)

    def test_fixture_rejects_substituted_inputs(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            image = Path(directory, "substituted.png")
            image.write_bytes(b"not the checked-in image")
            with self.assertRaisesRegex(ValueError, "image digest mismatch"):
                bridge.caption(str(image))
            with self.assertRaisesRegex(ValueError, "accepts only"):
                bridge.vqa(str(self.image), "what shape is shown?")

    def test_real_profile_never_falls_back_to_fixture(self) -> None:
        with (
            patch.dict(os.environ, {bridge._BACKEND_ENV: "real"}),
            patch.object(bridge, "import_module", side_effect=ModuleNotFoundError("absent")),
        ):
            with self.assertRaisesRegex(ModuleNotFoundError, "absent"):
                bridge.caption(str(self.image))

    def test_unknown_profile_fails_before_dispatch(self) -> None:
        with patch.dict(os.environ, {bridge._BACKEND_ENV: "typo"}):
            with self.assertRaisesRegex(ValueError, "must be fixture or real"):
                bridge.profile()


    def test_written_container_and_frames(self):
        import struct
        import wave
        with tempfile.TemporaryDirectory() as directory:
            audio = Path(directory, "spoken.wav")
            bridge.speak(bridge._FIXTURE_TEXT, str(audio))
            self.assertEqual(bridge.validate_audio(str(audio)), {"channels": 1, "sample_width": 2, "sample_rate": 16000, "frames": 4000})
            with wave.open(str(audio), "rb") as reader:
                self.assertEqual(reader.readframes(4000), struct.pack("<4000h", *([1200, -1200] * 2000)))
            audio.write_bytes(b"invalid")
            with self.assertRaises((wave.Error, EOFError)):
                bridge.validate_audio(str(audio))

    def test_bad_text_has_no_output(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory, "forbidden.wav")
            with self.assertRaisesRegex(ValueError, "accepts only"):
                bridge.speak("changed text", str(output))
            self.assertFalse(output.exists())


if __name__ == "__main__":
    unittest.main()
