import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import local_stt


class LocalSpeechTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.model = Path(temp.name) / "faster-whisper-large-v3"
        self.model.mkdir()
        for name in ("config.json", "model.bin", "tokenizer.json", "preprocessor_config.json"):
            (self.model / name).touch()

    def test_large_uses_cpu_and_joins_segments(self):
        factory = Mock()
        factory.return_value.model.device = "cpu"
        factory.return_value.transcribe.return_value = (
            iter(SimpleNamespace(text=text) for text in ["  Иду к двери.", "", " Слушаю. "]), None
        )
        with patch.dict(sys.modules, {"faster_whisper": SimpleNamespace(WhisperModel=factory)}):
            engine = local_stt.load(self.model, "ru-RU")
        self.assertEqual(engine.name, "Whisper Large v3")
        self.assertEqual(engine.device, "cpu")
        self.assertEqual(factory.call_args.args[0], str(self.model))
        self.assertTrue(factory.call_args.kwargs["local_files_only"])
        self.assertEqual(factory.call_args.kwargs["device"], "cpu")
        self.assertEqual(factory.call_args.kwargs["compute_type"], "int8")
        self.assertEqual(engine.transcribe([0], 16000), "Иду к двери. Слушаю.")
        kwargs = factory.return_value.transcribe.call_args.kwargs
        self.assertEqual(kwargs["language"], "ru")
        self.assertEqual(kwargs["task"], "transcribe")
        self.assertTrue(kwargs["vad_filter"])

    def test_partial_snapshot_does_not_download_a_tokenizer(self):
        (self.model / "tokenizer.json").unlink()
        with self.assertRaisesRegex(RuntimeError, "tokenizer"):
            local_stt.load(self.model, "auto")

    def test_managed_model_uses_transformers(self):
        (self.model / "model.bin").unlink()
        with patch.object(local_stt, "_transformers") as loader:
            local_stt.load(self.model, "auto")
        loader.assert_called_once_with(self.model, None)
