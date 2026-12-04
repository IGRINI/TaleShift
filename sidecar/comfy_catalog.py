import re
from dataclasses import dataclass

if __package__:
    from .comfy_workflow import component_defaults, is_p_image, reference_limit
else:
    from comfy_workflow import component_defaults, is_p_image, reference_limit


@dataclass
class ImageCatalog:
    family: str
    models: list[str]
    text_encoders: list[str]
    vaes: list[str]
    loras: list[str]
    model_defaults: dict
    default_model: str | None
    default_steps: int
    max_references: int

    def options(self):
        defaults = self.model_defaults.get(self.default_model, {})
        return {
            "family": self.family,
            "models": self.models,
            "diffusion_models": self.models,
            "text_encoders": self.text_encoders,
            "vaes": self.vaes,
            "loras": self.loras,
            "default_model": self.default_model,
            "default_text_encoder": defaults.get("text_encoder"),
            "default_vae": defaults.get("vae"),
            "default_steps": self.default_steps,
            "model_defaults": self.model_defaults,
            "max_references": self.max_references,
        }


_PATTERNS = {
    "h3": {
        "model": r"(?:minimax|ostris).*h3|(?:^|[/\\])h3[-_]image",
        "text_encoder": r"(?:minimax|ostris).*h3",
        "vae": r"(?:minimax|ostris).*h3",
    },
    "qwen21": {
        "model": r"qwen(?:vy|[-_ ]?image)?[-_ ]?2[._-]?1|noctq|qw21",
        "text_encoder": r"qwen[-_ ]?3[-_ ]?vl.*8b|qwen[-_ ]?image[-_ ]?2[._-]?1[/\\]",
        "vae": r"qwen.*image[-_ ]?2[._-]?1|qw21",
    },
}


def _family_choices(names, family, component):
    pattern = re.compile(_PATTERNS[family][component], re.I)
    return [name for name in names if pattern.search(name) or (family == "h3" and is_p_image(name))]


def _default_choice(choices, preferred):
    if preferred in choices:
        return preferred
    for name in choices:
        if name.replace("\\", "/").rsplit("/", 1)[-1].casefold() == preferred.casefold():
            return name
    return next(iter(choices), None)


def external_catalog(family, read_choices, limit):
    models = _family_choices(read_choices("UNETLoader", "unet_name"), family, "model")
    encoders = _family_choices(read_choices("CLIPLoader", "clip_name"), family, "text_encoder")
    vaes = _family_choices(read_choices("VAELoader", "vae_name"), family, "vae")
    loras = read_choices("LoraLoaderModelOnly", "lora_name")
    model_defaults = {}
    for model in models:
        preferred = component_defaults(family, model)
        candidates = {"text_encoder": encoders, "vae": vaes}
        if family == "h3":
            p_image = is_p_image(model)
            candidates = {
                kind: [name for name in names if is_p_image(name) == p_image]
                for kind, names in candidates.items()
            }
        model_defaults[model] = {
            "text_encoder": _default_choice(candidates["text_encoder"], preferred["text_encoder"]),
            "vae": _default_choice(candidates["vae"], preferred["vae"]),
            "text_encoders": candidates["text_encoder"],
            "vaes": candidates["vae"],
        }
    ready = [model for model, pair in model_defaults.items() if pair["text_encoder"] and pair["vae"]]
    default_model = _default_choice(ready or models, component_defaults(family)["model"])
    default_steps = 25 if family == "qwen21" else 6
    if is_p_image(default_model):
        default_steps = 8
    return ImageCatalog(family, models, encoders, vaes, loras, model_defaults, default_model,
                        default_steps, min(reference_limit(family), limit))
