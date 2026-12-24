export function questHex(quest) {
  return quest.map_hex ?? quest.destination_hex ?? quest.travel_hex;
}

export function questMarkers(quests, tiles) {
  const markers = new Map();
  for (const quest of quests) {
    if (quest.status !== "active" && quest.status !== "offered") continue;
    const hex = questHex(quest);
    if (!hex) continue;
    const key = hex.x + "," + hex.y;
    if (!tiles.has(key)) continue;
    if (!markers.has(key)) markers.set(key, { hex, quests: [] });
    markers.get(key).quests.push(quest);
  }
  return Array.from(markers.values());
}
