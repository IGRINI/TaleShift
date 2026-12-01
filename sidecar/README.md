# TaleShift inference sidecar

English | [Русский](README.ru.md)

`serve.py` is the local inference process used by the Rust application. It can
host five optional components in one API:

- Qwen3 embeddings (`POST /v1/embeddings`);
- Jina reranking (`POST /rerank`);
- multilingual Whisper Small STT (`POST /transcribe` with raw WebM/WAV audio);
- Qwen3 TTS (`POST /speak`, `POST /speak_stream`);
- ComfyUI image generation (`POST /images/generate`).

The application starts this process on demand and waits for `GET /health`.
PyAV decodes browser audio using libraries bundled in its wheel, so local STT
does not require a system ffmpeg executable. When local STT is unavailable or
disabled, the Rust server keeps the existing connector transcription fallback.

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
| `STT_MAX_BYTES`, `STT_MAX_SECONDS` | Raw body and decoded-duration limits (32 MiB / 600 s by default) |
| `USE_FLASH` | `auto`, `1` or `0` |
| `GMLAB_SIDECAR_PORT` | API port, default `8077` |
| `GMLAB_ALLOW_RUNTIME_DOWNLOADS` | Opt in to ad-hoc embedder/reranker downloads; disabled by default. STT always loads locally only |
| `IMAGE_COMFY_PORT` | ComfyUI port, default `8188` |
| `IMAGE_COMFY_URL` | Base URL of an existing ComfyUI server |
| `IMAGE_COMFY_WORKFLOW` | Optional API graph used for the Turbo workflow |

For integrity checks without downloading:

```powershell
.\setup.cmd -Profile Rag -VerifyOnly
```

## Reference images

`POST /images/generate` accepts a single `prompt`, a Qwen `workflow` (`turbo` by default, or `standard`), optional `model` and `text_encoder` filenames, and
`auto_prompt` (default `false`). QW2.1 AusBoss uses the requested canvas for a new picture.
Supply `references` as an ordered list of up to six base64 images to activate Edit picture.
Image 1 sets the edit canvas and supplies the subject. Images 2–6 provide additional references.
The edit branch enables the consistency LoRA. With Auto prompt on, the writer also sees image 1.
Set `edit_picture` to `false` to use the pictures as references for a new composition on the requested canvas.
The response includes the selected weights, actual output dimensions and `references_used`.

Turbo uses eight Euler steps at CFG 1. An explicit step count resamples its sigma schedule.
Standard uses the base Qwen-Image 2.1 weights and the simple Euler schedule at CFG 1, with 25 steps by default.
Standard edits use the consistency LoRA at strength 0.5 and return to the source dimensions, capped at 2 megapixels.
The managed FLUX.2 Klein workflow accepts references through `ReferenceLatent`.
SDXL checkpoints generate from text. The editable ComfyUI graph and its TaleShift API version
are in [workflows](workflows/).
