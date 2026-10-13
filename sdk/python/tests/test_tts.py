import sys
import types
import unittest
from unittest.mock import Mock, patch
from sema_lang_sdk import tts


class TTSPrerequisiteTest(unittest.TestCase):
    def test_missing_speaker_asset_propagates_without_random_fallback(self):
        datasets = types.ModuleType("datasets")
        datasets.load_dataset = Mock(side_effect=OSError("speaker asset unavailable"))
        torch = Mock()
        with patch.dict(sys.modules, {"datasets": datasets}):
            with self.assertRaisesRegex(OSError, "speaker asset unavailable"):
                tts._speaker_embedding(torch)
        torch.tensor.assert_not_called()
        torch.manual_seed.assert_not_called()
        torch.randn.assert_not_called()

    def test_admitted_speaker_asset_is_used(self):
        datasets = types.ModuleType("datasets")
        vector = [0.25] * 512
        datasets.load_dataset = Mock(return_value={7306: {"xvector": vector}})
        torch = Mock()
        expected = torch.tensor.return_value.unsqueeze.return_value
        with patch.dict(sys.modules, {"datasets": datasets}):
            actual = tts._speaker_embedding(torch)
        self.assertIs(actual, expected)
        datasets.load_dataset.assert_called_once_with("Matthijs/cmu-arctic-xvectors", split="validation")
        torch.tensor.assert_called_once_with(vector)
        torch.tensor.return_value.unsqueeze.assert_called_once_with(0)
        torch.randn.assert_not_called()


if __name__ == "__main__":
    unittest.main()
