import { connectorAuthenticated, connectorById, connectorIdOf, modelConnectorId, modelIdOf, modelLabel, reasoningModel } from "./connectorCatalog.js";

const grokModels = [
  ["grok-4.5", "Grok 4.5"],
  ["grok-4.6", "Grok 4.6"],
  ["grok-4.7", "Grok 4.7"],
];

function codexLabel(model) {
  const name = model.display_name || model.name || modelIdOf(model).split("/").at(-1);
  return name.replace(/^gpt-(\d+(?:\.\d+)?)[- ]([a-z])/i,
    (_, version, first) => "GPT-" + version + " " + first.toUpperCase());
}

export function headerProviders(connectors) {
  return ["xai", "codex", "openai-compatible"]
    .map((id) => connectorById(connectors, id))
    .filter((connector) => connector && connectorAuthenticated(connector)
      && (connectorIdOf(connector) !== "openai-compatible" || Boolean(connector.endpoint?.base_url)));
}

export function headerModelGroups(connectors, models) {
  return headerProviders(connectors).map((connector) => {
    const id = connectorIdOf(connector);
    const available = models.filter((model) => modelConnectorId(model) === id
      && model.selectable !== false && !model.configured_fallback);
    const choices = id === "xai"
      ? grokModels.flatMap(([slug, label]) => {
        const model = available.find((row) => modelIdOf(row) === slug)
          || available.find((row) => modelIdOf(row).split("/").at(-1) === slug);
        return model ? [{ id: modelIdOf(model), label }] : [];
      })
      : available.map((row) => ({ id: modelIdOf(row), label: id === "codex" ? codexLabel(row) : modelLabel(row) }));
    return { connector, id, choices };
  }).filter((group) => group.choices.length > 0);
}

export function gameSpeedOptions(binding, models, current) {
  const available = reasoningModel(binding, models)?.supported_speeds;
  const options = ["standard", ...["fast", "ultrafast"].filter(speed => available?.includes(speed))];
  return { options, value: options.includes(current) ? current : "standard" };
}
