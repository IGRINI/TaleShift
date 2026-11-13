"""Background removal for generated character sprites.

A sprite is drawn full-body on a plain light background and cut out here so the
game can stand it on top of a location picture. The alpha matte comes from the
best local source available, in this order:

1. the ComfyUI server image generation already talks to, when it has the
   ComfyUI-RMBG `BiRefNetRMBG` node (the same BiRefNet models the artist tools use);
2. a BiRefNet-style ONNX model run through onnxruntime;
3. a flat-background heuristic, so the feature still works at lower quality.

The result is a transparent PNG trimmed to the figure, so the bottom edge of the
image is where the feet touch the ground.
"""

import io
import os
import threading
import time
import uuid
from collections import deque
from pathlib import Path

CUTOUT_ENABLED = os.environ.get("SPRITE_CUTOUT_ENABLED", "1") == "1"
_INFERENCE_HOME = Path(os.environ.get("GM_INFERENCE_HOME", "."))
CUTOUT_MODEL = Path(os.environ.get(
    "SPRITE_CUTOUT_MODEL",
    str(_INFERENCE_HOME / "models" / "cutout" / "birefnet_lite.onnx"),
))
CUTOUT_MAX_BYTES = int(os.environ.get("SPRITE_CUTOUT_MAX_BYTES", str(32 * 1024 * 1024)) or 0)
CUTOUT_MAX_SIDE = int(os.environ.get("SPRITE_CUTOUT_MAX_SIDE", "2048") or "2048")
CUTOUT_INPUT_SIZE = int(os.environ.get("SPRITE_CUTOUT_SIZE", "1024") or "1024")
CUTOUT_OUTPUT_INDEX = int(os.environ.get("SPRITE_CUTOUT_OUTPUT_INDEX", "0") or "0")
_MEAN = tuple(float(v) for v in os.environ.get("SPRITE_CUTOUT_MEAN", "0.485,0.456,0.406").split(","))
_STD = tuple(float(v) for v in os.environ.get("SPRITE_CUTOUT_STD", "0.229,0.224,0.225").split(","))
CUTOUT_BACKEND = os.environ.get("SPRITE_CUTOUT_BACKEND", "auto").strip().lower() or "auto"
COMFY_RMBG_MODEL = os.environ.get("SPRITE_CUTOUT_COMFY_MODEL", "BiRefNet_toonout").strip()
_COMFY_PREFERRED = ("BiRefNet_toonout", "BiRefNet-general", "BiRefNet-HR", "BiRefNet_lite")
_COMFY_NODE_TTL = 30.0

# A matte that keeps less or more of the frame than this is treated as a failed
# segmentation rather than a character.
_MIN_COVERAGE = 0.02
_MAX_COVERAGE = 0.92
_ALPHA_FLOOR = 0.04

_state = {"session": None, "input_name": "", "shape": None, "error": "", "comfy": None, "comfy_checked": 0.0}
_load_lock = threading.Lock()
_run_lock = threading.Lock()


class CutoutError(RuntimeError):
    def __init__(self, status_code: int, message: str):
        super().__init__(message)
        self.status_code = status_code
        self.message = message


def _deps_error() -> str | None:
    try:
        import numpy  # noqa: F401
        from PIL import Image  # noqa: F401
    except ImportError as e:
        return f"sprite cutout needs numpy and Pillow: {e}"
    return None


def status() -> dict:
    deps = _deps_error()
    model_ready = CUTOUT_MODEL.is_file()
    error = deps or _state["error"]
    if not CUTOUT_ENABLED:
        backend = "disabled"
    elif deps:
        backend = "unavailable"
    elif CUTOUT_BACKEND in ("auto", "comfy") and _state["comfy"]:
        backend = "comfy"
    elif CUTOUT_BACKEND in ("auto", "onnx") and model_ready and not _state["error"]:
        backend = "onnx"
    else:
        backend = "fallback"
    return {
        "enabled": CUTOUT_ENABLED,
        "up": CUTOUT_ENABLED and deps is None,
        "backend": backend,
        "preferred": CUTOUT_BACKEND,
        "model": str(CUTOUT_MODEL),
        "model_ready": model_ready,
        "comfy_models": list(_state["comfy"]["models"]) if _state["comfy"] else [],
        "error": error,
    }


def _session():
    if _state["session"] is not None:
        return _state["session"]
    if _state["error"] or not CUTOUT_MODEL.is_file():
        return None
    with _load_lock:
        if _state["session"] is not None:
            return _state["session"]
        try:
            import onnxruntime as ort
            wanted = ("CUDAExecutionProvider", "CPUExecutionProvider")
            providers = [p for p in wanted if p in ort.get_available_providers()]
            session = ort.InferenceSession(str(CUTOUT_MODEL), providers=providers or None)
            first = session.get_inputs()[0]
            _state.update(session=session, input_name=first.name, shape=list(first.shape))
            print(f"[sidecar] sprite cutout model ready ({CUTOUT_MODEL.name}, {session.get_providers()[0]})", flush=True)
        except Exception as e:
            _state["error"] = f"sprite cutout model failed to load: {e}"
            print(f"[sidecar] {_state['error']}", flush=True)
            return None
    return _state["session"]


def _image_module():
    try:
        from . import image_generation as generation
    except ImportError:
        import image_generation as generation
    return generation


def _comfy_node():
    """The BiRefNetRMBG node description of the connected ComfyUI, or None."""
    now = time.monotonic()
    if now - _state["comfy_checked"] < _COMFY_NODE_TTL:
        return _state["comfy"]
    _state["comfy_checked"] = now
    _state["comfy"] = None
    generation = _image_module()
    try:
        if not generation.IMAGE_ENABLED or not generation._image_server_up(timeout=1.5):
            return None
        node = generation._comfy_get_json("/object_info/BiRefNetRMBG", timeout=4.0).get("BiRefNetRMBG")
        if not node:
            return None
        inputs = node.get("input", {})
        names = {**inputs.get("required", {}), **inputs.get("optional", {})}
        choices = inputs.get("required", {}).get("model", [[]])[0]
        _state["comfy"] = {"models": [str(item) for item in choices], "inputs": sorted(names)}
    except Exception as e:
        print(f"[sidecar] ComfyUI background removal probe failed: {e}", flush=True)
    return _state["comfy"]


def _comfy_model(models):
    for wanted in (COMFY_RMBG_MODEL, *_COMFY_PREFERRED):
        if wanted and wanted in models:
            return wanted
    return models[0] if models else None


def _comfy_matte(image):
    """Foreground matte from ComfyUI-RMBG BiRefNet, or None when it is not there."""
    import numpy as np
    from PIL import Image
    node = _comfy_node()
    if not node:
        return None
    model = _comfy_model(node["models"])
    if not model:
        return None
    generation = _image_module()
    buffer = io.BytesIO()
    image.save(buffer, format="PNG")
    wanted = {
        "image": ["1", 0], "model": model, "sensitivity": 1.0, "mask_blur": 0, "mask_offset": 0,
        "invert_output": False, "refine_foreground": False, "unload_model": False,
        "background": "Alpha", "background_color": "#222222",
    }
    inputs = {key: value for key, value in wanted.items() if key in node["inputs"]}
    try:
        with generation._image_lock:
            uploaded = generation._comfy_upload(buffer.getvalue(), f"gmlab_cut_{uuid.uuid4().hex[:12]}.png")
            graph = {
                "1": {"class_type": "LoadImage", "inputs": {"image": uploaded}},
                "2": {"class_type": "BiRefNetRMBG", "inputs": inputs},
                "3": {"class_type": "SaveImage", "inputs": {"images": ["2", 0], "filename_prefix": "gmlab/cutout"}},
            }
            _elapsed, job_status, outputs, _full = generation._submit_image_workflow(graph)
            if job_status != "success" or not outputs:
                return None
            blob = generation._fetch_image_blob(*outputs[0])
            if not generation.IMAGE_EXTERNAL:
                generation._delete_comfy_outputs(outputs)
        result = Image.open(io.BytesIO(blob)).convert("RGBA")
    except Exception as e:
        print(f"[sidecar] ComfyUI background removal failed: {e}", flush=True)
        _state["comfy_checked"] = 0.0
        return None
    if result.size != image.size:
        result = result.resize(image.size, Image.BILINEAR)
    return np.asarray(result, dtype=np.float32)[..., 3] / 255.0


def _decode(data: bytes):
    from PIL import Image
    if not data:
        raise CutoutError(400, "empty image")
    if CUTOUT_MAX_BYTES and len(data) > CUTOUT_MAX_BYTES:
        raise CutoutError(413, f"image is larger than {CUTOUT_MAX_BYTES} bytes")
    try:
        image = Image.open(io.BytesIO(data))
        image.load()
    except Exception as e:
        raise CutoutError(400, f"unreadable image: {e}") from e
    if image.mode in ("RGBA", "LA", "PA") or "transparency" in image.info:
        rgba = image.convert("RGBA")
        flat = Image.new("RGBA", rgba.size, (255, 255, 255, 255))
        flat.alpha_composite(rgba)
        image = flat
    image = image.convert("RGB")
    longest = max(image.size)
    if CUTOUT_MAX_SIDE and longest > CUTOUT_MAX_SIDE:
        ratio = CUTOUT_MAX_SIDE / longest
        image = image.resize((max(1, round(image.width * ratio)), max(1, round(image.height * ratio))), Image.LANCZOS)
    return image


def _model_matte(image):
    """Foreground probability in 0..1 with the image's height and width, or None."""
    import numpy as np
    from PIL import Image
    session = _session()
    if session is None:
        return None
    shape = _state["shape"] or []
    height = shape[2] if len(shape) == 4 and isinstance(shape[2], int) else CUTOUT_INPUT_SIZE
    width = shape[3] if len(shape) == 4 and isinstance(shape[3], int) else CUTOUT_INPUT_SIZE
    small = image.resize((width, height), Image.BILINEAR)
    pixels = np.asarray(small, dtype=np.float32) / 255.0
    pixels = (pixels - np.asarray(_MEAN, dtype=np.float32)) / np.asarray(_STD, dtype=np.float32)
    tensor = pixels.transpose(2, 0, 1)[None].astype(np.float32)
    try:
        with _run_lock:
            outputs = session.run(None, {_state["input_name"]: tensor})
    except Exception as e:
        _state["error"] = f"sprite cutout inference failed: {e}"
        print(f"[sidecar] {_state['error']}", flush=True)
        return None
    matte = np.asarray(outputs[CUTOUT_OUTPUT_INDEX], dtype=np.float32).reshape(-1, height, width)[0]
    if matte.min() < 0.0 or matte.max() > 1.0:
        matte = 1.0 / (1.0 + np.exp(-np.clip(matte, -30.0, 30.0)))
    resized = Image.fromarray((matte * 255.0).astype(np.uint8)).resize(image.size, Image.BILINEAR)
    return np.asarray(resized, dtype=np.float32) / 255.0


def _flood_from_border(open_cells):
    height, width = open_cells.shape
    seen = open_cells.copy()
    reached = [[False] * width for _ in range(height)]
    queue = deque()
    for x in range(width):
        for y in (0, height - 1):
            if seen[y, x]:
                seen[y, x] = False
                reached[y][x] = True
                queue.append((y, x))
    for y in range(height):
        for x in (0, width - 1):
            if seen[y, x]:
                seen[y, x] = False
                reached[y][x] = True
                queue.append((y, x))
    while queue:
        y, x = queue.popleft()
        for ny, nx in ((y - 1, x), (y + 1, x), (y, x - 1), (y, x + 1)):
            if 0 <= ny < height and 0 <= nx < width and seen[ny, nx]:
                seen[ny, nx] = False
                reached[ny][nx] = True
                queue.append((ny, nx))
    import numpy as np
    return np.asarray(reached, dtype=bool)


def _dilate(mask, steps: int):
    out = mask.copy()
    for _ in range(max(0, steps)):
        grown = out.copy()
        grown[1:, :] |= out[:-1, :]
        grown[:-1, :] |= out[1:, :]
        grown[:, 1:] |= out[:, :-1]
        grown[:, :-1] |= out[:, 1:]
        out = grown
    return out


def _background_colour(pixels):
    import numpy as np
    ring = np.concatenate([pixels[0], pixels[-1], pixels[:, 0], pixels[:, -1]]).astype(np.float32)
    return np.median(ring, axis=0)


def _fallback_matte(image):
    """Cut a figure off a flat background: only background reachable from the
    border goes, so a white garment inside the figure stays opaque."""
    import numpy as np
    pixels = np.asarray(image, dtype=np.uint8)
    height, width, _ = pixels.shape
    background = _background_colour(pixels)
    distance = np.abs(pixels.astype(np.float32) - background).max(axis=2)
    step = max(1, max(height, width) // 320)
    coarse = distance[::step, ::step] < 28.0
    reached = _flood_from_border(coarse)
    region = np.repeat(np.repeat(reached, step, axis=0), step, axis=1)[:height, :width]
    region = _dilate(region, step + 1)
    soft = np.clip((distance - 12.0) / 48.0, 0.0, 1.0)
    return np.where(region, soft, 1.0).astype(np.float32)


def _compose(image, matte):
    """RGBA from the matte, with the background colour bled out of soft edges."""
    import numpy as np
    pixels = np.asarray(image, dtype=np.float32)
    background = _background_colour(np.asarray(image, dtype=np.uint8))
    alpha = np.clip((matte - _ALPHA_FLOOR) / (1.0 - 2 * _ALPHA_FLOOR), 0.0, 1.0)
    edge = (alpha > 0.0) & (alpha < 1.0)
    if edge.any():
        safe = np.maximum(alpha, 0.08)[..., None]
        restored = (pixels - (1.0 - alpha)[..., None] * background) / safe
        pixels = np.where(edge[..., None], np.clip(restored, 0.0, 255.0), pixels)
    return np.dstack([np.clip(pixels, 0.0, 255.0), alpha * 255.0]).astype(np.uint8)


def _trim(rgba):
    import numpy as np
    solid = rgba[..., 3] > 8
    if not solid.any():
        raise CutoutError(422, "no subject found in the image")
    rows = np.where(solid.any(axis=1))[0]
    columns = np.where(solid.any(axis=0))[0]
    top, bottom, left, right = int(rows[0]), int(rows[-1]) + 1, int(columns[0]), int(columns[-1]) + 1
    pad = max(2, round(0.01 * max(bottom - top, right - left)))
    height, width = rgba.shape[:2]
    box = (max(0, left - pad), max(0, top - pad), min(width, right + pad), bottom)
    return rgba[box[1]:box[3], box[0]:box[2]], box


def remove_background(data: bytes) -> tuple[bytes, dict]:
    """PNG bytes with a transparent background, plus how it was produced."""
    deps = _deps_error()
    if deps:
        raise CutoutError(503, deps)
    import numpy as np
    from PIL import Image
    image = _decode(data)
    matte, method = None, "fallback"
    attempts = []
    if CUTOUT_BACKEND in ("auto", "comfy"):
        attempts.append(("comfy", _comfy_matte))
    if CUTOUT_BACKEND in ("auto", "onnx"):
        attempts.append(("model", _model_matte))
    for name, produce in attempts:
        candidate = produce(image)
        if candidate is None:
            continue
        if _MIN_COVERAGE <= float((candidate > 0.5).mean()) <= _MAX_COVERAGE:
            matte, method = candidate, name
            break
    if matte is None:
        matte = _fallback_matte(image)
    rgba = _compose(image, matte)
    cropped, box = _trim(rgba)
    buffer = io.BytesIO()
    Image.fromarray(np.ascontiguousarray(cropped), "RGBA").save(buffer, format="PNG")
    return buffer.getvalue(), {
        "method": method,
        "width": int(cropped.shape[1]),
        "height": int(cropped.shape[0]),
        "bbox": [int(v) for v in box],
        "source_width": image.width,
        "source_height": image.height,
    }


def process(data: bytes, output_dir: Path) -> dict:
    """Cut `data` out and store it as a new generated image run."""
    if not CUTOUT_ENABLED:
        raise CutoutError(503, "sprite cutout disabled")
    started = time.time()
    png, meta = remove_background(data)
    run_id = uuid.uuid4().hex
    run_dir = Path(output_dir) / run_id
    run_dir.mkdir(parents=True, exist_ok=False)
    filename = "sprite_0.png"
    # The figure's feet sit on the last row, so a stage can anchor the sprite there.
    (run_dir / filename).write_bytes(png)
    return {
        "ok": True,
        "run_id": run_id,
        "method": meta["method"],
        "bbox": meta["bbox"],
        "elapsed_seconds": time.time() - started,
        "images": [{
            "filename": filename,
            "url": f"/image-files/{run_id}/{filename}",
            "bytes": len(png),
            "width": meta["width"],
            "height": meta["height"],
        }],
    }
