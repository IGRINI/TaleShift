import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { createInstance } from "i18next";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { I18nextProvider } from "react-i18next";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const en = {};
const ru = {};
for (const name of ["game", "studio", "narrative", "atlas"]) {
  en[name] = JSON.parse(await readFile(new URL(`../src/locales/en/${name}.json`, import.meta.url), "utf8"));
  ru[name] = JSON.parse(await readFile(new URL(`../src/locales/ru/${name}.json`, import.meta.url), "utf8"));
}
const i18n = createInstance();
await i18n.init({ lng: "en", resources: { en, ru }, interpolation: { escapeValue: false } });
const vite = await createServer({
  root,
  configFile: false,
  server: { middlewareMode: true, hmr: false, watch: null },
  optimizeDeps: { noDiscovery: true },
});
const load = async name => (await vite.ssrLoadModule(`/src/components/${name}.jsx`)).default;
const [Panel, Sheet, Detail, Quests, Reputation, { SkillGain, SkillXpCard, NarrativeSkills }, { default: Journal, CheckList }] = await Promise.all([
  load("ScenePanel"), load("CharacterSheet"), load("WorldDetailModal"), load("QuestJournal"), load("ReputationJournal"),
  vite.ssrLoadModule("/src/components/NarrativeSkills.jsx"),
  vite.ssrLoadModule("/src/components/NarrativeJournal.jsx"),
]).finally(() => vite.close());

function render(component, props) {
  return renderToStaticMarkup(createElement(I18nextProvider, { i18n }, createElement(component, props)));
}

test("reputation distinguishes a faction's trust from notoriety in the current state", () => {
  const reputation = {
    current_state_id: "state_2",
    factions: [{ id: "guild_1", name: "Rangers", standing: 67, tier: "honored", contract_percent: 20 }],
    states: [
      { id: "state_1", name: "Islands", standing: 0, fame: 1, tier: "neutral" },
      { id: "state_2", name: "Crown", standing: -61, fame: 89, tier: "hunted" },
    ],
    recent: [
      { reason: "Defied a decree", faction_id: "guild_1", delta: 7, state_id: "state_2", state_delta: -8, fame_delta: 9 },
      { reason: "Took an oath", faction_id: "guild_1", delta: 4 },
    ],
  };
  const html = render(Reputation, { reputation, onShowMap: () => {} });
  assert.match(html, /Rangers.*Honored.*\+67.*\+20%/);
  assert.match(html, /Crown.*You are here.*Hunted.*Standing.*-61.*Fame.*89.*pursue.*Islands/);
  assert.match(html, /Defied a decree.*Rangers.*\+7.*Crown.*-8.*Fame \+9.*Took an oath.*World map/);
  assert.doesNotMatch(html, /guild_1|state_1|state_2|undefined/);
  assert.equal(reputation.states[0].name, "Islands");
});

test("a faction can bar contracts without a known state, including in the Russian mini rail", () => {
  assert.equal(render(Reputation, {}), "");
  const reputation = { factions: [{ id: "guild", name: "Дозор", tier: "hunted", standing: -80, contract_percent: 0 }] };
  const html = renderToStaticMarkup(createElement(I18nextProvider, { i18n: i18n.cloneInstance({ lng: "ru" }) },
    createElement(Reputation, { compact: true, reputation, onShowMap: () => {} })));
  assert.match(html, /class="icon-btn".*aria-label="Репутация".*Дозор.*Преследование.*-80.*заказы недоступны/);
  assert.doesNotMatch(html, /Карта мира|Государства|0% к базовой оплате|undefined/);
});

test("a deed still names a faction at maximum standing when only local fame changes", () => {
  const html = render(Reputation, { reputation: {
    factions: [{ id: "guild", name: "Guard", tier: "honored", standing: 100, contract_percent: 20 }],
    states: [{ id: "valley", name: "Vale", tier: "neutral", standing: 0, fame: 23 }],
    recent: [{ reason: "Saved a bridge", faction_id: "guild", delta: 0, state_id: "valley", state_delta: 0, fame_delta: 4 }],
  } });
  assert.match(html, /Saved a bridge.*Guard.*No change.*Vale.*Fame \+4/);
});

test("one shield opens reputation first and still offers government when the land is uncharted", () => {
  const html = render(Reputation, { compact: true, politics: {}, reputation: {} });
  assert.equal((html.match(/aria-haspopup="dialog"/g) || []).length, 1);
  assert.match(html, /aria-pressed="true">Reputation.*aria-pressed="false">Government &amp; houses/);
  assert.match(render(Reputation, { politics: {} }), /Ask locals/);
});

test("government and house ledgers show the current realm, known family, diplomacy, fiefs and news", () => {
  const politics = {
    current_state_id: "realm_2", current_estate_id: "estate_0",
    governments: [
      { id: "realm_1", name: "The Isles", form: "council", council: "Harbor council" },
      { id: "realm_2", name: "The Ridge", form: "monarchy", capital: "Stonewall", ruler_id: "crown_0",
        succession: "By seniority", heirs: ["child_0", "hidden_1"], council: "The Nine", army: 0, treasury: 73,
        offices: [{ title: "Marshal", person_id: "player" }], laws: ["Ban on private levies"] },
    ],
    houses: [
      { id: "house_0", name: "Lions", state_id: "realm_2", head_id: "crown_0", arms: "Owl on scarlet beneath a crescent",
        blazon: { emblem: "Owl", field: "scarlet", trim: 5 },
        motto: "Look up", tradition: "Hospitality", goal: "Keep the passes", seat: "The Peak",
        wealth: 35, army: 20, influence: 56, standing: -14 },
      { id: "house_1", name: "Rooks", state_id: "realm_2", overlord_id: "house_0", head_id: "player" },
    ],
    people: [
      { id: "player", name: "Nina", house_id: "house_1", title: "Countess" },
      { id: "crown_0", name: "Ada", title: "Queen", house_id: "house_0", parents: ["elder_0", "hidden_2"] },
      { id: "child_0", name: "Bert", parents: ["crown_0"], house_id: "house_0" },
      { id: "elder_0", name: "Ed", alive: false }, { id: "mate_0", name: "Finn", spouse_id: "crown_0" },
    ],
    estates: [
      { id: "estate_0", name: "East Gate", state_id: "realm_2", holder_id: "player", title: "County", hex: { x: 0, y: 7 } },
      { id: "estate_1", name: "West Gate", state_id: "realm_2", house_id: "house_1" },
    ],
    relations: [{ a: "realm_1", b: "realm_2", status: "war" }, { a: "house_0", b: "house_1", status: "rivalry" }],
    events: [{ day: 8, text: "Armistice talks begin" }, { day: 2, text: "A levy is called" }],
  };
  const html = render(Reputation, { politics, onShowMap: () => {} });
  assert.match(html, /Your titles and holdings.*Countess.*Marshal.*East Gate.*Show East Gate on the map.*0, 7/);
  assert.doesNotMatch(html.slice(0, html.indexOf("politics-card")), /West Gate/);
  assert.match(html, /The Ridge.*You are here.*Monarchy.*Capital.*Stonewall.*Queen.*Ada.*By seniority.*Bert.*The Nine/);
  assert.match(html, /Army.*>0<.*Treasury.*73.*Ban on private levies.*The Isles.*War/);
  assert.match(html, /Lions.*Look up.*Wealth.*35.*Influence.*56.*-14.*Owl on scarlet.*The Peak.*Vassals.*Rooks.*Rivalry.*Overlord.*Lions/);
  assert.match(html, /fill="#992938"/);
  assert.match(html, /Parents.*Ed.*Deceased.*Ada.*Spouse.*Finn.*Children.*Bert/);
  assert.match(html, /Day 8.*Armistice talks begin.*Day 2.*A levy is called/);
  assert.doesNotMatch(html, /hidden_|realm_|house_|estate_|crown_|mate_|undefined|Harbor council|Show West Gate on the map/);
});

test("the Russian political view localizes government and relation names and handles unknown people", () => {
  const politics = {
    governments: [{ id: "g1", name: "Союз", form: "confederation", ruler_id: "hidden" },
      { id: "g2", name: "Дол", form: "republic" }],
    relations: [{ a: "g1", b: "g2", status: "peace" }],
  };
  const html = renderToStaticMarkup(createElement(I18nextProvider, { i18n: i18n.cloneInstance({ lng: "ru" }) },
    createElement(Reputation, { politics, compact: true })));
  assert.match(html, /Власть и роды.*Конфедерация.*Дипломатия.*Дол.*Мир/);
  assert.doesNotMatch(html, />hidden<|политика\.|politics\.|undefined|Родословная/);
});

test("monetary quests disclose the signed modifier already included in the reward", () => {
  const quest = { id: "run", title: "Run", status: "offered", difficulty: "easy", objectives: [], reward_coins: { silver: 9 } };
  const journal = overrides => render(Quests, { quests: [{ ...quest, ...overrides }] });
  assert.match(journal({ contract_percent: -10 }), /Silver coin: 9.*-10% of base pay, included in reward/);
  assert.match(journal({ contract_percent: 20 }), /\+20% of base pay/);
  assert.doesNotMatch(journal({ contract_percent: 0 }), /base pay/);
  assert.doesNotMatch(journal({ reward_coins: null, reward: "Ring", contract_percent: 10 }), /base pay/);
  assert.match(journal({ faction_id: "guild", discreet: true }), /Confidential.*Only the faction/);
  assert.doesNotMatch(journal({ faction_id: "guild" }), /Confidential/);
});

test("the collapsed check journal shows a count only when history is available", () => {
  assert.equal(render(Journal, { state: { history: [] } }), "");
  const html = render(Journal, { state: { history: [{ id: "one", intent: "Reach the pier" }] } });
  assert.match(html, /aria-expanded="false".*Why it happened.*check-count">1/);
  assert.doesNotMatch(html, /Reach the pier/);
});

test("the Mini rail check button keeps the journal name accessible and only shows the count", () => {
  const state = { history: [{ id: "one" }, { id: "two" }] };
  const html = render(Journal, { state, compact: true });
  assert.match(html, /aria-label="Why it happened · 2"/);
  assert.match(html, /class="check-count">2<\/span>/);
  assert.doesNotMatch(html, />Why it happened</);
  assert.equal(render(Journal, { state: { history: [] }, compact: true }), "");
});

test("checks show the latest explanation first and only the ratings disclosed by the game", () => {
  const html = render(CheckList, {
    playerName: "Lena", npcs: [{ id: "guard_id", label: "Watchman" }],
    history: [
      { id: "one", turn: 1, outcome: "partial", intent: "Reach the pier", approach: "Walk" },
      { id: "two", turn: 2, outcome: "stalemate", intent: "Get past", approach: "Dodge",
        assessment: {
          actor: { actor: "player", ability: "dex", ability_score: 12, skill: "sail", training: 0, factors: ["Rain"] },
          opposition: { actor: "guard_id", ability: "str", skill: "grapple" },
        }, consequences: [{ text: "The way is blocked." }] },
    ],
  });
  assert.match(html, /aria-expanded="true".*Get past.*Dodge.*Lena.*Dexterity 12 · sail 0.*Rain.*Watchman.*Strength · grapple.*The way is blocked/);
  assert.match(html, /aria-expanded="false".*Reach the pier/);
  assert.doesNotMatch(html, /guard_id|Walk|undefined|null/);
});

test("the journal separates a creature’s roll from the defending player's result", () => {
  const exchanges = [{ creature_id: "wyrm", counter_due: true, player_at_risk: true }];
  const creatures = [{ id: "wyrm", name: "Slate drake" }];
  assert.match(render(Journal, { state: { history: [], exchanges } }), /In combat/);
  const html = render(CheckList, {
    creatures, exchanges, playerName: "Pilot",
    history: [{ id: "one", actor: "wyrm", opponent: "player", outcome: "failure",
      assessment: {
        actor: { actor: "wyrm", ability: "str" },
        opposition: { actor: "player", skill: "wind", training: 53, training_bonus: 20, score: 23 },
      } }],
  });
  assert.match(html, /Slate drake.*could take you out.*data-outcome="success">Defense held.*wind 53 · Skill bonus \+20 · Total 23/);
  assert.doesNotMatch(html, /wyrm|undefined|null/);
});

test("the character sheet shows used concentration and maintained effects without internal ids", () => {
  const html = render(Sheet, { narrativeSheet: { name: "Pilot", skills: {}, concentration: {
    used: 1, capacity: 3, available: 2, effects: [{ id: "focus_12_1", name: "Wind shield", cost: 1 }],
  } } });
  assert.match(html, /Concentration.*2 available.*Wind shield · 1/);
  assert.doesNotMatch(html, /focus_12_1/);
});

test("the hero comes first and only the location detail displays scene art", () => {
  const scene = { title: "Lighthouse", image_url: "/moment.png", base_image_url: "/shore.png" };
  const html = render(Panel, {
    scene,
    playerCharacter: { name: "Courier", portrait_url: "/hero.png" },
    onIllustrateMoment: () => {},
  });
  assert.match(html, /src="\/hero.png".*scene-location.*Lighthouse.*Illustrate this moment/);
  assert.doesNotMatch(html, /moment\.png|shore\.png/);
  const detail = render(Detail, { kind: "scene", scene });
  assert.match(detail, /Moment<.*Location<.*src="\/moment.png"/);
});

test("the character and nearby cast remain readable before any pictures arrive", () => {
  const html = render(Panel, {
    scene: { title: "Pier", present_npcs: ["sailor"], creatures: [{ id: "wolf", name: "Grey wolf" }] },
    playerCharacter: { name: "Courier", condition: "Wounded" },
    npcs: [{ id: "sailor", name: "Boatman" }, { id: "other", name: "Offscreen" }],
  });
  assert.match(html, /Courier.*Wounded.*Character sheet.*Boatman.*Grey wolf/);
  assert.doesNotMatch(html, /Offscreen|<img|Illustrate this moment/);
});

test("wallet balances use the engine's denominations on the scene and hero sheet", () => {
  const pc = { name: "Courier", wallet: { platinum: 0, gold: 0, silver: 1, bronze: 1 }, inventory: ["Letter"] };
  for (const html of [render(Panel, { playerCharacter: pc }), render(Sheet, { pc })]) {
    assert.match(html, /aria-label="Platinum coin: 0".*Gold coin: 0.*Silver coin: 1.*Bronze coin: 1/);
    assert.equal(html.match(/class="coin-icon"/g).length, 4);
    assert.match(html, />1<svg class="coin-icon"/);
    assert.doesNotMatch(html, />Silver coin</);
  }
});

test("the wallet is the first row inside the inventory below the quest journal", () => {
  const html = render(Panel, {
    playerCharacter: { name: "Courier", inventory: ["3 gp", "Letter — sealed", "5 gp"] },
    children: createElement("section", null, "Find the bell"),
  });
  assert.match(html, /Character sheet.*Find the bell.*scene-inventory.*Inventory.*<\/summary><span class="scene-wallet.*8 gp.*<ul>.*Letter.*sealed/);
  assert.doesNotMatch(html, /3 gp|5 gp|scene-wallet.*Character sheet/);
});

test("the narrative sheet shows specialties and techniques but hides facts for other readers", () => {
  const html = render(Sheet, {
    pc: { name: "Courier", inventory: ["Letter"], equipment: ["Coat"], background: "Island courier" },
    narrativeSheet: {
      skills: { sail: 4 }, specialties: { sail: "Navigation" },
      techniques: [{ name: "Tide reading", effect: "Spot safe passages" }],
      facts: [{ text: "Knows the coast" }, { text: "Hidden reef", readers: ["gm"] }],
    },
  });
  assert.match(html, /Coat.*Navigation.*Tide reading.*Spot safe passages/);
  assert.match(html, /sheet-sections.*Inventory.*Letter.*Biography.*Island courier.*Established facts.*Knows the coast/);
  assert.doesNotMatch(html, /Hidden reef/);
});

test("the equipment section separates worn gear from inventory and shows occupied hands once", () => {
  const pc = {
    name: "Ranger", inventory: ["Gloves of ice"],
    equipment: ["Longbow — yew", "Signet", "Silver band", "Compass"],
    equipment_slots: { both_hands: "Longbow", ring_1: "Signet", ring_2: "Silver band" },
  };
  const html = render(Sheet, {pc, onEquipmentTurn: () => {}});
  assert.match(html, /Worn and wielded.*Change.*Both hands.*Longbow.*yew.*Helmet.*Gloves.*Ring 1.*Signet.*Ring 2.*Silver band.*Other gear.*Compass.*Inventory.*Gloves of ice/);
  assert.doesNotMatch(html, /Main hand|Off hand/);
  assert.equal(html.match(/Longbow/g).length, 1);
  const panel = render(Panel, { playerCharacter: {...pc, goods:[{id:"g",name:"Longbow",location:"equipment"}]} });
  assert.match(panel, /scene-inventory.*Gloves of ice/);
  assert.doesNotMatch(panel, /Longbow/);
  const preview = render(Sheet, {pc});
  assert.doesNotMatch(preview, /Stow in inventory|gear-toggle/);
  assert.match(render(Sheet, {pc:{name:"Mage"}}), /Main hand.*Off hand.*Helmet.*Amulet.*Body.*Gloves.*Legs.*Ring 1.*Ring 2/);
});

test("the sheet skips absent sections and facts for other readers", () => {
  const html = render(Sheet, {
    narrativeSheet: { name: "Courier", inventory: ["Letter"], facts: [{ text: "Hidden reef", readers: ["gm"] }] },
  });
  assert.match(html, /sheet-sections.*Inventory.*Letter/);
  assert.doesNotMatch(html, /Biography|Established facts|Hidden reef/);
});

test("the DnD sheet preserves zero HP, signed bonuses and spell details", () => {
  const html = render(Sheet, {
    pc: {
      name: "Ranger", hp: { current: 0, max: 22 }, abilities: { DEX: 16, STR: 8 },
      skills: { stealth: 5 }, saving_throws: { STR: -1 },
      spells: [{ name: "Fog Cloud", level: 1, effect: "Obscure the pier" }], concentration: "Fog Cloud",
    },
  });
  assert.match(html, /0 \/ 22/);
  assert.match(html, /Strength.*Dexterity/);
  assert.match(html, /Stealth.*\+5/);
  assert.match(html, /-1.*Fog Cloud.*Obscure the pier/);
});

test("school progress keeps the skill name, nests exercises and announces mastery with the exact turn", () => {
  const gain = { skill: "air magic", previous_rank: 19, rank: 20, evolved: true, max_rank: 70, stage: "advanced", turn: 32, day: 2, time: "15:10" };
  const html = render(Sheet, { narrativeSheet: {
    skills: { "air magic": 20, fencing: 4 },
    skill_progress: { "air magic": { last_gain: gain }, fencing: { practice_turns: 2, needed: 3 } },
    specialties: { fencing: "Distance control" },
    techniques: [
      { name: "Gust", school: "air magic", effect: "Move a leaf" },
      { name: "Wind letter", school: "air magic", effect: "Carry a message", unique: true },
    ],
  } });
  assert.match(html, /Advanced air magic.*Skill evolved 19 → 20 · Turn 32 · Day 2, 15:10/);
  assert.match(html, /<details><summary>Applications · 1.*Gust.*<\/details>.*Fencing.*2 of 3.*Distance control/);
  assert.match(html, /Techniques.*Wind letter.*Carry a message/);
  assert.equal(html.match(/Gust/g).length, 1);
  assert.match(render(SkillGain, { gain }), /Skill evolved.*Advanced air magic.*Turn 32 · Day 2, 15:10.*19 → 20\/70/);
});

test("Russian magic titles and gain history follow the same discipline", () => {
  const russian = i18n.cloneInstance({ lng: "ru" });
  const renderRu = (component, props) => renderToStaticMarkup(createElement(I18nextProvider, { i18n: russian }, createElement(component, props)));
  const sheet = { skills: { "огненные чары": 1, "магия воздуха": 10 },
    skill_progress: { "огненные чары": { discipline: "магия огня", practice_turns: 1, needed: 3, xp: 17.5, xp_per_level: 30, xp_multiplier: 2 } } };
  assert.match(renderRu(NarrativeSkills, { sheet }), /Основы магии огня.*1 из 3 · 17.5\/30 опыта · Опыт ×2.*Магия воздуха/);
  const gain = { skill: "магия воздуха", previous_rank: 0, rank: 1, turn: 7, day: 1, time: "21:15" };
  assert.match(renderRu(SkillGain, { gain }), /Навык повышен.*Основы магии воздуха.*Ход 7 · День 1, 21:15.*0 → 1\/10/);
});

test("resource recovery and divine mastery have distinct displays", () => {
  const html = render(Sheet, { narrativeSheet: {
    skills: { ward: 70 }, skill_types: { ward: "hybrid" },
    resources: { mana: { current: 0, maximum: 101, recovery_per_hour: 12.625 } },
    skill_progress: { ward: { stage: "divine", stage_level: 10 } },
  } });
  assert.match(html, /Mana.*0.*101.*Recovery.*12.63.*Ward · Divine.*10.*Hybrid/);
  assert.doesNotMatch(html, /Practice toward/);
});

test("mana and stamina stay together above skills even with a separate techniques column", () => {
  const html = render(Sheet, { narrativeSheet: {
    skills: { wind: 4 },
    techniques: [{ name: "Wind whisper", school: "wind", unique: true }],
    resources: {
      stamina: { current: 113, maximum: 113, recovery_per_hour: 113 },
      mana: { current: 9900, maximum: 10100, recovery_per_hour: 1262.5 },
    },
  } });
  assert.match(html, /sheet-resources.*Mana.*9900.*10100.*Stamina.*113.*sheet-columns.*Wind whisper/);
  assert.equal(html.match(/<meter /g).length, 2);
  assert.doesNotMatch(render(Sheet, { narrativeSheet: { skills: {} } }), /sheet-resources/);
});

test("a new combined school explains the fusion and distinguishes casting rank from progress", () => {
  const parents = [{ skill: "air magic", rank: 53 }, { skill: "earth magic", rank: 29 }];
  const row = { skill: "lightning magic", rank: 0, stage: "basic", parents, effective_rank: 17,
    max_spell_power: "major", xp: 3, xp_earned: 3, xp_per_level: 30, discovered: true };
  assert.match(render(SkillXpCard, { awards: [row] }), /School discovered.*air magic \+ earth magic/);
  const sheet = { skills: { "lightning magic": 0 }, skill_progress: { "lightning magic": row } };
  assert.match(render(NarrativeSkills, { sheet }), /air magic \(53\) \+ earth magic \(29\).*Casting rank 17\/70.*major/);
  row.effective_rank = null;
  assert.match(render(NarrativeSkills, { sheet }), /Train all parent schools first/);
});

test("experience card localizes fractional awards and shows level rollover and mastery", () => {
  const awards = [
    { skill: "фехтование", skill_type: "physical", xp_earned: 2.2, xp: 2.2, xp_per_level: 30, previous_rank: 5, rank: 5 },
    { skill: "магия воздуха", stage: "standard", xp_earned: 45, xp: 15, xp_per_level: 90, previous_rank: 9, rank: 10 },
    { skill: "логика", stage: "divine", xp_earned: 10, xp: 0, xp_per_level: 21870, rank: 70, previous_rank: 69, max_rank: 70 },
  ];
  const html = renderToStaticMarkup(createElement(I18nextProvider, { i18n: i18n.cloneInstance({ lng: "ru" }) },
    createElement(SkillXpCard, { awards })));
  assert.equal(html.match(/role="progressbar"/g).length, 3);
  assert.match(html, /Фехтование.*Ур. 5.*\+2,2 XP.*2,2 \/ 30/);
  assert.match(html, /Магия воздуха.*Ур. 9 → 10.*aria-valuemax="90" aria-valuenow="15"/);
  assert.match(html, /Ур. 69 → 70.*aria-valuenow="21870".*Макс. уровень/);
  assert.match(render(SkillXpCard, { awards }), /Lv. 5.*\+2.2 XP.*2.2 \/ 30/);
});
