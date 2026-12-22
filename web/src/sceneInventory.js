export const coinTiers = ["platinum", "gold", "silver", "bronze"];

const currencies = new Map();
const plurals = new Intl.PluralRules("ru");

function register(one, few = one, many = few, aliases = []) {
  const forms = { one, few, many };
  for (const name of [one, few, many, ...aliases]) currencies.set(name, forms);
}

register("грош", "гроша", "грошей", ["гроши"]);
register("монета", "монеты", "монет");
for (const stem of ["медн", "серебрян", "золот", "платинов"]) {
  const single = stem === "золот" ? "золотой" : stem + "ый";
  register(single, stem + "ых", stem + "ых", [stem + "ые"]);
  register(single + " грош", stem + "ых гроша", stem + "ых грошей", [stem + "ые гроши"]);
  register(stem + "ая монета", stem + "ые монеты", stem + "ых монет", [stem + "ых монеты"]);
}

register("медяк", "медяка", "медяков");
register("серебряник", "серебряника", "серебряников");
register("кредит", "кредита", "кредитов");
register("рубль", "рубля", "рублей");
register("доллар", "доллара", "долларов");
register("крона", "кроны", "крон");
register("дукат", "дуката", "дукатов");
for (const metal of ["", "copper ", "silver ", "gold ", "platinum ", "electrum "]) {
  register(metal + "coin", metal + "coins");
  if (metal) register(metal + "piece", metal + "pieces");
}
for (const unit of ["credit", "dollar", "ruble", "crown", "ducat"]) register(unit, unit + "s");
for (const unit of ["зм", "см", "мм", "пм", "эм", "gp", "sp", "cp", "pp", "ep", "gold", "silver", "copper", "₽", "$", "€"]) {
  register(unit);
}

function parseAmount(text) {
  const match = /^(\d+|\d{1,3}(?: \d{3})+)\s*([^\d]+)$/u.exec(text.replace(/^([$€₽])\s*(\d+)$/, "$2 $1"));
  if (!match) return null;
  const amount = Number(match[1].replaceAll(" ", ""));
  const unit = currencies.get(match[2].trim());
  return unit && Number.isSafeInteger(amount) ? { amount, unit } : null;
}

function moneyIn(name, description) {
  const label = currencies.get(name.toLowerCase());
  if (label && /^\d+$/.test(description)) {
    const amount = Number(description);
    if (Number.isSafeInteger(amount)) return [{ amount, unit: label }];
  }
  const text = /^(кошел[её]к|кошель|деньги|монеты|wallet|purse|money|coins)$/iu.test(name) ? description : name;
  const parts = text.toLowerCase().replace(/\s+/gu, " ").replace(/^(?:кошелёк|кошелек|кошель|деньги|wallet|purse|money):\s*/u, "")
    .split(/,\s+|;\s*| и | and /u).map(parseAmount);
  return parts.every(Boolean) ? parts : [];
}

export function sceneInventory(inventory, wallet) {
  const items = [];
  const balances = new Map();
  for (const entry of Array.isArray(inventory) ? inventory : []) {
    if (typeof entry !== "string" || !entry.trim()) continue;
    const text = entry.trim();
    const split = text.indexOf(" — ");
    const name = split < 0 ? text : text.slice(0, split).trim();
    const description = split < 0 ? "" : text.slice(split + 3).trim();
    const sums = wallet ? [] : moneyIn(name, description);
    if (!sums.length) items.push({ name, description });
    for (const { unit, amount } of sums) {
      balances.set(unit, (balances.get(unit) || 0) + amount);
    }
  }
  const money = Array.from(balances, ([unit, amount]) => {
    const form = /[а-яё]/u.test(unit.one) ? plurals.select(amount) : amount === 1 ? "one" : "many";
    return `${amount} ${unit[form]}`;
  });
  return { items, money };
}
