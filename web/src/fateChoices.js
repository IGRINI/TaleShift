const SHIFTS = { mild: 2, physical_mild: 2, mental_mild: 2, moderate: 4, severe: 6 };

export function harmSlots(pc, track) {
  const skill = track === "mental" ? "Will" : "Physique";
  const slots = ["mild", "moderate", "severe"];
  if ((pc.skills?.[skill] ?? 0) >= 5) slots.splice(1, 0, track + "_mild");
  return slots.map((id) => ({ id, shifts: SHIFTS[id], occupied: pc.consequences?.[id]?.label || "" }));
}

export function harmChoice(check, pc, stress, wounds) {
  const track = pc[check.track];
  const maxStress = Math.min(check.hit, Math.max(0, track.max - track.used));
  const consequences = [];
  let covered = stress;
  let valid = Number.isInteger(stress) && stress >= 0 && stress <= maxStress;
  for (const { id, shifts, occupied } of harmSlots(pc, check.track)) {
    const name = wounds[id]?.trim();
    if (!name) continue;
    if (occupied || covered >= check.hit) valid = false;
    consequences.push({ severity: id, name });
    covered += shifts;
  }
  return { maxStress, consequences, valid: valid && covered >= check.hit };
}

export function zonePreview(check, conflict) {
  if (!check.targets?.length || !conflict) return null;
  const targets = check.targets;
  return { zone: conflict.zones?.[targets[0]], targets,
    allies: targets.filter((id) => conflict.sides?.[id] && conflict.sides[id] === conflict.sides.player) };
}

export function outcomeOptions(check) {
  if (Array.isArray(check.conclude_choices)) return check.conclude_choices;
  if (check.action === "overcome" && check.shifts === 0) return check.minor_cost ? ["boost", "cost"] : ["boost"];
  if (check.action === "overcome" && check.shifts < 0 && check.major_cost) return ["default", "cost"];
  if (check.action === "attack" && check.actor === "player" && check.shifts >= 3) return ["default", "reduce_hit"];
  return ["default"];
}
