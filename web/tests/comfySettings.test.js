import assert from "node:assert/strict";
import test from "node:test";
import { changeComfyFamily, changeComfyModel, changeComfyPort, comfyModelDefaults } from "../src/comfySettings.js";

const h3 = { text_encoder: "h3-encoder", vae: "h3-vae" };
const pImage = { text_encoder: "p-encoder", vae: "p-vae" };
const catalog = {
  default_model: "h3-int8",
  model_defaults: { "h3-int8": h3, "h3-w4a8": h3, "p-w4a8": pImage },
};

test("automatic component labels follow the active diffusion model", () => {
  assert.deepEqual(comfyModelDefaults(catalog, ""), h3);
  assert.deepEqual(comfyModelDefaults(catalog, "p-w4a8"), pImage);
  assert.deepEqual(comfyModelDefaults({ default_text_encoder: "qwen", default_vae: "qwen-vae" }, ""),
    { text_encoder: "qwen", vae: "qwen-vae" });
});

test("switching between H3 and P restores compatible encoders and drops the previous adapter", () => {
  assert.deepEqual(changeComfyModel(catalog, "h3-w4a8", "p-w4a8"), {
    image_model: "p-w4a8", image_text_encoder: "", image_vae: "", image_lora: "", image_lora_trigger: "",
  });
  assert.deepEqual(changeComfyModel(catalog, "h3-w4a8", ""), { image_model: "" });
});

const empty = {
  image_model: "", image_text_encoder: "", image_vae: "", image_lora: "", image_lora_trigger: "", image_lora_strength: 1,
};

test("ComfyUI families remember unsaved and persisted component and LoRA choices", () => {
  const first = { ...empty, image_model: "p", image_text_encoder: "p-clip", image_vae: "p-vae",
    image_lora: "flat", image_lora_strength: 0, image_lora_trigger: "ink" };
  const second = { ...empty, image_model: "NoctQA", image_text_encoder: "q-clip" };
  const settings = { ...first, image_megapixels: 12, image_family_presets: { qwen21: { ...second, extra: true } } };
  const qwen = changeComfyFamily(settings, "qwen21");
  assert.deepEqual(qwen, { ...second, image_family: "qwen21", image_family_presets: { h3: first } });
  const edited = { ...second, image_lora: "qwen-ink", image_lora_strength: 0.8 };
  const h3Again = changeComfyFamily({ ...qwen, ...edited }, "h3");
  assert.deepEqual(h3Again, { ...first, image_family: "h3", image_family_presets: { qwen21: edited } });
});

test("an unused family starts at its defaults and a new port clears both family presets", () => {
  const settings = { ...empty, image_model: "old-h3", image_lora_strength: 0.4 };
  assert.deepEqual(changeComfyFamily(settings, "qwen21"), {
    ...empty, image_family: "qwen21", image_family_presets: { h3: settings },
  });
  assert.deepEqual(changeComfyPort(8190), { ...empty, image_comfy_port: 8190, image_family_presets: {} });
});
