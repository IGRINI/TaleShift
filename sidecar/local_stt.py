from __future__ import annotations

import os
from dataclasses import dataclass
from pathlib import Path
from typing import Callable


@dataclass(frozen=True)
class Recognizer:
    name: str
    backend: str
    device: str
    transcribe: Callable


def load(path: Path, language: str) -> Recognizer:
    if not path.is_dir() or not (path / "config.json").is_file():
        raise RuntimeError(f"Local Whisper model not found at {path}")
    language = language.strip().lower().split("-")[0]
    code = None if language in ("", "auto") else language
    if (path / "model.bin").is_file():
        return _faster_whisper(path, code)
    return _transformers(path, code)


def _faster_whisper(path: Path, language: str | None) -> Recognizer:
    for name in ("tokenizer.json", "preprocessor_config.json"):
        if not (path / name).is_file():
            raise RuntimeError(f"Incomplete local faster-whisper model: missing {name}")
    from faster_whisper import WhisperModel

    engine = WhisperModel(
        str(path), device="cpu", compute_type="int8",
        cpu_threads=min(8, os.cpu_count() or 4), local_files_only=True,
    )

    def recognize(audio, sample_rate):
        if sample_rate != 16000:
            raise ValueError("Whisper expects 16 kHz audio")
        segments, _ = engine.transcribe(
            audio, language=language, task="transcribe", beam_size=5,
            temperature=0.0, vad_filter=True, condition_on_previous_text=False,
            vad_parameters={"min_silence_duration_ms": 600, "speech_pad_ms": 300},
        )
        return " ".join(segment.text.strip() for segment in segments if segment.text.strip())

    large = any(p.lower().endswith("faster-whisper-large-v3") for p in path.parts)
    return Recognizer("Whisper Large v3" if large else "Whisper", "faster-whisper", engine.model.device, recognize)


def _transformers(path: Path, language: str | None) -> Recognizer:
    import torch
    from transformers import AutoModelForSpeechSeq2Seq, AutoProcessor, pipeline

    processor = AutoProcessor.from_pretrained(path, local_files_only=True)
    model = AutoModelForSpeechSeq2Seq.from_pretrained(
        path, local_files_only=True, use_safetensors=True,
        low_cpu_mem_usage=True, dtype=torch.float32,
    ).eval()
    engine = pipeline(
        "automatic-speech-recognition", model=model, tokenizer=processor.tokenizer,
        feature_extractor=processor.feature_extractor, device=-1, dtype=torch.float32,
        chunk_length_s=30, stride_length_s=(5, 5),
    )
    options = {"task": "transcribe"}
    if language:
        options["language"] = language

    def recognize(audio, sample_rate):
        result = engine({"raw": audio, "sampling_rate": sample_rate},
                        return_timestamps=True, generate_kwargs=options)
        return str(result.get("text", "")) if isinstance(result, dict) else ""

    return Recognizer("Whisper", "transformers", "cpu", recognize)
