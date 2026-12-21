import { modelEffortOptions, reasoningModel } from "./connectorCatalog.js";

export function roleModel(role, binding, models, options) {
  const connector_id = binding?.connector_id;
  const compact = options.compact_models?.[connector_id]
    || (connector_id === "codex" && options.codex_compact_model);
  const model_id = role === "compact" && compact || binding?.model_id;
  return reasoningModel({ connector_id, model_id }, models);
}

function summaryOptionsFor(model, fallback, effort, current) {
  if (effort === "none" || effort === "default" || model?.supports_reasoning_summaries === false) return ["none"];
  const out = [...fallback];
  if (current && !out.includes(current)) out.push(current);
  return out;
}

export function roleChoices(model, options, effort, summary) {
  const efforts = modelEffortOptions(model);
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
