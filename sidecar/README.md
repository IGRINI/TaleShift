# TaleShift inference sidecar

English | [Русский](README.ru.md)

`serve.py` is the local inference process used by the Rust application. It can
host five optional components in one API:

- Qwen3 embeddings (`POST /v1/embeddings`);
- Jina reranking (`POST /rerank`);
- multilingual Whisper Small STT (`POST /transcribe` with raw WebM/WAV audio);
- Qwen3 TTS (`POST /speak`, `POST /speak_stream`);
- ComfyUI image generation (`POST /images/generate`);
- background removal for character sprites (`POST /images/cutout`).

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
| `IMAGE_COMFY_WORKFLOW` | Existing compatible Qwen-Image workflow exported in API format |
| `SPRITE_CUTOUT_BACKEND` | `auto` (default), `comfy`, `onnx` or `fallback` |
| `SPRITE_CUTOUT_COMFY_MODEL` | `BiRefNetRMBG` model name, default `BiRefNet_toonout` |
| `SPRITE_CUTOUT_MODEL` | ONNX matting model, default `<inference-home>/models/cutout/birefnet_lite.onnx` |

## Sprites: reference images and background removal

Character sprites are drawn full-body on a plain white background and cut out afterwards.

- `POST /images/generate` accepts `references`, a list of base64 images (at most three) that the
  model must keep the subject of; the prompt addresses them as `<image1>`, `<image2>`. A Qwen-Image
  2.1 workflow gets them through `TextEncodeQwenImage21` (`images.image_N`, the same way the
  reference-edit mode of the ComfyUI artist tools builds it), the managed FLUX.2 Klein through
  `ReferenceLatent`. SDXL checkpoints ignore them. The response reports `references_used`.
- `POST /images/cutout` takes raw PNG, JPEG or WebP bytes and stores a transparent PNG trimmed to
  the figure, so the last row is where the feet touch the ground. The matte comes from the first
  source that works: the `BiRefNetRMBG` node of ComfyUI-RMBG on the connected ComfyUI server, a
  BiRefNet-style ONNX model through onnxruntime, then a flat-background heuristic. The response
  names the one used in `method` (`comfy`, `model` or `fallback`). The heuristic is only a safety
  net: white clothes touching the background suffer, so install one of the model backends.

An ONNX model must take a `1x3xHxW` float image (ImageNet mean and standard deviation, override
with `SPRITE_CUTOUT_MEAN` and `SPRITE_CUTOUT_STD`) and return a matte; logits are passed through a
sigmoid. `SPRITE_CUTOUT_OUTPUT_INDEX` picks the output of multi-output models.

For integrity checks without downloading:

```powershell
.\setup.cmd -Profile Rag -VerifyOnly
```
