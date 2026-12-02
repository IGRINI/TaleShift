import { api, uiFetch } from "./api.js";
import { runtimeText } from "./i18n/runtime.js";

export function requireOk(result) {
  if (result?.ok === false || !result) {
    const error = new Error(result?.error || "Bestiary request failed");
    error.detail = result?.serverDetail || result?.detail;
    error.status = result?.httpStatus;
    throw error;
  }
  return result;
}

export async function generateSpecies(request, report) {
  const result = requireOk(await api.generateCreatures(request, report));
  report({ stage: result.cancelled ? "cancelled" : "created", total: result.creatures.length,
    names: result.creatures.map(card => card.name) });
  return result;
}

export async function reviseSpecies(request, report) {
  const total = request.ids.length;
  report({ stage: "revising", total });
  const result = await api.reviseCreatures(request, report);
  if (result?.httpStatus === 404 && result.detail === "not found") {
    const error = new Error(runtimeText("bestiary:revisionUnavailable", {
      defaultValue: "This server does not support creature updates. Restart TaleShift with the updated build, then retry.",
    }));
    error.status = 404;
    throw error;
  }
  requireOk(result);
  const expected = new Set(request.ids);
  const changed = result.changed_count;
  if (result.ok === true && result.cancelled === true && changed === 0 && Array.isArray(result.ids) && result.ids.length === 0) {
    report({ stage: "revisionCancelled" });
    return result;
  }
  if (result.ok !== true || result.cancelled === true || !Array.isArray(result.ids) || result.ids.length !== total ||
      !result.ids.every(id => expected.delete(id)) ||
      (changed !== undefined && (!Number.isInteger(changed) || changed < 0 || changed > total))) {
    throw new Error(runtimeText("bestiary:revisionUnconfirmed", {
      defaultValue: "The server did not confirm the update for the selected creatures. Check their cards before retrying.",
    }));
  }
  let stage = "revisionSaved";
  if (changed === undefined) stage = "revisionReviewed";
  else if (changed === 0) stage = "revisionUnchanged";
  report({ stage, changed, total });
  return result;
}

export function downloadPack(pack, id = "bestiary") {
  const url = URL.createObjectURL(new Blob([JSON.stringify(pack, null, 2)], { type: "application/json" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = `taleshift-${id}.json`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export async function imageData(blob) {
  if (blob.size > 2 * 1024 * 1024) {
    const bitmap = await createImageBitmap(blob);
    try {
      const scale = Math.min(1, 960 / Math.max(bitmap.width, bitmap.height));
      const canvas = document.createElement("canvas");
      canvas.width = Math.max(1, Math.round(bitmap.width * scale));
      canvas.height = Math.max(1, Math.round(bitmap.height * scale));
      canvas.getContext("2d").drawImage(bitmap, 0, 0, canvas.width, canvas.height);
      return canvas.toDataURL("image/webp", 0.85);
    } finally { bitmap.close(); }
  }
  return new Promise((resolve,reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
}

export function defaultCreaturePrompt(card) {
  return [card.name, card.description].filter(Boolean).join(". ");
}

export function creatureMetadata(card) {
  const { image, image_prompt, image_status, ...metadata } = card;
  return metadata;
}

export async function drawCreature(card, binding, t, bestiaryId, worldId, report) {
  const result = requireOk(await api.generateImage({
    ...binding, prompt: defaultCreaturePrompt(card), width: 768, height: 768,
    bestiary_creature_id: card.id, bestiary_id: bestiaryId,
    bestiary_world_id: !bestiaryId && worldId ? worldId : undefined,
  }, report));
  const raw = result.images?.[0]?.url;
  if (!raw) throw new Error(t("imageFailed"));
  const url = new URL(raw, window.location.origin);
  if (url.origin !== window.location.origin) throw new Error(t("imageFailed"));
  report?.({ stage: "image_step", step: "save_portrait" });
  const response = await uiFetch(url);
  if (!response.ok) throw new Error(t("imageFailed"));
  requireOk(await api.setCreatureImage(card.id, await imageData(await response.blob()), bestiaryId, worldId));
  report?.({ stage: "image_saved", name: card.name });
}
