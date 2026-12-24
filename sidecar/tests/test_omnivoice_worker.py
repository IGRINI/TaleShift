import base64
import io
import sys
import unittest
import wave
from importlib.util import find_spec
from pathlib import Path
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

if find_spec("omnivoice"):
    import numpy as np
    import torch
    import omnivoice_worker as worker
else:
    worker = None


@unittest.skipUnless(worker, "run with the dedicated OmniVoice interpreter")
class OmniVoiceTests(unittest.TestCase):
    def setUp(self):
        worker.unpack_prompt.cache_clear()
        self.engine = worker.Engine.__new__(worker.Engine)
        self.engine.model = Mock()
        self.tokens = torch.arange(80).reshape(8, 10)
        self.prompt = worker.VoiceClonePrompt(self.tokens, "Когда-то.", 0.075)
        self.engine.model.create_voice_clone_prompt.return_value = self.prompt
        self.speech = np.sin(np.arange(48000) * 0.1).astype("float32") * 0.2
        self.bad = np.ones(48000, dtype="float32") * 0.1

    def test_tokens_are_portable_and_reused_without_reprocessing_the_sample(self):
        self.engine.render = Mock(side_effect=[self.bad, self.speech])
        design = self.engine.process({"op": "design", "text": "Когда-то."})
        self.assertEqual(self.engine.render.call_count, 2)
        saved = base64.b64decode(design["profile"])
        del self.engine
        fresh = worker.Engine.__new__(worker.Engine)
        fresh.model = Mock()
        fresh.render = Mock(return_value=self.speech)
        request = {"op": "synthesize", "profile": design["profile"], "text": "Hello", "seed": 123}
        for _ in range(2):
            self.assertEqual(fresh.process(request)["sample_rate"], 24000)
        fresh.model.create_voice_clone_prompt.assert_not_called()
        self.assertEqual(worker.unpack_prompt.cache_info().hits, 1)
        prompt = worker.unpack_prompt(saved)
        self.assertTrue(torch.equal(self.tokens, prompt.ref_audio_tokens))
        self.assertEqual(prompt.ref_text, self.prompt.ref_text)
        self.assertEqual(prompt.ref_rms, self.prompt.ref_rms)

    def test_unusable_reaction_retries_without_tag_and_silence_never_becomes_a_clip(self):
        profile = base64.b64encode(worker.pack_prompt(self.prompt))
        request = dict(op="synthesize", profile=profile, reaction="[sigh]", seed=12)
        self.engine.render = Mock(side_effect=[np.array([]), self.speech])
        self.assertEqual(self.engine.process(request)["op"], "audio")
        self.assertEqual(self.engine.render.call_args_list[0].args[2], "[sigh]")
        self.assertEqual(len(self.engine.render.call_args.args), 2)
        self.engine.render = Mock(return_value=self.bad)
        with self.assertRaises(worker.UnusableSpeech):
            self.engine.process(request)
        self.assertEqual(self.engine.render.call_count, 2)

    def test_silence_rumble_hiss_and_single_transients_are_rejected(self):
        burst = np.zeros_like(self.speech)
        burst[200:1400] = self.speech[:1200]
        self.assertTrue(worker.usable(self.speech))
        for bad in (self.bad, burst, np.sin(np.arange(48000) * 0.002),
                    np.sin(np.arange(48000) * 1.9), np.full(12000, np.nan)):
            self.assertFalse(worker.usable(bad))

    def test_whisper_is_deterministic_and_preserves_length(self):
        baseline = worker.master(self.speech, 100)
        whisper = worker.master(self.speech, 100, 0)
        self.assertEqual(len(baseline), len(whisper))
        self.assertLess(np.abs(whisper).max(), np.abs(baseline).max())
        self.assertTrue(np.array_equal(whisper, worker.master(self.speech, 100, 0)))
        self.assertFalse(np.array_equal(whisper, worker.master(self.speech, 100, 1)))

    def test_clone_accepts_pcm_and_rejects_empty_truncated_or_oversized_samples(self):
        def wav(samples):
            stream = io.BytesIO()
            with wave.open(stream, "wb") as file:
                file.setparams((1, 2, 24000, 0, "NONE", ""))
                file.writeframes((samples * 32767).astype("<i2").tobytes())
            return stream.getvalue()

        good = wav(self.speech)
        audio, rate = worker.decode_reference(base64.b64encode(good))
        self.assertEqual(rate, 24000)
        self.assertEqual(audio.shape, self.speech.shape)
        for data in (b"bad", wav(self.bad), good[:-10], wav(self.speech[:100]), wav(np.tile(self.speech, 11))):
            with self.assertRaises(worker.InvalidSample):
                worker.decode_reference(base64.b64encode(data))
