import base64
import hashlib
import io
import json
import os
import random
import re
import shutil
import subprocess
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from dataclasses import dataclass
from pathlib import Path

if __package__:
    from .comfy_catalog import ImageCatalog, external_catalog
    from .comfy_workflow import build_scene_workflow, build_workflow, is_p_image
else:
    from comfy_catalog import ImageCatalog, external_catalog
    from comfy_workflow import build_scene_workflow, build_workflow, is_p_image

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
IMAGE_TIMEOUT_SECONDS = float(os.environ.get("IMAGE_TIMEOUT_SECONDS", "300") or "300")
IMAGE_MAX_WIDTH = int(os.environ.get("IMAGE_MAX_WIDTH", "2048") or "2048")
IMAGE_MAX_HEIGHT = int(os.environ.get("IMAGE_MAX_HEIGHT", "2048") or "2048")
IMAGE_MAX_BATCH = int(os.environ.get("IMAGE_MAX_BATCH", "4") or "4")
IMAGE_MAX_STEPS = int(os.environ.get("IMAGE_MAX_STEPS", "50") or "50")
IMAGE_MAX_REFERENCES = max(0, min(8, int(os.environ.get("IMAGE_MAX_REFERENCES") or 8)))
IMAGE_REFERENCE_MAX_BYTES = int(os.environ.get("IMAGE_REFERENCE_MAX_BYTES", str(64 * 1024 * 1024)) or "0")
IMAGE_REFERENCE_MAX_PIXELS = int(os.environ.get("IMAGE_REFERENCE_MAX_PIXELS", "1100000") or "1100000")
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
    "warm_url": None,
    "image_error": "",
}
_image_lock = threading.Lock()
_catalog_lock = threading.Lock()


@dataclass(frozen=True)
class Endpoint:
    url: str
    managed: bool

    @property
    def port(self):
        parsed = urllib.parse.urlsplit(self.url)
        return parsed.port or (443 if parsed.scheme == "https" else 80)


def _endpoint(port=None) -> Endpoint:
    managed_install = not _configured_url and IMAGE_PYTHON.is_file() and (IMAGE_COMFY_DIR / "main.py").is_file()
    default_port = IMAGE_COMFY_PORT if managed_install or os.environ.get("IMAGE_COMFY_PORT") else 8189
    base = _configured_url or f"http://{IMAGE_COMFY_HOST}:{default_port}"
    url = urllib.parse.urlsplit(base.rstrip("/"))
    selected = port if port is not None else url.port
    if selected is not None and not 1 <= selected <= 65535:
        raise ImageRequestError(400, "ComfyUI port must be between 1 and 65535")
    if port is not None:
        host = url.netloc.rsplit("@", 1)[-1]
        host = host[:host.index("]") + 1] if host.startswith("[") else host.split(":")[0]
        credential, separator, _ = url.netloc.rpartition("@")
        url = url._replace(netloc=f"{credential}{separator}{host}:{port}")
    return Endpoint(url.geturl(), managed_install and selected == IMAGE_COMFY_PORT)


_catalog_cache: dict[tuple, tuple[float, ImageCatalog]] = {}


class ImageRequestError(RuntimeError):
    def __init__(self, status_code: int, message: str):
        super().__init__(message)
        self.status_code = status_code
        self.message = message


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


def _image_server_up(url: str, timeout: float = 2.0) -> bool:
    try:
        stats = _comfy_get_json(url, "/system_stats", timeout=timeout)
        return isinstance(stats, dict) and "system" in stats and "devices" in stats
    except (OSError, ValueError):
        return False


def _model_choices(url: str, node_type: str, input_name: str) -> list[str]:
    info = _comfy_get_json(url, f"/object_info/{node_type}", timeout=2.0)
    choices = info.get(node_type, {}).get("input", {}).get("required", {}).get(input_name, [])
    if not choices:
        return []
    options = choices[0]
    if options == "COMBO" and len(choices) > 1:
        options = choices[1].get("options", [])
    if not isinstance(options, list):
        return []
    return [name for name in options if isinstance(name, str) and name]


def model_catalog(family, endpoint, *, refresh=False):
    if family not in ("h3", "qwen21"):
        raise ImageRequestError(400, f"unknown image model family: {family}")
    if endpoint.managed:
        return ImageCatalog("managed", list(IMAGE_PRESETS), [], [], [], {}, "nvfp4", 4, min(6, IMAGE_MAX_REFERENCES))
    key = (endpoint.url, family)
    with _catalog_lock:
        cached = _catalog_cache.get(key)
        if not refresh and cached and time.monotonic() < cached[0]:
            return cached[1]
    try:
        catalog = external_catalog(family, lambda node, key: _model_choices(endpoint.url, node, key), IMAGE_MAX_REFERENCES)
    except (OSError, ValueError) as error:
        raise ImageRequestError(503, f"Could not read models from ComfyUI at {endpoint.url}: {error}") from error
    with _catalog_lock:
        now = time.monotonic()
        for expired in [key for key, (until, _) in _catalog_cache.items() if until <= now]:
            del _catalog_cache[expired]
        _catalog_cache[key] = (now + 30.0, catalog)
    return catalog


def status(family="h3", port=None):
    endpoint = _endpoint(port)
    catalog = ImageCatalog(family, [], [], [], [], {}, None, 25 if family == "qwen21" else 6,
                           min(6 if family == "qwen21" else 8, IMAGE_MAX_REFERENCES))
    comfy_up = IMAGE_ENABLED and _image_server_up(endpoint.url, timeout=0.5)
    error = ""
    if IMAGE_ENABLED and (comfy_up or endpoint.managed):
        try:
            catalog = model_catalog(family, endpoint)
            if endpoint.managed:
                error = _image_runtime_error() or STATE["image_error"]
            elif not any(pair["text_encoder"] and pair["vae"] for pair in catalog.model_defaults.values()):
                error = f"ComfyUI has no complete {family} model, text encoder and VAE selection"
        except ImageRequestError as failure:
            error = failure.message
    elif IMAGE_ENABLED:
        error = f"ComfyUI is unavailable at {endpoint.url}"
    warm = bool(comfy_up and STATE.get("warm_url") == endpoint.url)
    return {
        **catalog.options(),
        "up": bool(comfy_up and not error and (warm or not endpoint.managed)),
        "enabled": IMAGE_ENABLED,
        "external": not endpoint.managed,
        "warm": warm,
        "runtime_ready": IMAGE_ENABLED and not error,
        "runtime_root": str(IMAGE_RUNTIME_ROOT),
        "output_dir": str(IMAGE_OUTPUT_DIR),
        "comfy_url": endpoint.url,
        "comfy_port": endpoint.port,
        "comfy_up": comfy_up,
        "max_width": IMAGE_MAX_WIDTH,
        "max_height": IMAGE_MAX_HEIGHT,
        "max_batch": IMAGE_MAX_BATCH,
        "max_steps": IMAGE_MAX_STEPS,
        "error": error,
    }


def _ensure_image_server(endpoint) -> None:
    if not IMAGE_ENABLED:
        raise ImageRequestError(503, "image generation disabled")
    if not endpoint.managed:
        if not _image_server_up(endpoint.url):
            raise ImageRequestError(503, f"ComfyUI is unavailable at {endpoint.url}")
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

    if _image_server_up(endpoint.url):
        if STATE.get("image_process") is None:
            raise ImageRequestError(503, f"Another ComfyUI is running at {endpoint.url}. Configure IMAGE_COMFY_URL to use it.")
        return

    env = dict(os.environ)
    env.setdefault("HF_HOME", str(IMAGE_HF_HOME))
    env.setdefault("HF_HUB_CACHE", str(IMAGE_HF_HOME / "hub"))
    flags = 0
    if os.name == "nt":
        flags |= getattr(subprocess, "CREATE_NO_WINDOW", 0)

    print(f"[sidecar] starting ComfyUI image server at {endpoint.url}", flush=True)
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
        if _image_server_up(endpoint.url, timeout=3.0):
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


def _prepare_reference(blob: bytes) -> bytes:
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
    max_pixels = IMAGE_REFERENCE_MAX_PIXELS
    if pixels > max_pixels:
        ratio = (max_pixels / pixels) ** 0.5
        multiple = 16
        image = image.resize(
            tuple(max(multiple, int(side * ratio) // multiple * multiple) for side in image.size),
            Image.LANCZOS,
        )
    out = io.BytesIO()
    image.save(out, format="PNG")
    return out.getvalue()


def _reference_blobs(raw, limit) -> list[bytes]:
    if len(raw or []) > limit:
        raise ImageRequestError(400, f"at most {limit} reference images are supported")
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


def _comfy_upload(url: str, blob: bytes, name: str, subfolder: str = "gmlab") -> str:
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
        f"{url}/upload/image",
        data=b"".join(parts),
        headers={"Content-Type": f"multipart/form-data; boundary={boundary}"},
    )
    try:
        with urllib.request.urlopen(req, timeout=120) as resp:
            result = json.loads(resp.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        raise ImageRequestError(e.code, e.read().decode("utf-8", errors="replace")[:2000]) from e
    except OSError as e:
        raise ImageRequestError(503, f"ComfyUI upload failed at {url}: {e}") from e
    stored = result.get("name") or name
    return f"{result['subfolder']}/{stored}" if result.get("subfolder") else stored


def _upload_references(url, blobs: list[bytes], *, report_prepared=None) -> list[str]:
    names = []
    capture = []
    try:
        for blob in blobs:
            prepared = _prepare_reference(blob)
            digest = hashlib.sha1(prepared).hexdigest()[:16]
            names.append(_comfy_upload(url, prepared, f"gmlab_ref_{digest}.png"))
            if report_prepared is not None:
                capture.append(None if prepared == blob else base64.b64encode(prepared).decode("ascii"))
    finally:
        if capture and (any(item is not None for item in capture) or len(capture) != len(blobs)):
            report_prepared(capture)
    return names


def _comfy_post(url: str, path: str, payload: dict, timeout: float | None = None) -> dict:
    data = json.dumps(payload).encode("utf-8")
    req = urllib.request.Request(
        f"{url}{path}",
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
        raise ImageRequestError(503, f"ComfyUI request failed at {url}: {e}") from e


def _comfy_get_json(url: str, path: str, timeout: float | None = None) -> dict:
    with urllib.request.urlopen(f"{url}{path}", timeout=timeout or IMAGE_TIMEOUT_SECONDS) as resp:
        return json.loads(resp.read().decode("utf-8"))


def _submit_image_workflow(url: str, graph: dict, progress=None) -> tuple[float, str, list[tuple[str, str, str]], dict]:
    response = _comfy_post(url, "/prompt", {"prompt": graph})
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
        history = _comfy_get_json(url, f"/history/{prompt_id}", timeout=10)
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
                queue = _comfy_get_json(url, "/queue", timeout=1.0)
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


def _warmup_image_model(endpoint, model: str | None = None) -> dict:
    model = (model or IMAGE_WARMUP_MODEL or "nvfp4").strip().lower()
    if model not in IMAGE_PRESETS:
        raise ImageRequestError(400, f"unknown image warmup model: {model}")
    if STATE.get("warm_url") == endpoint.url and _image_server_up(endpoint.url):
        return {"ok": True, "warm": True, "model": model, "skipped": True, "image": status()}

    try:
        STATE["warm_url"] = None
        STATE["image_error"] = ""
        _ensure_image_server(endpoint)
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
        elapsed, job_status, images, full = _submit_image_workflow(endpoint.url, graph)
        if job_status != "success" or not images:
            detail = full.get("status", {}) if isinstance(full, dict) else full
            raise ImageRequestError(502, f"ComfyUI image warmup failed: {detail}")
        _delete_comfy_outputs(images)
        STATE["warm_url"] = endpoint.url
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
        STATE["warm_url"] = None
        STATE["image_error"] = str(e)
        raise


def _fetch_image_blob(url: str, filename: str, subfolder: str, typ: str) -> bytes:
    query = urllib.parse.urlencode({"filename": filename, "subfolder": subfolder, "type": typ})
    with urllib.request.urlopen(f"{url}/view?{query}", timeout=IMAGE_TIMEOUT_SECONDS) as resp:
        return resp.read()


def _clamp_int(value: int | None, default: int, min_value: int, max_value: int, label: str) -> int:
    if value is None:
        return default
    if value < min_value or value > max_value:
        raise ImageRequestError(400, f"{label} must be between {min_value} and {max_value}")
    return value


def start(family="h3", port=None):
    endpoint = _endpoint(port)
    if endpoint.managed:
        with _image_lock:
            return _warmup_image_model(endpoint)
    info = status(family, port)
    if not info["up"]:
        raise ImageRequestError(503, info["error"] or "image generation disabled")
    return {"ok": True, "warm": info["warm"], "model": info["default_model"], "image": info}


def _selection(value, choices, default, label):
    requested = (value or "").strip()
    if not requested:
        if not default:
            raise ImageRequestError(503, f"No compatible {label} is available in ComfyUI")
        return default
    for name in choices:
        if requested.casefold() in (name.casefold(), Path(name).stem.casefold()):
            return name
    raise ImageRequestError(400, f"ComfyUI {label} is not available: {requested}")


def _output_image(blob, width, height, downscale, preserve_frame=False):
    from PIL import Image, ImageOps

    with Image.open(io.BytesIO(blob)) as source:
        if not downscale or source.size == (width, height) or (source.width <= width and source.height <= height):
            return blob, source.size
        if not preserve_frame and source.width >= width and source.height >= height:
            result = ImageOps.fit(source, (width, height), method=Image.Resampling.LANCZOS)
        else:
            result = source.copy()
            result.thumbnail((width, height), Image.Resampling.LANCZOS)
        out = io.BytesIO()
        result.save(out, format="PNG")
        return out.getvalue(), result.size


def _scene(req, prompt, progress, report_prepared):
    references = _reference_blobs(req.references, min(5, IMAGE_MAX_REFERENCES))
    if req.require_references and not references:
        raise ImageRequestError(400, "Scene references are missing")
    endpoint = Endpoint(f"http://127.0.0.1:{req.comfy_port or 8188}", False)
    name = "03 - Edit with multiple references" if references else "01 - Text to image"
    path = urllib.parse.quote(f"workflows/TaleShift/{name}.json", safe="")
    with _image_lock:
        _ensure_image_server(endpoint)
        seed = req.seed if req.seed is not None else random.randint(0, 2**31 - 1)
        try:
            template = _comfy_get_json(endpoint.url, "/api/userdata/" + path, timeout=10)
            if progress:
                progress("references" if references else "workflow")
            names = _upload_references(endpoint.url, references, report_prepared=report_prepared)
            graph = build_scene_workflow(template, prompt, names, seed)
        except (OSError, KeyError, TypeError, ValueError) as error:
            raise ImageRequestError(502, f"Cannot prepare TaleShift/{name}: {error}") from error
        sample = graph["sample"]["inputs"]
        return _render(req, endpoint, graph, progress, uuid.uuid4().hex, seed, len(names), {
            "family": "h3", "model": graph["model"]["inputs"]["unet_name"],
            "steps": sample["steps"], "batch": 1, "cfg": sample["cfg"], "workflow": name,
            "text_encoder": graph["clip"]["inputs"]["clip_name"], "vae": graph["vae"]["inputs"]["vae_name"],
            "edit_picture": bool(names),
        })


def generate(req, progress=None, report_prepared=None):
    if not IMAGE_ENABLED:
        raise ImageRequestError(503, "image generation disabled")
    prompt = (req.prompt or "").strip()
    if not prompt:
        raise ImageRequestError(400, "empty prompt")

    if getattr(req, "taleshift_scene", False):
        return _scene(req, prompt, progress, report_prepared)
    endpoint = _endpoint(req.comfy_port)
    if progress:
        progress("models")
    catalog = model_catalog(req.family, endpoint, refresh=True)
    model = _selection(req.model, catalog.models, catalog.default_model, "diffusion model")
    text_encoder = vae = lora = None
    if endpoint.managed:
        if req.text_encoder or req.vae or req.lora:
            raise ImageRequestError(400, "Managed Klein uses its installed text encoder and VAE and has no LoRA")
    else:
        defaults = catalog.model_defaults[model]
        text_encoder = _selection(req.text_encoder, defaults["text_encoders"], defaults["text_encoder"], "text encoder")
        vae = _selection(req.vae, defaults["vaes"], defaults["vae"], "VAE")
        if req.lora and req.lora.strip().casefold() != "none":
            lora = _selection(req.lora, catalog.loras, None, "LoRA")
    if not 0 <= req.lora_strength <= 1:
        raise ImageRequestError(400, "LoRA strength must be between 0 and 1")

    references = _reference_blobs(req.references, catalog.max_references)
    if (req.require_references or req.edit_picture) and not references:
        raise ImageRequestError(400, "this picture requires a source image")
    edit_picture = bool(references) if req.edit_picture is None else req.edit_picture
    if catalog.family == "h3":
        steps = 8 if is_p_image(model) else 6
    else:
        steps = _clamp_int(req.steps or None, min(catalog.default_steps, IMAGE_MAX_STEPS), 1, IMAGE_MAX_STEPS, "steps")
    megapixels = _clamp_int(req.megapixels, 16, 1, 16, "megapixels")
    width = _clamp_int(req.width, 1024, 64, IMAGE_MAX_WIDTH, "width")
    height = _clamp_int(req.height, 1024, 64, IMAGE_MAX_HEIGHT, "height")
    batch_raw = req.batch if req.batch is not None else req.batch_size
    batch = _clamp_int(batch_raw, 1, 1, IMAGE_MAX_BATCH, "batch")
    cfg = req.cfg if req.cfg is not None else (3.0 if catalog.family == "qwen21" and not references else 1.0)
    if not 0 < cfg <= 20:
        raise ImageRequestError(400, "cfg must be > 0 and <= 20")
    seed = int(req.seed) if req.seed is not None else random.randint(0, 2**31 - 1)
    run_id = uuid.uuid4().hex

    if progress:
        progress("worker_queue")
    with _image_lock:
        _ensure_image_server(endpoint)
        if progress:
            progress("references" if references else "workflow")
        reference_names = _upload_references(endpoint.url, references, report_prepared=report_prepared)
        if progress and references:
            progress("workflow")
        if endpoint.managed:
            graph = _build_flux_workflow(prompt, steps, seed, width, height, batch, cfg, model,
                                         f"gmlab_{run_id}", reference_names)
        else:
            graph = build_workflow(
                family=catalog.family, model=model, text_encoder=text_encoder, vae=vae, prompt=prompt,
                references=reference_names, steps=steps, megapixels=megapixels, seed=seed, width=width,
                height=height, batch=batch, cfg=cfg, lora=lora, lora_strength=req.lora_strength,
                lora_trigger=req.lora_trigger, run_id=run_id,
                use_requested_size=req.use_requested_size or not edit_picture,
            )
        return _render(req, endpoint, graph, progress, run_id, seed, len(reference_names), {
            "model": model, "family": catalog.family, "steps": steps, "batch": batch, "cfg": cfg,
            "text_encoder": text_encoder, "vae": vae, "lora": lora, "edit_picture": bool(edit_picture),
        }, width, height)


def _render(req, endpoint, graph, progress, run_id, seed, references_used, metadata, width=1024, height=1024):
    if progress:
        progress("comfy_submit")
    elapsed, job_status, images, full = _submit_image_workflow(endpoint.url, graph, progress)
    if job_status != "success" or not images:
        detail = full.get("status", {}) if isinstance(full, dict) else full
        raise ImageRequestError(502, f"ComfyUI generation failed: {detail}")
    if progress:
        progress("save_file")
    run_dir = IMAGE_OUTPUT_DIR / run_id
    run_dir.mkdir(parents=True, exist_ok=False)
    out = []
    try:
        for index, (filename, subfolder, typ) in enumerate(images):
            blob = _fetch_image_blob(endpoint.url, filename, subfolder, typ)
            blob, size = _output_image(blob, width, height, req.downscale_to_requested, req.preserve_frame)
            if index == 0:
                output_width, output_height = size
            out_name = f"image_{index}.png"
            (run_dir / out_name).write_bytes(blob)
            out.append({"filename": out_name, "url": f"/image-files/{run_id}/{out_name}", "bytes": len(blob)})
    except Exception:
        shutil.rmtree(run_dir)
        raise
    finally:
        if endpoint.managed:
            _delete_comfy_outputs(images)
    STATE["warm_url"] = endpoint.url
    STATE["image_error"] = ""

    result = {
        **metadata, "ok": True, "run_id": run_id, "seed": seed,
        "width": output_width, "height": output_height,
        "references_used": references_used, "elapsed_seconds": elapsed, "images": out,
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
    parser.add_argument("--catalog", choices=("h3", "qwen21"), required=True)
    parser.add_argument("--port", type=int)
    args = parser.parse_args()
    try:
        endpoint = _endpoint(args.port)
        info = model_catalog(args.catalog, endpoint).options()
        info.update(comfy_url=endpoint.url, comfy_port=endpoint.port, external=not endpoint.managed, max_steps=IMAGE_MAX_STEPS)
        print(json.dumps(info))
    except (ImageRequestError, OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")
