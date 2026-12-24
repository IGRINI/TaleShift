const services = ["embedder", "reranker", "stt", "tts", "image"];

function componentState(key, component, status) {
  if (!component?.enabled) return ["off", "off"];
  const worker = ["voicestudio", "omnivoice"].includes(component.provider) && component.voicestudio_state;
  if (component.error || component.available === false || ["failed", "startup_failed", "missing"].includes(worker)) {
    return ["error", "failed"];
  }
  if (worker === "idle") return ["ok", "idle"];
  if (worker === "busy") return ["warn", "busy"];
  if (key === "image" && status.image_generating > 0) return ["warn", "drawing"];
  if (component.up || worker === "ready") return ["ok", "ready"];
  if (status.state === "failed") return ["error", "failed"];
  if (status.state === "unavailable") return ["warn", "unavailable"];
  return ["warn", component.runtime_ready ? "warming" : "loading"];
}

export function headerStatus(connectorLevel, status) {
  const available = status && status.enabled !== false;
  const components = status?.components;
  const rows = components && Object.keys(components).length ? services.map(key => {
    const component = components[key];
    const [level, state] = componentState(key, component, status);
    return { key, level, state, component };
  }) : [];
  const levels = rows.map(row => row.level);
  if (available) {
    if (status.state === "failed") levels.push("error");
    else if (!status.ready || status.state === "unavailable" || status.image_generating > 0) levels.push("warn");
  }
  const level = connectorLevel === "error" || levels.includes("error") ? "error"
    : connectorLevel === "warn" || levels.includes("warn") ? "warn"
    : connectorLevel || "off";
  return { level, rows };
}
