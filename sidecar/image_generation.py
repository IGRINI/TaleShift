import base64
import hashlib
import io
import json
import os
import random
import re
import subprocess
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from dataclasses import dataclass
from pathlib import Path

from qwen_workflow import BUNDLED_WORKFLOW, MAX_PICTURES, STANDARD_EDIT_MEGAPIXELS, STANDARD_WORKFLOW, QwenWorkflow

IMAGE_ENABLED = os.environ.get("IMAGE_ENABLED", "1") == "1"
_IMAGE_RUNTIME_DEFAULT = Path(os.environ.get("GM_INFERENCE_HOME", ".")) / "image"
IMAGE_RUNTIME_ROOT = Path(os.environ.get("IMAGE_RUNTIME_ROOT", str(_IMAGE_RUNTIME_DEFAULT))).resolve()
IMAGE_COMFY_DIR = Path(os.environ.get("IMAGE_COMFY_DIR", str(IMAGE_RUNTIME_ROOT / "ComfyUI"))).resolve()
IMAGE_PYTHON = Path(os.environ.get(
    "IMAGE_PYTHON",
    str(IMAGE_RUNTIME_ROOT / ".venv" / ("Scripts/python.exe" if os.name == "nt" else "bin/python")),
)).resolve()
IMAGE_OUTPUT_DIR = Path(os.environ.get("IMAGE_OUTPUT_DIR", str(IMAGE_RUNTIME_ROOT / "generated"))).resolve()
IMAGE_HF_HOME = Path(os.environ.get("IMAGE_HF_HOME", str(IMAGE_RUNTIME_ROOT / "hf"))).resolve()
IMAGE_COMFY_HOST = os.environ.get("IMAGE_COMFY_HOST", "127.0.0.1").strip() or "127.0.0.1"
IMAGE_COMFY_PORT = int(os.environ.get("IMAGE_COMFY_PORT", "8188") or "8188")
_configured_url = os.environ.get("IMAGE_COMFY_URL", "").strip()
IMAGE_COMFY_URL = (_configured_url or f"http://{IMAGE_COMFY_HOST}:{IMAGE_COMFY_PORT}").rstrip("/")
_workflow_path = os.environ.get("IMAGE_COMFY_WORKFLOW", "").strip()
IMAGE_COMFY_WORKFLOW = Path(_workflow_path).resolve() if _workflow_path else None
IMAGE_EXTERNAL = bool(_configured_url or IMAGE_COMFY_WORKFLOW)
IMAGE_TIMEOUT_SECONDS = float(os.environ.get("IMAGE_TIMEOUT_SECONDS", "300") or "300")
IMAGE_MAX_WIDTH = int(os.environ.get("IMAGE_MAX_WIDTH", "2048") or "2048")
IMAGE_MAX_HEIGHT = int(os.environ.get("IMAGE_MAX_HEIGHT", "2048") or "2048")
IMAGE_MAX_BATCH = int(os.environ.get("IMAGE_MAX_BATCH", "4") or "4")
IMAGE_MAX_STEPS = int(os.environ.get("IMAGE_MAX_STEPS", "50") or "50")
IMAGE_MAX_REFERENCES = max(0, min(MAX_PICTURES, int(os.environ.get("IMAGE_MAX_REFERENCES") or MAX_PICTURES)))
IMAGE_REFERENCE_MAX_BYTES = int(os.environ.get("IMAGE_REFERENCE_MAX_BYTES", str(24 * 1024 * 1024)) or "0")
IMAGE_REFERENCE_MAX_PIXELS = int(os.environ.get("IMAGE_REFERENCE_MAX_PIXELS", "1100000") or "1100000")
_standard_edit_pixels = int(STANDARD_EDIT_MEGAPIXELS * 1024**2)
IMAGE_STANDARD_EDIT_MAX_PIXELS = min(
    _standard_edit_pixels, int(os.environ.get("IMAGE_REFERENCE_MAX_PIXELS") or _standard_edit_pixels)
)
IMAGE_WARMUP_MODEL = os.environ.get("IMAGE_WARMUP_MODEL", "nvfp4").strip().lower() or "nvfp4"
IMAGE_WARMUP_STEPS = int(os.environ.get("IMAGE_WARMUP_STEPS", "1") or "1")
IMAGE_WARMUP_WIDTH = int(os.environ.get("IMAGE_WARMUP_WIDTH", "1024") or "1024")
IMAGE_WARMUP_HEIGHT = int(os.environ.get("IMAGE_WARMUP_HEIGHT", "1024") or "1024")
IMAGE_COMFY_LOG = Path(os.environ.get("IMAGE_COMFY_LOG", str(IMAGE_COMFY_DIR / "server_image.log"))).resolve()

IMAGE_PRESETS = {
    "nvfp4": ("flux-2-klein-4b-nvfp4.safetensors", "qwen_3_4b_fp4_flux2.safetensors"),
}

STATE = {
    "image_process": None,
    "image_warm": False,
    "image_error": "",
}
_image_lock = threading.Lock()
_catalog_lock = threading.Lock()


@dataclass
class ImageCatalog:
    models: dict[str, str]
    text_encoders: list[str]
    default_encoder: str | None
    default_model: str | None

    def options(self, variant: str) -> dict:
        return {
            "models": list(self.models),
            "diffusion_models": [name for name, kind in self.models.items() if kind == "workflow"],
            "text_encoders": self.text_encoders,
            "default_text_encoder": self.default_encoder,
            "default_model": self.default_model,
            "workflow": variant,
            "comfy_url": IMAGE_COMFY_URL,
        }


_catalog_cache: dict[str, tuple[float, ImageCatalog]] = {}


class ImageRequestError(RuntimeError):
    def __init__(self, status_code: int, message: str):
        super().__init__(message)
        self.status_code = status_code
        self.message = message


def _load_comfy_workflow(variant: str = "turbo") -> QwenWorkflow:
    if variant == "standard":
        path = STANDARD_WORKFLOW
    elif variant == "turbo":
        path = IMAGE_COMFY_WORKFLOW or BUNDLED_WORKFLOW
    else:
        raise ImageRequestError(400, f"unknown image workflow: {variant}")
    try:
        return QwenWorkflow(path)
    except (OSError, ValueError, KeyError, TypeError) as e:
        raise ImageRequestError(503, f"invalid ComfyUI workflow {path}: {e}") from e


def _image_runtime_error() -> str | None:
    checks = [
        (IMAGE_RUNTIME_ROOT, "image runtime root"),
        (IMAGE_COMFY_DIR, "ComfyUI dir"),
        (IMAGE_COMFY_DIR / "main.py", "ComfyUI main.py"),
        (IMAGE_PYTHON, "image Python"),
        (IMAGE_COMFY_DIR / "models" / "vae" / "flux2-vae.safetensors", "Flux VAE"),
    ]
    for path, label in checks:
        if not path.exists():
            return f"missing {label}: {path}"
    for model, (unet, clip) in IMAGE_PRESETS.items():
        if not (IMAGE_COMFY_DIR / "models" / "diffusion_models" / unet).exists():
            return f"missing image diffusion model for {model}: {unet}"
        if not (IMAGE_COMFY_DIR / "models" / "text_encoders" / clip).exists():
            return f"missing image text encoder for {model}: {clip}"
    return None


def _image_server_up(timeout: float = 2.0) -> bool:
    try:
        stats = _comfy_get_json("/system_stats", timeout=timeout)
        return isinstance(stats, dict) and "system" in stats and "devices" in stats
    except (OSError, ValueError):
        return False


def _model_choices(node_type: str, input_name: str) -> list[str]:
    info = _comfy_get_json(f"/object_info/{node_type}", timeout=2.0)
    choices = info.get(node_type, {}).get("input", {}).get("required", {}).get(input_name, [])
    if not choices:
        return []
    options = choices[0]
    if options == "COMBO" and len(choices) > 1:
        options = choices[1].get("options", [])
    if not isinstance(options, list):
        return []
    return [name for name in options if isinstance(name, str) and name]


def _external_catalog(variant: str = "turbo") -> ImageCatalog:
    with _catalog_lock:
        cached = _catalog_cache.get(variant)
        if cached and time.monotonic() < cached[0]:
            return cached[1]
        template = _load_comfy_workflow(variant)
        custom = variant == "turbo" and IMAGE_COMFY_WORKFLOW is not None
        unets = _model_choices("UNETLoader", "unet_name")
        encoders = _model_choices("CLIPLoader", "clip_name")
        vaes = _model_choices("VAELoader", "vae_name")
        models = {}
        default_model = template.model
        default_encoder = template.encoder
        qwen_vae = "VAELoader" in template.nodes and template.inputs("VAELoader")["vae_name"] in vaes
        if not custom:
            if default_model not in unets:
                compatible = [name for name in unets if re.search(r"qwen.?image.?2[._]?1|qw21|noctq", name, re.I)]
                if variant == "standard":
                    default_model = next((name for name in compatible if "turbo" not in name.lower()), None)
                else:
                    default_model = next((name for name in compatible if "turbo" in name.lower()), next(iter(compatible), None))
            if default_encoder not in encoders:
                default_encoder = next((name for name in encoders if re.search(r"qwen.?3.?vl.*8b", name, re.I)), None)
        has_weights = bool(unets) if variant == "standard" else bool(default_model)
        if custom or (
            has_weights and default_encoder and qwen_vae
            and _comfy_get_json("/object_info/AUSBOSS_NODES_Resolution", timeout=2.0)
        ):
            if default_model:
                models[default_model] = "workflow"
            models.update(dict.fromkeys(unets, "workflow"))
        else:
            default_model = None
            default_encoder = None
        try:
            for name in _model_choices("CheckpointLoaderSimple", "ckpt_name"):
                models.setdefault(name, "checkpoint")
        except (OSError, ValueError):
            if not models:
                raise
        if not models:
            unet, clip = IMAGE_PRESETS["nvfp4"]
            if unet in unets and clip in encoders and "flux2-vae.safetensors" in vaes:
                models["nvfp4"] = "flux"
        if variant == "turbo" and not default_model:
            default_model = next(iter(models), None)
        catalog = ImageCatalog(models, encoders if default_encoder else [], default_encoder, default_model)
        _catalog_cache[variant] = (time.monotonic() + 30.0, catalog)
        return catalog


def _build_checkpoint_workflow(model: str, prompt: str, steps: int,
                               seed: int, width: int, height: int, batch: int, cfg: float,
                               prefix: str) -> dict:
    return {
        "1": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": model}},
        "2": {"class_type": "CLIPTextEncode", "inputs": {"text": prompt, "clip": ["1", 1]}},
        "3": {"class_type": "CLIPTextEncode", "inputs": {"text": "", "clip": ["1", 1]}},
        "4": {"class_type": "EmptyLatentImage", "inputs": {"width": width, "height": height, "batch_size": batch}},
        "5": {"class_type": "KSampler", "inputs": {"seed": seed, "steps": steps, "cfg": cfg,
              "sampler_name": "euler", "scheduler": "normal", "denoise": 1.0, "model": ["1", 0],
              "positive": ["2", 0], "negative": ["3", 0], "latent_image": ["4", 0]}},
        "6": {"class_type": "VAEDecode", "inputs": {"samples": ["5", 0], "vae": ["1", 2]}},
        "7": {"class_type": "SaveImage", "inputs": {"images": ["6", 0], "filename_prefix": prefix}},
    }


def model_catalog(variant: str) -> ImageCatalog:
    if not IMAGE_EXTERNAL:
        return ImageCatalog(dict.fromkeys(IMAGE_PRESETS, "flux"), [], None, next(iter(IMAGE_PRESETS), None))
    catalog = _external_catalog(variant)
    if not catalog.models:
        raise ImageRequestError(503, "No compatible ComfyUI models found. Add a checkpoint or configure IMAGE_COMFY_WORKFLOW.")
    return catalog


def status(variant: str = "turbo") -> dict:
    external = IMAGE_EXTERNAL
    catalog = ImageCatalog({}, [], None, None) if external else model_catalog(variant)
    runtime_error = None
    if external and IMAGE_ENABLED and variant == "turbo" and IMAGE_COMFY_WORKFLOW:
        try:
            template = _load_comfy_workflow()
            catalog = ImageCatalog({template.model: "workflow"}, [], None, template.model)
        except ImageRequestError as e:
            runtime_error = e.message
    comfy_up = _image_server_up(timeout=0.5) if IMAGE_ENABLED else False
    if IMAGE_ENABLED:
        if external and comfy_up and not runtime_error:
            try:
                catalog = model_catalog(variant)
            except (ImageRequestError, OSError, ValueError) as e:
                runtime_error = str(e)
        elif not external:
            runtime_error = _image_runtime_error()
    runtime_ready = IMAGE_ENABLED and runtime_error is None
    warm = bool(runtime_ready and comfy_up and STATE.get("image_warm"))
    error = runtime_error or ("" if external else STATE["image_error"])
    if external and IMAGE_ENABLED and not comfy_up and not error:
        error = f"ComfyUI is unavailable at {IMAGE_COMFY_URL}"
    return {
        **catalog.options(variant),
        "up": (runtime_ready and comfy_up and bool(catalog.models)) if external else warm,
        "enabled": IMAGE_ENABLED,
        "external": external,
        "warm": warm,
        "runtime_ready": runtime_ready,
        "runtime_root": str(IMAGE_RUNTIME_ROOT),
        "output_dir": str(IMAGE_OUTPUT_DIR),
        "comfy_up": comfy_up,
        "max_references": IMAGE_MAX_REFERENCES,
        "max_width": IMAGE_MAX_WIDTH,
        "max_height": IMAGE_MAX_HEIGHT,
        "max_batch": IMAGE_MAX_BATCH,
        "max_steps": IMAGE_MAX_STEPS,
        "error": error,
    }


def _ensure_image_server() -> None:
    if not IMAGE_ENABLED:
        raise ImageRequestError(503, "image generation disabled")
    if IMAGE_EXTERNAL:
        if not _image_server_up():
            raise ImageRequestError(503, f"ComfyUI is unavailable at {IMAGE_COMFY_URL}")
        return
    runtime_error = _image_runtime_error()
    if runtime_error:
        raise ImageRequestError(503, runtime_error)
    IMAGE_OUTPUT_DIR.mkdir(parents=True, exist_ok=True)
    IMAGE_HF_HOME.mkdir(parents=True, exist_ok=True)
    IMAGE_COMFY_LOG.parent.mkdir(parents=True, exist_ok=True)

    proc = STATE.get("image_process")
    if proc is not None and proc.poll() is not None:
        STATE["image_process"] = None

    if _image_server_up():
        if STATE.get("image_process") is None:
            raise ImageRequestError(503, f"Another ComfyUI is running at {IMAGE_COMFY_URL}. Configure IMAGE_COMFY_URL to use it.")
        return

    env = dict(os.environ)
    env.setdefault("HF_HOME", str(IMAGE_HF_HOME))
    env.setdefault("HF_HUB_CACHE", str(IMAGE_HF_HOME / "hub"))
    flags = 0
    if os.name == "nt":
        flags |= getattr(subprocess, "CREATE_NO_WINDOW", 0)

    print(f"[sidecar] starting ComfyUI image server at {IMAGE_COMFY_URL}", flush=True)
    with open(IMAGE_COMFY_LOG, "ab", buffering=0) as log:
        proc = subprocess.Popen(
            [str(IMAGE_PYTHON), "main.py", "--port", str(IMAGE_COMFY_PORT), "--listen", IMAGE_COMFY_HOST, "--fast"],
            cwd=str(IMAGE_COMFY_DIR),
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=log,
            env=env,
            creationflags=flags,
        )
    STATE["image_process"] = proc

    deadline = time.time() + IMAGE_TIMEOUT_SECONDS
    while time.time() < deadline:
        if proc.poll() is not None:
            STATE["image_process"] = None
            raise ImageRequestError(503, f"ComfyUI exited during startup; see {IMAGE_COMFY_LOG}")
        if _image_server_up(timeout=3.0):
            print("[sidecar] ComfyUI image server ready", flush=True)
            return
        time.sleep(0.75)
    raise ImageRequestError(503, f"ComfyUI did not become ready within {IMAGE_TIMEOUT_SECONDS:.0f}s")


def _build_flux_workflow(prompt: str, steps: int, seed: int, width: int, height: int,
                         batch: int, cfg: float, model: str, prefix: str,
                         reference_names: list[str] | None = None) -> dict:
    unet, clip = IMAGE_PRESETS[model]
    graph = {
        "10": {"class_type": "UNETLoader", "inputs": {"unet_name": unet, "weight_dtype": "default"}},
        "11": {"class_type": "CLIPLoader", "inputs": {"clip_name": clip, "type": "flux2", "device": "default"}},
        "12": {"class_type": "VAELoader", "inputs": {"vae_name": "flux2-vae.safetensors"}},
        "13": {"class_type": "CLIPTextEncode", "inputs": {"text": prompt, "clip": ["11", 0]}},
        "14": {"class_type": "ConditioningZeroOut", "inputs": {"conditioning": ["13", 0]}},
        "15": {"class_type": "CFGGuider", "inputs": {"model": ["10", 0], "positive": ["13", 0], "negative": ["14", 0], "cfg": cfg}},
        "16": {"class_type": "KSamplerSelect", "inputs": {"sampler_name": "euler"}},
        "17": {"class_type": "Flux2Scheduler", "inputs": {"steps": steps, "width": width, "height": height}},
        "18": {"class_type": "EmptyFlux2LatentImage", "inputs": {"width": width, "height": height, "batch_size": batch}},
        "19": {"class_type": "RandomNoise", "inputs": {"noise_seed": seed}},
        "20": {"class_type": "SamplerCustomAdvanced", "inputs": {"noise": ["19", 0], "guider": ["15", 0], "sampler": ["16", 0], "sigmas": ["17", 0], "latent_image": ["18", 0]}},
        "21": {"class_type": "VAEDecode", "inputs": {"samples": ["20", 0], "vae": ["12", 0]}},
        "22": {"class_type": "SaveImage", "inputs": {"images": ["21", 0], "filename_prefix": prefix}},
    }
    positive, negative = ["13", 0], ["14", 0]
    for index, name in enumerate(reference_names or [], 1):
        load, encoded = f"ref_load_{index}", f"ref_latent_{index}"
        graph[load] = {"class_type": "LoadImage", "inputs": {"image": name}}
        graph[encoded] = {"class_type": "VAEEncode", "inputs": {"pixels": [load, 0], "vae": ["12", 0]}}
        for side, source in (("pos", positive), ("neg", negative)):
            node = f"ref_{side}_{index}"
            graph[node] = {"class_type": "ReferenceLatent", "inputs": {"conditioning": source, "latent": [encoded, 0]}}
            if side == "pos":
                positive = [node, 0]
            else:
                negative = [node, 0]
    graph["15"]["inputs"]["positive"] = positive
    graph["15"]["inputs"]["negative"] = negative
    return graph


def _prepare_reference(blob: bytes, *, standard_edit_source: bool = False) -> bytes:
    """A reference becomes an opaque PNG small enough to encode cheaply."""
    try:
        from PIL import Image
    except ImportError:
        return blob
    try:
        image = Image.open(io.BytesIO(blob))
        image.load()
    except Exception as e:
        raise ImageRequestError(400, f"unreadable reference image: {e}") from e
    if image.mode in ("RGBA", "LA", "PA") or "transparency" in image.info:
        rgba = image.convert("RGBA")
        flat = Image.new("RGBA", rgba.size, (255, 255, 255, 255))
        flat.alpha_composite(rgba)
        image = flat
    image = image.convert("RGB")
    pixels = image.width * image.height
    max_pixels = IMAGE_STANDARD_EDIT_MAX_PIXELS if standard_edit_source else IMAGE_REFERENCE_MAX_PIXELS
    if pixels > max_pixels:
        ratio = (max_pixels / pixels) ** 0.5
        multiple = 1 if standard_edit_source else 16
        image = image.resize(
            tuple(max(multiple, int(side * ratio) // multiple * multiple) for side in image.size),
            Image.LANCZOS,
        )
    out = io.BytesIO()
    image.save(out, format="PNG")
    return out.getvalue()


def _reference_blobs(raw) -> list[bytes]:
    if len(raw or []) > IMAGE_MAX_REFERENCES:
        raise ImageRequestError(400, f"at most {IMAGE_MAX_REFERENCES} reference images are supported")
    blobs = []
    for item in raw or []:
        try:
            blob = base64.b64decode(item, validate=True)
        except (ValueError, TypeError) as e:
            raise ImageRequestError(400, f"reference image is not valid base64: {e}") from e
        if not blob:
            raise ImageRequestError(400, "empty reference image")
        if len(blob) > IMAGE_REFERENCE_MAX_BYTES:
            raise ImageRequestError(413, "reference image is too large")
        blobs.append(blob)
    return blobs


def _comfy_upload(blob: bytes, name: str, subfolder: str = "gmlab") -> str:
    boundary = uuid.uuid4().hex
    parts = [
        f'--{boundary}\r\nContent-Disposition: form-data; name="{key}"\r\n\r\n{value}\r\n'.encode()
        for key, value in (("overwrite", "true"), ("type", "input"), ("subfolder", subfolder))
    ]
    parts.append(
        f'--{boundary}\r\nContent-Disposition: form-data; name="image"; filename="{name}"\r\n'
        f"Content-Type: image/png\r\n\r\n".encode() + blob + b"\r\n"
    )
    parts.append(f"--{boundary}--\r\n".encode())
    req = urllib.request.Request(
        f"{IMAGE_COMFY_URL}/upload/image",
        data=b"".join(parts),
        headers={"Content-Type": f"multipart/form-data; boundary={boundary}"},
    )
    try:
        with urllib.request.urlopen(req, timeout=120) as resp:
            result = json.loads(resp.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        raise ImageRequestError(e.code, e.read().decode("utf-8", errors="replace")[:2000]) from e
    except OSError as e:
        raise ImageRequestError(503, f"ComfyUI upload failed at {IMAGE_COMFY_URL}: {e}") from e
    stored = result.get("name") or name
    return f"{result['subfolder']}/{stored}" if result.get("subfolder") else stored


def _upload_references(blobs: list[bytes], *, standard_edit: bool = False, report_prepared=None) -> list[str]:
    names = []
    capture = []
    try:
        for blob in blobs:
            prepared = _prepare_reference(blob, standard_edit_source=standard_edit and not names)
            digest = hashlib.sha1(prepared).hexdigest()[:16]
            names.append(_comfy_upload(prepared, f"gmlab_ref_{digest}.png"))
            if report_prepared is not None:
                capture.append(None if prepared == blob else base64.b64encode(prepared).decode("ascii"))
    finally:
        if capture and (any(item is not None for item in capture) or len(capture) != len(blobs)):
            report_prepared(capture)
    return names


def _comfy_post(path: str, payload: dict, timeout: float | None = None) -> dict:
    data = json.dumps(payload).encode("utf-8")
    req = urllib.request.Request(
        f"{IMAGE_COMFY_URL}{path}",
        data=data,
        headers={"Content-Type": "application/json"},
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout or IMAGE_TIMEOUT_SECONDS) as resp:
            return json.loads(resp.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        detail = e.read().decode("utf-8", errors="replace")
        raise ImageRequestError(e.code, detail[:2000])
    except OSError as e:
        raise ImageRequestError(503, f"ComfyUI request failed at {IMAGE_COMFY_URL}: {e}") from e


def _comfy_get_json(path: str, timeout: float | None = None) -> dict:
    with urllib.request.urlopen(f"{IMAGE_COMFY_URL}{path}", timeout=timeout or IMAGE_TIMEOUT_SECONDS) as resp:
        return json.loads(resp.read().decode("utf-8"))


def _submit_image_workflow(graph: dict, progress=None) -> tuple[float, str, list[tuple[str, str, str]], dict]:
    response = _comfy_post("/prompt", {"prompt": graph})
    prompt_id = response.get("prompt_id")
    if not prompt_id:
        raise ImageRequestError(502, f"ComfyUI did not return prompt_id: {response}")
    t0 = time.monotonic()
    if progress:
        progress("comfy_queue")
    next_queue_check = 0.0
    running = False
    deadline = t0 + IMAGE_TIMEOUT_SECONDS
    while time.monotonic() < deadline:
        history = _comfy_get_json(f"/history/{prompt_id}", timeout=10)
        if prompt_id in history:
            item = history[prompt_id]
            status = item.get("status", {})
            images = [
                (img["filename"], img.get("subfolder", ""), img.get("type", "output"))
                for output in item.get("outputs", {}).values()
                for img in output.get("images", [])
                if img.get("filename")
            ]
            return time.monotonic() - t0, status.get("status_str", ""), images, item
        if progress and not running and time.monotonic() >= next_queue_check:
            next_queue_check = time.monotonic() + 0.75
            try:
                queue = _comfy_get_json("/queue", timeout=1.0)
                running = isinstance(queue, dict) and any(
                    isinstance(row, list) and len(row) > 1 and row[1] == prompt_id
                    for row in queue.get("queue_running") or []
                )
            except (OSError, ValueError):
                pass
            if running:
                progress("rendering")
        time.sleep(0.1)
    raise ImageRequestError(504, f"image generation timed out after {IMAGE_TIMEOUT_SECONDS:.0f}s")


def _delete_comfy_outputs(images: list[tuple[str, str, str]]) -> None:
    output_root = (IMAGE_COMFY_DIR / "output").resolve()
    for filename, subfolder, typ in images:
        if typ != "output":
            continue
        path = (output_root / subfolder / filename).resolve()
        try:
            path.relative_to(output_root)
        except ValueError:
            continue
        try:
            path.unlink(missing_ok=True)
        except Exception:
            pass


def _warmup_image_model(model: str | None = None) -> dict:
    model = (model or IMAGE_WARMUP_MODEL or "nvfp4").strip().lower()
    if model not in IMAGE_PRESETS:
        raise ImageRequestError(400, f"unknown image warmup model: {model}")
    if STATE.get("image_warm") and _image_server_up():
        return {"ok": True, "warm": True, "model": model, "skipped": True, "image": status()}

    try:
        STATE["image_warm"] = False
        STATE["image_error"] = ""
        _ensure_image_server()
        steps = _clamp_int(IMAGE_WARMUP_STEPS, 1, 1, IMAGE_MAX_STEPS, "warmup steps")
        width = _clamp_int(IMAGE_WARMUP_WIDTH, 1024, 64, IMAGE_MAX_WIDTH, "warmup width")
        height = _clamp_int(IMAGE_WARMUP_HEIGHT, 1024, 64, IMAGE_MAX_HEIGHT, "warmup height")
        seed = 1
        prefix = f"gmlab_warmup_{uuid.uuid4().hex}"
        graph = _build_flux_workflow(
            "warmup, simple neutral test image",
            steps,
            seed,
            width,
            height,
            1,
            1.0,
            model,
            prefix,
        )
        elapsed, job_status, images, full = _submit_image_workflow(graph)
        if job_status != "success" or not images:
            detail = full.get("status", {}) if isinstance(full, dict) else full
            raise ImageRequestError(502, f"ComfyUI image warmup failed: {detail}")
        _delete_comfy_outputs(images)
        STATE["image_warm"] = True
        STATE["image_error"] = ""
        print(
            f"[sidecar] image model warm ({model}, {width}x{height}, steps={steps}, {elapsed:.1f}s)",
            flush=True,
        )
        return {
            "ok": True,
            "warm": True,
            "model": model,
            "steps": steps,
            "width": width,
            "height": height,
            "elapsed_seconds": elapsed,
            "image": status(),
        }
    except Exception as e:
        STATE["image_warm"] = False
        STATE["image_error"] = str(e)
        raise


def _fetch_image_blob(filename: str, subfolder: str, typ: str) -> bytes:
    query = urllib.parse.urlencode({"filename": filename, "subfolder": subfolder, "type": typ})
    with urllib.request.urlopen(f"{IMAGE_COMFY_URL}/view?{query}", timeout=IMAGE_TIMEOUT_SECONDS) as resp:
        return resp.read()


def _clamp_int(value: int | None, default: int, min_value: int, max_value: int, label: str) -> int:
    if value is None:
        return default
    if value < min_value or value > max_value:
        raise ImageRequestError(400, f"{label} must be between {min_value} and {max_value}")
    return value


def start(variant: str = "turbo") -> dict:
    if IMAGE_EXTERNAL:
        info = status(variant)
        if not info["up"]:
            raise ImageRequestError(503, info["error"] or "image generation disabled")
        return {"ok": True, "warm": info["warm"], "model": info["default_model"], "image": info}
    with _image_lock:
        return _warmup_image_model()


def generate(req, progress=None, report_prepared=None) -> dict:
    if not IMAGE_ENABLED:
        raise ImageRequestError(503, "image generation disabled")
    prompt = (req.prompt or "").strip()
    if not prompt:
        raise ImageRequestError(400, "empty prompt")

    external = IMAGE_EXTERNAL
    template = None
    text_encoder = None
    auto_prompt = bool(getattr(req, "auto_prompt", False))
    variant = getattr(req, "workflow", "turbo")
    if progress:
        progress("models")
    if external:
        _ensure_image_server()
        try:
            catalog = _external_catalog(variant)
            models = catalog.models
        except (OSError, ValueError) as e:
            raise ImageRequestError(503, f"Could not read models from ComfyUI: {e}") from e
        if not models:
            raise ImageRequestError(503, "No compatible ComfyUI models found. Add a checkpoint or configure IMAGE_COMFY_WORKFLOW.")
        requested = (req.model or "").strip().casefold()
        model = next((name for name in models if requested in {name.casefold(), Path(name).stem.casefold()}), None)
        if model is None and requested:
            raise ImageRequestError(400, f"ComfyUI model is not available: {req.model}")
        model = model or catalog.default_model
        if not model:
            raise ImageRequestError(400, "Standard needs Qwen-Image 2.1 weights. Select a diffusion model or switch to Turbo.")
        workflow = models[model]
        if workflow == "workflow":
            template = _load_comfy_workflow(variant)
            text_encoder = (getattr(req, "text_encoder", None) or "").strip() or catalog.default_encoder
            if text_encoder and text_encoder != catalog.default_encoder and text_encoder not in catalog.text_encoders:
                raise ImageRequestError(400, f"ComfyUI text encoder is not available: {text_encoder}")
    else:
        model = (req.model or "nvfp4").strip().lower()
        if model not in IMAGE_PRESETS:
            raise ImageRequestError(400, f"unknown image model: {model}")
        workflow = "flux"

    default_steps = template.default_steps if template else (4 if workflow == "flux" else 30)
    steps = _clamp_int(req.steps, min(default_steps, IMAGE_MAX_STEPS), 1, IMAGE_MAX_STEPS, "steps")
    width = _clamp_int(req.width, 1024, 64, IMAGE_MAX_WIDTH, "width")
    height = _clamp_int(req.height, 1024, 64, IMAGE_MAX_HEIGHT, "height")
    batch_raw = req.batch if req.batch is not None else req.batch_size
    batch = _clamp_int(batch_raw, 1, 1, IMAGE_MAX_BATCH, "batch")
    default_cfg = 7.0 if workflow == "checkpoint" else 1.0
    cfg = default_cfg if req.cfg is None else float(req.cfg)
    if not 0.0 < cfg <= 20.0:
        raise ImageRequestError(400, "cfg must be > 0 and <= 20")
    seed = int(req.seed) if req.seed is not None else random.randint(0, 2**31 - 1)

    run_id = uuid.uuid4().hex
    if getattr(req, "require_references", False) and (workflow == "checkpoint" or not req.references):
        raise ImageRequestError(400, "this picture requires an image model that can use the character reference")
    references = _reference_blobs(getattr(req, "references", None)) if workflow in ("workflow", "flux") else []
    edit_picture = getattr(req, "edit_picture", None)
    if edit_picture is None:
        edit_picture = bool(references)
    if template and edit_picture and not references:
        raise ImageRequestError(400, "Edit picture needs a source image")
    if template and references and "VAELoader" not in template.nodes and "vae" not in template.inputs("TextEncodeQwenImage21"):
        raise ImageRequestError(400, "the selected workflow needs a VAE for reference images")

    if progress:
        progress("worker_queue")
    with _image_lock:
        if progress:
            progress("references" if references else "workflow")
        if not external:
            _ensure_image_server()
        reference_names = _upload_references(
            references, standard_edit=bool(template and template.standard and edit_picture),
            report_prepared=report_prepared,
        )
        if progress and references:
            progress("workflow")
        if template:
            graph = template.build(prompt=prompt, model=model, text_encoder=text_encoder,
                                   auto_prompt=auto_prompt, edit_picture=edit_picture, references=reference_names, steps=steps,
                                   seed=seed, width=width, height=height, batch=batch, cfg=cfg, run_id=run_id,
                                   use_requested_size=getattr(req, "use_requested_size", False))
        elif workflow == "checkpoint":
            graph = _build_checkpoint_workflow(model, prompt, steps, seed, width, height, batch, cfg, f"gmlab_{run_id}")
        else:
            graph = _build_flux_workflow(prompt, steps, seed, width, height, batch, cfg, model, f"gmlab_{run_id}", reference_names)
        if progress:
            progress("comfy_submit")
        elapsed, job_status, images, full = _submit_image_workflow(graph, progress)
        if job_status != "success" or not images:
            detail = full.get("status", {}) if isinstance(full, dict) else full
            raise ImageRequestError(502, f"ComfyUI generation failed: {detail}")

        if progress:
            progress("save_file")
        run_dir = IMAGE_OUTPUT_DIR / run_id
        run_dir.mkdir(parents=True, exist_ok=False)
        out = []
        for index, (filename, subfolder, typ) in enumerate(images):
            blob = _fetch_image_blob(filename, subfolder, typ)
            if index == 0 and blob.startswith(b"\x89PNG\r\n\x1a\n") and len(blob) >= 24:
                width = int.from_bytes(blob[16:20], "big")
                height = int.from_bytes(blob[20:24], "big")
            out_name = f"image_{index}.png"
            out_path = run_dir / out_name
            out_path.write_bytes(blob)
            out.append({
                "filename": out_name,
                "url": f"/image-files/{run_id}/{out_name}",
                "bytes": len(blob),
            })
        if not external:
            _delete_comfy_outputs(images)
        STATE["image_warm"] = True
        STATE["image_error"] = ""

    result = {
        "ok": True,
        "run_id": run_id,
        "seed": seed,
        "model": model,
        "workflow": variant if template else workflow,
        "steps": steps,
        "width": width,
        "height": height,
        "batch": batch,
        "cfg": cfg,
        "text_encoder": text_encoder,
        "auto_prompt": bool(template and auto_prompt),
        "edit_picture": bool(template and edit_picture),
        "references_used": len(reference_names),
        "elapsed_seconds": elapsed,
        "images": out,
    }
    if progress:
        timings = {}
        for event in full.get("status", {}).get("messages") or []:
            if isinstance(event, (list, tuple)) and len(event) == 2 and isinstance(event[1], dict):
                name, detail = event
                if name in ("execution_start", "execution_success"):
                    timings[name] = detail.get("timestamp")
        start, end = timings.get("execution_start"), timings.get("execution_success")
        if isinstance(start, int) and isinstance(end, int) and end >= start:
            result["comfy_execution_ms"] = end - start
    return result


def shutdown() -> None:
    proc = STATE.get("image_process")
    if proc is None:
        return
    if proc.poll() is None:
        try:
            proc.terminate()
            proc.wait(timeout=10)
        except Exception:
            try:
                proc.kill()
            except Exception:
                pass
    STATE["image_process"] = None


def generated_image_path(run_id: str, filename: str) -> Path:
    if not re.fullmatch(r"[A-Za-z0-9_-]{1,80}", run_id or ""):
        raise ImageRequestError(400, "invalid run_id")
    if not re.fullmatch(r"[A-Za-z0-9_.-]{1,120}", filename or ""):
        raise ImageRequestError(400, "invalid filename")
    root = IMAGE_OUTPUT_DIR.resolve()
    path = (root / run_id / filename).resolve()
    try:
        path.relative_to(root)
    except ValueError:
        raise ImageRequestError(400, "invalid image path")
    if not path.is_file():
        raise ImageRequestError(404, "image not found")
    return path


if __name__ == "__main__":
    import argparse

    parser = argparse.ArgumentParser()
    parser.add_argument("--catalog", choices=("turbo", "standard"), required=True)
    args = parser.parse_args()
    try:
        print(json.dumps(model_catalog(args.catalog).options(args.catalog)))
    except (ImageRequestError, OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")
