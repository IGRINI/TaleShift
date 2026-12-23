export function offscreenGroups(scene, roster) {
  const present = new Set(scene?.present_npcs || []);
  const grouped = Array.isArray(scene?.npc_hex_groups);
  const groups = grouped ? scene.npc_hex_groups : [{ rows: scene?.npc_whereabouts }];
  const result = [];
  for (const group of groups) {
    const members = [];
    for (const npc of roster) {
      if (present.has(npc.id)) continue;
      const row = group.rows?.[npc.id];
      if (!row || (!grouped && (!row.status || row.status === "unknown") && !row.location_name && !row.details)) continue;
      members.push({ npc, row });
    }
    if (members.length) result.push({ ...group, grouped, members });
  }
  return result;
}
