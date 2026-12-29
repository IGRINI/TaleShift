import json
import math
from pathlib import Path


WORKFLOWS = Path(__file__).with_name("workflows")
FAMILIES = {"h3": "MiniMax-H3-Image", "qwen21": "Qwen-Image-2.1"}
COMPONENTS = {
    "h3": (
        "minimax_h3_image_pruned_w4a8.safetensors",
        "qwen3vl_32b_minimax_h3_nvfp4_awq.safetensors",
        "minimax_h3_image_vae_fp16.safetensors",
    ),
    "p-image": (
        "p-image-oss_w4a8.safetensors",
        "p-image-oss_text_encoder_int8_convrot.safetensors",
        "p-image-oss_vae_int8_convrot.safetensors",
    ),
    "qwen21": (
        "NoctQA_V1_fp8.safetensors",
        "qwen3-vl-8b-heretic-1.3.0-int8convrot.safetensors",
        "qwen_image_2.1_vae_bf16.safetensors",
    ),
}


def is_p_image(name):
    normalized = (name or "").casefold().replace("_", "-")
    return "p-image-oss" in normalized or "p-h3-image" in normalized


def component_defaults(family, model=None):
    if family not in FAMILIES:
        raise ValueError(f"Unknown ComfyUI model family: {family}")
    defaults = COMPONENTS["p-image" if family == "h3" and is_p_image(model) else family]
    return {"model": model or defaults[0], "text_encoder": defaults[1], "vae": defaults[2]}


def reference_limit(family):
    if family not in FAMILIES:
        raise ValueError(f"Unknown ComfyUI model family: {family}")
    return 8 if family == "h3" else 6


def _load(folder, name):
    return json.loads((WORKFLOWS / folder / name).read_text(encoding="utf-8"))


def _node(kind, **inputs):
    return {"class_type": kind, "inputs": inputs}


def build_scene_workflow(template, prompt, references, seed):
    if len(references) > 5:
        raise ValueError("TaleShift scene editing accepts at most five references")
    nodes = template["nodes"]

    def widgets(kind):
        matches = [n for n in nodes if n["type"] == kind and n.get("mode", 0) == 0]
        if len(matches) != 1:
            raise ValueError(f"TaleShift requires one active {kind} node")
        return matches[0].get("widgets_values", [])

    model, dtype = widgets("UNETLoader")
    encoder, clip_type, device = widgets("CLIPLoader")
    vae, = widgets("VAELoader")
    _, _, steps, cfg, sampler, scheduler, denoise = widgets("KSampler")
    widgets("MiniMaxH3ImageConditioning")
    graph = {
        "model": _node("UNETLoader", unet_name=model, weight_dtype=dtype),
        "clip": _node("CLIPLoader", clip_name=encoder, type=clip_type, device=device),
        "vae": _node("VAELoader", vae_name=vae),
        "negative": _node("ConditioningZeroOut", conditioning=["encode", 0]),
        "decode": _node("VAEDecode", samples=["sample", 0], vae=["vae", 0]),
        "preview": _node("PreviewImage", images=["decode", 0]),
    }
    source = "model"
    if any(n["type"] == "LoadLoraModel" and n.get("mode", 0) == 0 for n in nodes):
        count, *values = widgets("LoadLoraModel")
        if len(values) != 3 * count:
            raise ValueError("Invalid TaleShift LoRA stack")
        stack = {}
        for i in range(count):
            name, strength, enabled = values[i * 3:i * 3 + 3]
            if enabled:
                prefix = f"loras.{len(stack) // 3}."
                stack.update({prefix + "lora_name": name, prefix + "strength": strength,
                              prefix + "enabled": True})
        if stack:
            graph["loras"] = _node("LoadLoraModel", model=["model", 0], **stack)
            source = "loras"
    images = {}
    if references:
        if len(references) > sum(n["type"] == "LoadImage" for n in nodes):
            raise ValueError("TaleShift reference slots are missing")
        for index, name in enumerate(references):
            key = f"ref_{index}"
            graph[key] = _node("LoadImage", image=name)
            images[f"images.image_{index}"] = [key, 0]
        method, mp, multiple = widgets("ImageScaleToTotalPixels")
        graph["scale"] = _node("ImageScaleToTotalPixels", image=["ref_0", 0],
                               upscale_method=method, megapixels=mp, resolution_steps=multiple)
        graph["size"] = _node("GetImageSize", image=["scale", 0])
    else:
        aspect, mp, multiple = widgets("ResolutionSelector")[:3]
        graph["size"] = _node("ResolutionSelector", aspect_ratio=aspect, megapixels=mp, multiple=multiple)
    graph["encode"] = _node("MiniMaxH3ImageConditioning", clip=["clip", 0], vae=["vae", 0],
                            width=["size", 0], height=["size", 1], prompt=prompt, **images)
    graph["sample"] = _node("KSampler", model=[source, 0], positive=["encode", 0],
                            negative=["negative", 0], latent_image=["encode", 1], seed=seed,
                            steps=steps, cfg=cfg, sampler_name=sampler, scheduler=scheduler, denoise=denoise)
    return graph


def _h3_canvas(graph, width, height, megapixels, use_requested_size):
    if not 1 <= megapixels <= 16:
        raise ValueError("megapixels must be between 1 and 16")
    if "source_scale" in graph:
        if not use_requested_size:
            graph["source_scale"]["inputs"]["megapixels"] = megapixels
            return
        del graph["source_scale"], graph["source_size"]
    scale = math.sqrt(megapixels * 1024**2 / (width * height))
    canvas = [max(32, round(side * scale / 32) * 32) for side in (width, height)]
    graph["encode"]["inputs"].update(width=canvas[0], height=canvas[1])


def _p_image_sampling(graph, seed, batch):
    del graph["negative"]
    graph.update(_load("P-Image-OSS", "sampling.api.json"))
    graph["encode"]["class_type"] = "PH3ImageConditioning"
    graph["noise"]["inputs"]["noise_seed"] = seed
    for index in range(1, batch):
        noise, sample, decode = (f"{key}_{index}" for key in ("noise", "sample", "decode"))
        graph[noise] = _node("RandomNoise", noise_seed=(seed + index) % (2**64))
        sample_inputs = dict(graph["sample"]["inputs"], noise=[noise, 0])
        graph[sample] = _node("SamplerCustomAdvanced", **sample_inputs)
        graph[decode] = _node("VAEDecode", samples=[sample, 0], vae=["vae", 0])
        graph[f"save_{index}"] = _node("SaveImage", images=[decode, 0],
                                       filename_prefix=graph["save"]["inputs"]["filename_prefix"])


def build_workflow(*, family, prompt, references, width, height, seed, run_id, model=None,
                   text_encoder=None, vae=None, megapixels=16, steps=None, batch=1, cfg=None,
                   lora=None, lora_strength=1.0, lora_trigger="", use_requested_size=False):
    defaults = component_defaults(family, model)
    limit = reference_limit(family)
    if len(references) > limit:
        raise ValueError(f"{FAMILIES[family]} supports up to {limit} references")
    if width <= 0 or height <= 0 or batch < 1:
        raise ValueError("width, height and batch must be positive")
    if not 0 <= lora_strength <= 1:
        raise ValueError("LoRA strength must be between 0 and 1")
    name = "03 - Edit with multiple references" if references else "01 - Text to image"
    graph = _load(FAMILIES[family], name + ".api.json")
    model = defaults["model"]
    graph["model"]["inputs"]["unet_name"] = model
    graph["clip"]["inputs"]["clip_name"] = text_encoder or defaults["text_encoder"]
    graph["vae"]["inputs"]["vae_name"] = vae or defaults["vae"]
    graph["save"]["inputs"]["filename_prefix"] = f"TaleShift/gmlab_{run_id}"
    encode = graph["encode"]["inputs"]
    h3 = family == "h3"
    p_image = h3 and is_p_image(model)
    if h3:
        _h3_canvas(graph, width, height, megapixels, use_requested_size)
    elif not references or use_requested_size:
        graph["size"] = _node("EmptyLatentImage", width=width, height=height, batch_size=batch)
        graph["sample"]["inputs"]["latent_image"] = ["size", 0]

    if p_image:
        _p_image_sampling(graph, seed, batch)
    else:
        sample = graph["sample"]["inputs"]
        sample["seed"] = seed
        if not h3 and steps is not None:
            sample["steps"] = steps
        if cfg is not None:
            sample["cfg"] = cfg
        if batch > 1 and "size" not in graph:
            graph["batch"] = _node("RepeatLatentBatch", samples=sample["latent_image"], amount=batch)
            sample["latent_image"] = ["batch", 0]

    first_slot = 0 if h3 and not p_image else 1
    if references:
        encode.pop("images.image_0" if h3 else "images.image_1")
    for index, filename in enumerate(references):
        ref = f"ref_{index + 1}"
        graph[ref] = _node("LoadImage", image=filename)
        encode[f"images.image_{first_slot + index}"] = [ref, 0]

    if lora and lora.casefold() != "none":
        loader = "LoraLoaderBypassModelOnly" if h3 else "LoraLoaderModelOnly"
        graph["lora"] = _node(loader, model=["model", 0], lora_name=lora, strength_model=lora_strength)
        consumer = "shift" if p_image else "sample"
        if "cache" in graph:
            consumer = "cache"
        graph[consumer]["inputs"]["model"] = ["lora", 0]
        if lora_trigger and lora_trigger.strip():
            prompt = f"{prompt.rstrip()} {lora_trigger.strip()}"
    encode["prompt"] = prompt
    return graph
