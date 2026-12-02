import json
from pathlib import Path


BUNDLED_WORKFLOW = Path(__file__).with_name("workflows") / "QW2.1-AusBoss-TaleShift.api.json"
STANDARD_WORKFLOW = BUNDLED_WORKFLOW.with_name("QW2.1-AusBoss-Standard-TaleShift.api.json")
STANDARD_EDIT_MEGAPIXELS = 2.0
MAX_PICTURES = 6


class QwenWorkflow:
    def __init__(self, path: Path):
        self.graph = json.loads(path.read_text(encoding="utf-8-sig"))
        if not isinstance(self.graph, dict) or not all(
            isinstance(node, dict) and isinstance(node.get("inputs"), dict)
            for node in self.graph.values()
        ):
            raise ValueError("expected ComfyUI API format")
        self.standard = self.graph.get("standard_schedule", {}).get("class_type") == "BasicScheduler"
        self.ausboss = self.standard or "turbo_sigmas" in self.graph
        self.nodes = {}
        required = {"UNETLoader", "TextEncodeQwenImage21", "SaveImage"}
        if self.ausboss:
            required.update({"SamplerCustom", "AUSBOSS_NODES_Resolution", "CLIPLoader", "VAELoader"})
        else:
            required.update({"KSampler", "EmptyLatentImage"})
        for key, node in self.graph.items():
            kind = node["class_type"]
            if kind in required and kind in self.nodes:
                raise ValueError(f"expected one {kind} node")
            self.nodes.setdefault(kind, key)
        if missing := required - self.nodes.keys():
            raise ValueError(f"missing nodes: {', '.join(sorted(missing))}")
        clip = self.inputs("TextEncodeQwenImage21").get("clip")
        if isinstance(clip, list) and clip and self.graph.get(clip[0], {}).get("class_type") == "CLIPLoader":
            self.nodes["CLIPLoader"] = clip[0]
        self.model = self.inputs("UNETLoader")["unet_name"]
        self.encoder = self.inputs("CLIPLoader")["clip_name"] if "CLIPLoader" in self.nodes else None
        prefix = self.inputs("SaveImage")["filename_prefix"]
        if not isinstance(self.model, str) or not self.model or not isinstance(prefix, str) or not prefix:
            raise ValueError("expected a diffusion model and output prefix")

    def inputs(self, kind):
        return self.graph[self.nodes[kind]]["inputs"]

    @property
    def default_steps(self):
        if self.standard:
            return self.graph["standard_schedule"]["inputs"]["steps"]
        if self.ausboss:
            return 8
        return 30

    def _wire_standard_edit(self, source):
        self.graph["edit_source"] = {"class_type": "ImageScaleToTotalPixels", "inputs": {
            "image": source, "upscale_method": "lanczos", "megapixels": STANDARD_EDIT_MEGAPIXELS, "resolution_steps": 32,
        }}
        self.graph["source_size"] = {"class_type": "AUSBOSS_NODES_ImageSize", "inputs": {"image": source}}
        self.graph["restore_size"] = {"class_type": "ImageScale", "inputs": {
            "image": ["decode", 0], "width": ["source_size", 0], "height": ["source_size", 1],
            "upscale_method": "lanczos", "crop": "disabled",
        }}
        self.inputs("SaveImage")["images"] = ["restore_size", 0]
        self.inputs("TextEncodeQwenImage21")["images.image_1"] = ["edit_source", 0]

    def build(self, *, prompt, model, text_encoder, auto_prompt, edit_picture, references, steps, seed,
              width, height, batch, cfg, run_id, use_requested_size=False):
        self.inputs("UNETLoader")["unet_name"] = model
        if text_encoder:
            self.inputs("CLIPLoader")["clip_name"] = text_encoder
        encode = self.inputs("TextEncodeQwenImage21")
        encode["negative_prompt"] = ""
        names = []
        if references:
            if "vae" not in encode:
                encode["vae"] = [self.nodes["VAELoader"], 0]
            for index, name in enumerate(references, 1):
                node = f"gmlab_ref_{index}"
                self.graph[node] = {"class_type": "LoadImage", "inputs": {"image": name}}
                names.append([node, 0])
                encode[f"images.image_{index}"] = names[-1]

        if self.ausboss:
            def inputs(key):
                return self.graph[key]["inputs"]

            inputs("prompt")["text"] = prompt
            inputs("auto_prompt")["switch"] = auto_prompt
            inputs("writer_instruction")["switch"] = edit_picture
            use_source_size = edit_picture and not use_requested_size
            inputs("edit_size")["switch"] = use_source_size
            inputs("size").update(width=width, height=height, batch_size=batch)
            inputs("sample").update(noise_seed=seed, cfg=cfg)
            if edit_picture:
                if self.standard and use_source_size:
                    self._wire_standard_edit(names[0])
                inputs("writer")["image"] = encode["images.image_1"]
                loras = json.loads(inputs("consistency_lora")["loras"])
                loras[0]["enabled"] = True
                inputs("consistency_lora")["loras"] = json.dumps(loras)
                if batch > 1 and use_source_size:
                    self.graph["edit_batch"] = {"class_type": "RepeatLatentBatch", "inputs": {
                        "samples": inputs("edit_size")["on_true"], "amount": batch,
                    }}
                    inputs("edit_size")["on_true"] = ["edit_batch", 0]
            if self.standard:
                inputs("standard_schedule")["steps"] = steps
            else:
                sigmas = inputs("turbo_sigmas")
                sigmas["sigmas"] = _sigma_schedule(sigmas["sigmas"], steps)
        else:
            encode["prompt"] = prompt
            if auto_prompt:
                template = QwenWorkflow(BUNDLED_WORKFLOW).graph
                writer = template["writer"]
                rules = template["edit_prompt_rules" if edit_picture else "new_prompt_rules"]["inputs"]["text"]
                task = "Edit request" if edit_picture else "Idea"
                writer["inputs"].update(clip=encode["clip"], prompt=f"{rules}\n\n{task}: {prompt}")
                if edit_picture:
                    writer["inputs"]["image"] = names[0]
                self.graph["gmlab_writer"] = writer
                encode["prompt"] = ["gmlab_writer", 0]
            self.inputs("EmptyLatentImage").update(width=width, height=height, batch_size=batch)
            self.inputs("KSampler").update(seed=seed, steps=steps, cfg=cfg, sampler_name="euler",
                                          scheduler="simple", denoise=1.0)
        output = self.inputs("SaveImage")
        output["filename_prefix"] = f"{output['filename_prefix']}_{run_id}"
        return self.graph


def _sigma_schedule(schedule: str, steps: int) -> str:
    sigmas = [float(value) for value in schedule.split(",")]
    intervals = len(sigmas) - 1
    if steps == intervals:
        return schedule
    sampled = []
    for step in range(steps):
        index, fraction = divmod(step * intervals, steps)
        sampled.append(sigmas[index] + (sigmas[index + 1] - sigmas[index]) * fraction / steps)
    return ", ".join(f"{value:.8g}" for value in [*sampled, sigmas[-1]])
