import { modelEffortOptions, reasoningModel } from "./connectorCatalog.js";

export function roleModel(role, binding, models, options, current) {
  if (binding?.connector_id !== "codex") return current;
  const model_id = role === "compact" && options.codex_compact_model || binding.model_id;
  return reasoningModel({ connector_id: "codex", model_id }, models) || { connector_id: "codex" };
}

function effortFromItem(item) {
  if (!item) return "";
  if (typeof item === "string") return item;
  if (typeof item === "object") return item.effort || item.id || item.value || "";
  return String(item);
}

function modelReasoningEfforts(model, fallback, current) {
  if (model?.connector_id === "codex") return modelEffortOptions(model);
  if (model?.supports_reasoning_summaries === false) return ["none"];
  const raw = model?.supported_reasoning_levels || model?.supported_reasoning_efforts || [];
  const fromModel = Array.isArray(raw)
    ? raw.map(effortFromItem).filter(Boolean)
    : [];
  const base = fromModel.length ? fromModel : fallback;
  const out = ["none"];
  for (const effort of base) {
    if (effort && !out.includes(effort)) out.push(effort);
  }
  for (const item of Array.isArray(current) ? current : [current]) {
    if (item && !out.includes(item)) out.push(item);
  }
  return out;
}

function summaryOptionsFor(model, fallback, effort, current) {
  if (effort === "none" || effort === "default" || model?.supports_reasoning_summaries === false) return ["none"];
  const out = [...fallback];
  if (current && !out.includes(current)) out.push(current);
  return out;
}

export function roleChoices(model, options, effort, summary) {
  const efforts = modelReasoningEfforts(model, options.reasoning_efforts || [], effort);
  const selectedEffort = efforts.includes(effort) ? effort : efforts[0];
  const summaries = summaryOptionsFor(model, options.reasoning_summaries || [], selectedEffort, summary);
  return {
    efforts, summaries,
    effort: selectedEffort,
    summary: summaries.includes(summary) ? summary : summaries[0],
  };
}

export function changedSettings(settings, edits) {
  return Object.fromEntries(Object.entries(edits).filter(([key, value]) => settings[key] !== value));
}

export function effortPatch(role, effort) {
  return {
    [`${role}_reasoning_effort`]: effort,
    ...(effort === "none" ? { [`${role}_reasoning_summary`]: "none" } : {}),
  };
}
