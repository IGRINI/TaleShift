export const maxCreatureStrength = 15;
export const registryColumns = ["name", "creature_type", "size", "strength", "aggression", "loot_type", "loot_quality"];
export const initialSort = { key: "strength", descending: true };

export function registryTypes(rows) {
  const counts = new Map();
  for (const { creature_type: type } of rows) {
    if (type) counts.set(type, (counts.get(type) || 0) + 1);
  }
  return [...counts].sort((a, b) => b[1] - a[1]);
}

export function registryRows(rows, type, { key, descending }, language, label) {
  const collator = new Intl.Collator(language, { numeric: true, sensitivity: "base" });
  const result = rows.filter(row => !type || row.creature_type === type);
  const values = new Map(result.map(row => [row, label(row, key)]));
  return result.sort((a, b) => {
    const x = values.get(a), y = values.get(b);
    if ((x == null) !== (y == null)) return x == null ? 1 : -1;
    const comparison = typeof x === "number" ? x - y : collator.compare(x, y);
    return (descending ? -comparison : comparison) || collator.compare(a.name, b.name);
  });
}
