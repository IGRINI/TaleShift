# TaleShift inference sidecar

English | [Русский](README.ru.md)

`serve.py` is the local inference process used by the Rust application. It can
host five optional components in one API:

- Qwen3 embeddings (`POST /v1/embeddings`);
- Jina reranking (`POST /rerank`);
- multilingual Whisper and faster-whisper STT on CPU (`POST /transcribe` with raw WebM/WAV audio);
- Qwen3 TTS (`POST /speak`, `POST /speak_stream`);
- ComfyUI image generation (`POST /images/generate`).

The application starts this process on demand and waits for `GET /health`.
PyAV decodes browser audio using libraries bundled in its wheel, so local STT
does not require a system ffmpeg executable. Local recognition errors are returned to the user. Only when local STT is disabled can the Rust server use the chat connector for transcription.

Qwen3-TTS unloads after five idle minutes. The next `/speak` or `/speak_stream` request reloads it. In `GET /health`, `tts.up` indicates service availability and `tts.warm` indicates whether the model is in memory. Other components keep running.

## Role speech with OmniVoice

Run `.\setup.cmd -OmniVoiceOnly` from the repository root. TaleShift embeds `omnivoice_worker.py` and starts it in the isolated `omnivoice/.venv` environment on demand. The worker communicates over pipes. The optional local Whisper service can transcribe a sample. See the [OmniVoice API](../docs/OMNIVOICE.md).

## Installation

Do not assemble the Python environments or model folders by hand. From the
repository root run:

```powershell
.\setup.cmd -Profile Rag
```

Setup reuses configured RAG model directories and looks for complete snapshots
in the local Hugging Face cache. It verifies managed files against `models.json`.
Use `setup.cmd -ComfyUrl <URL>` to connect an existing ComfyUI. For ComfyUI-only
use, setup can create a lightweight Python environment in `comfy\.venv`.

Default layout:

```text
%LOCALAPPDATA%\gm-lab\inference\
  runtime\.venv\
  comfy\.venv\
  models\embedder\
  models\reranker\
  models\stt\
  tts\qwen17b_base\
  image\.venv\
  image\ComfyUI\
  logs\sidecar.log
```

The legacy `gm-lab` directory name is intentionally kept for compatibility
with existing installations.

Use `setup.cmd -InferenceHome <path>` to place this tree elsewhere. Model
downloads resume when setup is rerun. Hugging Face credentials are optional for
the current public artifacts and are never persisted by setup.

## Important compatibility notes

- Text models and TTS require NVIDIA Ampere/RTX 30 or newer with BF16 support.
- The managed FLUX.2 stack uses NVFP4 and requires NVIDIA Blackwell / RTX 50
  (compute capability 10 or newer).
- Flash Attention is optional. `USE_FLASH=auto` enables it only when an
  importable compatible package is present.
- Jina Reranker is CC BY-NC 4.0. Image encoder/VAE license metadata is currently
  incomplete. Review [`../THIRD_PARTY_NOTICES.md`](../THIRD_PARTY_NOTICES.md).

## Standalone development

After setup, activate the managed runtime or call its Python directly:

```powershell
$root = "$env:LOCALAPPDATA\gm-lab\inference"
$env:GM_INFERENCE_HOME = $root
$env:EMBEDDER_ENABLED = "1"
$env:RERANKER_ENABLED = "1"
$env:STT_ENABLED = "1"
$env:EMBEDDER_MODEL = "$root\models\embedder"
$env:RERANKER_MODEL = "$root\models\reranker"
$env:STT_MODEL = "$root\models\stt"
$env:TTS_ENABLED = "0"
$env:IMAGE_ENABLED = "0"
& "$root\runtime\.venv\Scripts\python.exe" .\sidecar\serve.py
```

The default API address is `http://127.0.0.1:8077`. Logs are written to
`<inference-home>/logs/sidecar.log`.

Main environment variables:

| Variable | Purpose |
|---|---|
| `GM_INFERENCE_HOME` | Root of the managed installation |
| `EMBEDDER_ENABLED`, `RERANKER_ENABLED` | Enable RAG components |
| `STT_ENABLED`, `TTS_ENABLED`, `IMAGE_ENABLED` | Enable optional media components |
| `EMBEDDER_MODEL`, `RERANKER_MODEL`, `STT_MODEL` | Preinstalled local snapshot directory |
| `EMBEDDER_QUANT`, `RERANKER_QUANT` | `bf16` or `nf4` |
| `GM_STT_LANGUAGE` | Dictation language such as `ru`, or `auto` for detection. For faster-whisper, point `STT_MODEL` at a directory containing `model.bin`, `config.json`, `tokenizer.json` and `preprocessor_config.json`. |
| `STT_MAX_BYTES`, `STT_MAX_SECONDS` | Raw body and decoded-duration limits (32 MiB / 600 s by default) |
| `USE_FLASH` | `auto`, `1` or `0` |
| `GMLAB_SIDECAR_PORT` | API port, default `8077` |
| `GMLAB_ALLOW_RUNTIME_DOWNLOADS` | Opt in to ad-hoc embedder/reranker downloads; disabled by default. STT always loads locally only |
| `IMAGE_COMFY_PORT` | Initial ComfyUI port (managed default `8188`, external default `8189`) |
| `IMAGE_COMFY_URL` | Base URL of an existing ComfyUI server |

For integrity checks without downloading:

```powershell
.\setup.cmd -Profile Rag -VerifyOnly
```

## Reference images

`POST /images/generate` accepts a `prompt`, a `family` (`h3` or `qwen21`), a `comfy_port` and optional installed filenames for `model`, `text_encoder` and `vae`. An empty selection uses the defaults for the chosen diffusion model. The ordered base64 images in `references` select the edit graph. A new composition with references can set `edit_picture` to `false` to use the requested aspect ratio.

| Family | References | Generation control |
| --- | --- | --- |
| MiniMax-H3-Image and P-Image-OSS | 0–8 | `megapixels` from 1 to 16, default 16 |
| Qwen-Image 2.1, including NoctQA | 0–6 | `steps`, default 25 |

Set `lora` to an installed filename, `lora_strength` to a number from 0 to 1 and `lora_trigger` to the text to append when the adapter is active. The response includes the selected weights, actual saved dimensions and `references_used`. Set `downscale_to_requested` to `true` to reduce oversized output with Lanczos after generation. The default keeps the original image, and smaller images are never enlarged.

The catalog recognizes model families from loader filenames and subfolders. Place a renamed weight under `MiniMax-H3-Image`, `P-Image-OSS` or `Qwen-Image-2.1` in the corresponding ComfyUI model directory. The editable templates and their runtime API graphs are in [workflows](workflows/).
