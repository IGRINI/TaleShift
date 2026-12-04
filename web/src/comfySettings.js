function familyPreset(source) {
  const preset = {};
  for (const key of ["image_model", "image_text_encoder", "image_vae", "image_lora", "image_lora_trigger"]) {
    preset[key] = typeof source?.[key] === "string" ? source[key] : "";
  }
  const strength = source?.image_lora_strength;
  preset.image_lora_strength = Number.isFinite(strength) ? Math.min(1, Math.max(0, strength)) : 1;
  return preset;
}

export function changeComfyPort(port) {
  return { image_comfy_port: port, image_family_presets: {}, ...familyPreset() };
}

export function changeComfyFamily(draft, family) {
  const previous = draft.image_family === "qwen21" ? "qwen21" : "h3";
  return {
    image_family: family,
    image_family_presets: { [previous]: familyPreset(draft) },
    ...familyPreset(draft.image_family_presets?.[family]),
  };
}

export function comfyModelDefaults(catalog, model) {
  return catalog?.model_defaults?.[model || catalog.default_model] || {
    text_encoder: catalog?.default_text_encoder,
    vae: catalog?.default_vae,
  };
}

export function changeComfyModel(catalog, previous, next) {
  const before = comfyModelDefaults(catalog, previous);
  const after = comfyModelDefaults(catalog, next);
  const patch = { image_model: next };
  if (before.text_encoder !== after.text_encoder) patch.image_text_encoder = "";
  if (before.vae !== after.vae) patch.image_vae = "";
  if (before.text_encoder !== after.text_encoder || before.vae !== after.vae) {
    patch.image_lora = "";
    patch.image_lora_trigger = "";
  }
  return patch;
}
