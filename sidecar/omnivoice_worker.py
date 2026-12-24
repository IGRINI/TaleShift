import base64
import functools
import io
import json
import math
import os
import struct
import sys
import wave

import numpy as np
from safetensors.torch import load, save
from scipy import ndimage, signal
import torch
from omnivoice import OmniVoice, VoiceClonePrompt


RATE = 24000
STEPS = 16
FILTER = signal.butter(2, 65, "highpass", fs=RATE, output="sos")
VOCAL = signal.butter(3, [100, 1600], "bandpass", fs=RATE, output="sos")


class InvalidSample(ValueError):
    pass


class UnusableSpeech(ValueError):
    pass


def decode_reference(encoded):
    try:
        data = base64.b64decode(encoded, validate=True)
        with wave.open(io.BytesIO(data)) as wav:
            sr = wav.getframerate()
            channels = wav.getnchannels()
            frames = wav.getnframes()
            if (
                wav.getsampwidth() != 2 or channels not in (1, 2)
                or sr not in (8000, 12000, 16000, 22050, 24000, 32000, 44100, 48000)
                or not 2 * sr <= frames <= 20 * sr
            ):
                raise InvalidSample
            pcm = wav.readframes(frames)
            if len(pcm) != frames * channels * 2:
                raise InvalidSample
            samples = np.frombuffer(pcm, "<i2").reshape(-1, channels).mean(axis=1) / 32768
    except (ValueError, EOFError, wave.Error, struct.error) as error:
        raise InvalidSample from error
    if np.std(samples) < 0.001:
        raise InvalidSample
    return samples.astype(np.float32), sr


def pack_prompt(prompt):
    tokens = prompt.ref_audio_tokens.detach().to(device="cpu", dtype=torch.int16)
    if tokens.ndim != 2 or tokens.size(0) != 8 or not 1 <= tokens.size(1) <= 1024:
        raise InvalidSample
    if not math.isfinite(prompt.ref_rms) or prompt.ref_rms <= 0:
        raise InvalidSample
    return save({
        "omnivoice_v1": tokens.contiguous(),
        "text": torch.tensor(list(prompt.ref_text.encode("utf-8")), dtype=torch.uint8),
        "rms": torch.tensor(float(prompt.ref_rms), dtype=torch.float64),
    })


@functools.lru_cache(maxsize=16)
def unpack_prompt(payload):
    values = load(payload)
    tokens = values["omnivoice_v1"]
    rms = values["rms"].item()
    text = bytes(values["text"].tolist()).decode("utf-8")
    if (
        tokens.ndim != 2 or tokens.size(0) != 8 or not 1 <= tokens.size(1) <= 1024
        or tokens.min() < 0 or tokens.max() >= 1024 or not 0 < rms <= 1 or not text
    ):
        raise ValueError("Invalid voice profile")
    return VoiceClonePrompt(ref_audio_tokens=tokens.long(), ref_text=text, ref_rms=rms)


def usable(samples):
    if samples.size < RATE // 10 or not np.isfinite(samples).all():
        return False
    power = np.mean(samples ** 2)
    if power < 1e-6 or np.mean(np.diff(samples) ** 2) < power * 0.008:
        return False
    band = signal.sosfilt(VOCAL, samples)
    width = RATE // 40
    frames = band[:band.size // width * width].reshape(-1, width)
    levels = np.mean(frames ** 2, axis=1)
    return bool(levels.mean() > power * 0.035 and np.mean(levels > levels.max() * 0.003) > 0.12)


def whisper(audio, seed):
    if np.mean(np.diff(audio) ** 2) > 0.5 * np.mean(audio ** 2):
        return audio
    params = dict(fs=RATE, nperseg=600, noverlap=450)
    frequencies, _, spectrum = signal.stft(audio, **params)
    envelope = np.sqrt(ndimage.gaussian_filter1d(np.abs(spectrum) ** 2, 2.2, axis=0))
    phase = np.random.default_rng(seed).uniform(-np.pi, np.pi, spectrum.shape)
    breath = envelope * np.exp(1j * phase)
    weight = np.interp(frequencies, [0, 100, 380, 1700, 5500], [0, 0.08, 0.55, 1.1, 0.8])
    mix = (breath * 1.5 + 0.11 * spectrum) * weight[:, None]
    return signal.istft(mix, **params)[1][:audio.size]


def master(samples, pitch, whisper_seed=None):
    audio = signal.sosfilt(FILTER, samples)
    if whisper_seed is not None:
        audio = whisper(audio, whisper_seed)
    if pitch != 100:
        audio = signal.resample_poly(audio, 100, pitch)
    fade = np.linspace(0, 1, min(120, len(audio) // 2))
    audio[:len(fade)] *= fade
    audio[-len(fade):] *= fade[::-1]
    audio = np.tanh(audio * 1.6)
    peak = np.abs(audio).max()
    if not np.isfinite(peak) or peak < 0.001:
        raise ValueError("Empty audio")
    gain = -2 if whisper_seed is None else -5
    return np.rint(audio * (32767 * 10 ** (gain / 20) / peak)).astype("<i2")


class Engine:
    def __init__(self):
        device = os.environ.get("GM_OMNIVOICE_DEVICE", "auto")
        if device == "auto":
            device = "cuda:0" if torch.cuda.is_available() else "cpu"
        dtype = torch.float32 if device == "cpu" else torch.float16
        self.model = OmniVoice.from_pretrained(
            os.environ["OMNIVOICE_MODEL"], device_map=device, dtype=dtype,
            local_files_only=True, load_asr=False,
        ).eval()
        if self.model.sampling_rate != RATE:
            raise ValueError("Unsupported sample rate")

    def render(self, message, prompt=None, reaction=None, attempt=0):
        torch.manual_seed(message["seed"] + attempt)
        text = message["text"]
        pitch = message.get("pitch", 100)
        audio = self.model.generate(
            text=f"{reaction} {text}" if reaction else text,
            language=message["language"],
            instruct=message.get("instruct"),
            voice_clone_prompt=prompt,
            speed=message.get("speed", 1.0) * 100 / pitch,
            num_step=32 if prompt is None or attempt else STEPS,
        )[0]
        return np.asarray(audio, dtype=np.float32).reshape(-1)

    @torch.inference_mode()
    def process(self, message):
        op = message["op"]
        if op in ("design", "clone"):
            if op == "design":
                for attempt in range(3):
                    audio = self.render(message, attempt=attempt)
                    if usable(audio):
                        break
                else:
                    raise UnusableSpeech
                reference = (signal.sosfilt(FILTER, audio).astype(np.float32), RATE)
            else:
                reference = decode_reference(message["wav"])
            if not message["text"].strip():
                raise InvalidSample
            try:
                prompt = self.model.create_voice_clone_prompt(
                    ref_audio=reference, ref_text=message["text"]
                )
            except ValueError as error:
                raise InvalidSample from error
            return {"op": "profile", "profile": base64.b64encode(pack_prompt(prompt)).decode("ascii")}
        if op != "synthesize":
            raise ValueError("Unknown request")
        prompt = unpack_prompt(base64.b64decode(message["profile"], validate=True))
        reaction = message.get("reaction")
        audio = self.render(message, prompt, reaction)
        if not usable(audio):
            audio = self.render(message, prompt, attempt=1)
            if not usable(audio):
                raise UnusableSpeech
        whisper_seed = message["seed"] if message.get("instruct") == "whisper" else None
        pcm = master(audio, message.get("pitch", 100), whisper_seed)
        return {
            "op": "audio", "sample_rate": RATE, "audio_format": "s16le",
            "n_samples": len(pcm), "audio_pcm_b64": base64.b64encode(pcm).decode("ascii"),
        }


def send(output, frame):
    data = json.dumps(frame).encode("utf-8")
    output.write(struct.pack(">I", len(data)) + data)
    output.flush()


def main():
    output = sys.stdout.buffer
    sys.stdout = sys.stderr
    send(output, {"op": "ready", "engine": "omnivoice"})
    engine = None
    while header := sys.stdin.buffer.read(4):
        size, = struct.unpack(">I", header)
        if not 0 < size <= 8 * 1024 * 1024:
            return
        try:
            message = json.loads(sys.stdin.buffer.read(size))
            if engine is None:
                engine = Engine()
            response = engine.process(message)
        except Exception as error:
            response = {"op": "error", "message": type(error).__name__}
        send(output, response)


if __name__ == "__main__":
    main()
