import { connectorAuthenticated, connectorById, connectorIdOf, modelConnectorId, modelIdOf, modelLabel } from "./connectorCatalog.js";

const cloudModels = {
  xai: [
    ["grok-4.5", "Grok 4.5"],
    ["grok-4.6", "Grok 4.6"],
    ["grok-4.7", "Grok 4.7"],
  ],
  codex: [
    ["gpt-6.1-terra", "GPT-6.1 Terra"],
    ["gpt-6.2-sol", "GPT-6.2 Sol"],
    ["gpt-6.2-astra", "GPT-6.2 Astra"],
  ],
};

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
    const choices = cloudModels[id]
      ? cloudModels[id].flatMap(([slug, label]) => {
        const model = available.find((row) => modelIdOf(row) === slug)
          || available.find((row) => modelIdOf(row).split("/").at(-1) === slug);
        return model ? [{ id: modelIdOf(model), label }] : [];
      })
      : available.map((row) => ({ id: modelIdOf(row), label: modelLabel(row) }));
    return { connector, id, choices };
  }).filter((group) => group.choices.length > 0);
}
