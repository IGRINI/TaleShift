const defaults = [{ id: "walk" }, { id: "run" }];

export function movementOptions(character) {
  return character?.movement_modes?.length ? character.movement_modes : defaults;
}

export function movementLabel(t, mode) {
  if (mode.id.startsWith("movement.")) return mode.transport;
  return [t("travel." + mode.id), mode.transport].filter(Boolean).join(" · ");
}

export function selectedMovement(options, choice) {
  return options.find(mode => mode.id === choice) || options[0];
}

export function atlasCommand(t, trip, landing) {
  const { origin, destination, mode, transport } = trip;
  const label = t(landing ? "travel.flyTo" : "travel.action", {
    ...destination, method: movementLabel(t, { id: mode, transport }), name: landing?.name,
  });
  return "/atlas " + JSON.stringify({ origin, destination, mode, landing_place_id: landing?.place_id, label });
}
