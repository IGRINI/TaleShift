import { sceneInventory } from "./sceneInventory.js";

export const equipmentSlots = [
  "main_hand", "off_hand", "both_hands", "head", "amulet", "body", "gloves", "legs",
  "feet", "ring_1", "ring_2", "back", "shirt",
];

export const handSlots = ["main_hand", "off_hand", "both_hands"];

export function itemName(entry) {
  return typeof entry === "string" ? entry.split(" — ", 1)[0].trim() : "";
}

export function slotEntries(slots) {
  return Object.fromEntries(equipmentSlots.flatMap(slot => {
    const item = itemName(slots?.[slot]);
    return item ? [[slot, item]] : [];
  }));
}

export function occupiedSlots(slots, slot) {
  const keys = [slot];
  if (slot === "both_hands") keys.push("main_hand", "off_hand");
  if (slot === "main_hand" || slot === "off_hand") keys.push("both_hands");
  return keys.filter(key => slots[key]);
}

export function equippedItems(pc) {
  const { items } = sceneInventory(pc.equipment, {});
  const worn = slotEntries(pc.equipment_slots);
  const rows = new Map(items.map(item => [item.name.toLowerCase(), item]));
  const slots = {};
  for (const [slot, name] of Object.entries(worn)) {
    const key = name.toLowerCase();
    if (Array.isArray(pc.equipment) && !rows.has(key)) continue;
    slots[slot] = rows.get(key) || { name };
    rows.delete(key);
  }
  return { slots, other: [...rows.values()] };
}

export function equipChoices(pc, equipped, other = []) {
  const { items } = sceneInventory(pc.inventory, pc.wallet);
  const goods = new Map((pc.goods || []).map(g => [g.name, g]));
  const choices = items.flatMap(({ name }) => {
    const options = goods.get(name)?.equip_slots ?? pc.equipment_choices?.[name];
    if (!Array.isArray(options)) return [{ name, slots: equipmentSlots, unknown: true }];
    const slots = options.filter(slot => equipmentSlots.includes(slot));
    return slots.length ? [{ name, slots }] : [];
  }).sort((a, b) => Number(!!a.unknown) - Number(!!b.unknown));
  for (const hand of handSlots) {
    const name = equipped[hand]?.name;
    if (!name) continue;
    const allowed = goods.get(name)?.equip_slots ?? pc.equipment_choices?.[name] ?? handSlots;
    const slots = handSlots.filter(slot => slot !== hand && allowed.includes(slot));
    if (slots.length) choices.push({ name, slots, grip: true });
  }
  for (const { name } of other) {
    choices.push({ name, slots: equipmentSlots, unknown: true, assign: true });
  }
  return choices;
}
