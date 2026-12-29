import CoinBalance from "./CoinBalance.jsx";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { playerCanReadFact } from "../narrativeVisibility.js";
import CharacterReference from "./CharacterReference.jsx";
import Equipment from "./Equipment.jsx";
import { NarrativeResources, NarrativeSkills } from "./NarrativeSkills.jsx";
import Icon from "./Icon.jsx";
import { ZoomableImage } from "./ImagePreview.jsx";
import Tooltip, { TipContent } from "./Tooltip.jsx";
import "./character-sheet.css";

const SKILL_KEYS = {
  acrobatics: "acrobatics",
  "animal handling": "animalHandling",
  arcana: "arcana",
  athletics: "athletics",
  deception: "deception",
  history: "history",
  insight: "insight",
  intimidation: "intimidation",
  investigation: "investigation",
  medicine: "medicine",
  nature: "nature",
  perception: "perception",
  performance: "performance",
  persuasion: "persuasion",
  religion: "religion",
  "sleight of hand": "sleightOfHand",
  stealth: "stealth",
  survival: "survival",
};

function txt(v) {
  if (v == null) return "";
  if (typeof v === "string") return v.trim();
  return typeof v === "number" ? String(v) : "";
}
function arr(v) {
  return Array.isArray(v) ? v : [];
}
function objEntries(v) {
  return v && typeof v === "object" && !Array.isArray(v) ? Object.entries(v) : [];
}
function spellLevelLabel(level, t) {
  const n = Number(level);
  return Number.isFinite(n) && n > 0
    ? t("worldDetail.spells.level", { level: n })
    : t("worldDetail.spells.cantrip");
}
function spellLine(sp, t) {
  if (typeof sp === "string") return sp.trim();
  if (!sp || typeof sp !== "object") return "";
  const marks = [
    sp.concentration ? t("worldDetail.spells.concentrationShort") : "",
    sp.ritual ? t("worldDetail.spells.ritual") : "",
  ].filter(Boolean);
  const head = `${sp.name || "—"} (${[spellLevelLabel(sp.level, t), ...marks].join(", ")})`;
  const effect = txt(sp.effect);
  return effect ? `${head}: ${effect}` : head;
}
function slotsLine(slots, max, t) {
  const levels = new Set();
  for (const m of [slots, max]) {
    for (const [k] of objEntries(m)) {
      const n = parseInt(k, 10);
      if (Number.isInteger(n) && n > 0) levels.add(n);
    }
  }
  const slotNum = (v) => { const n = Number(v); return Number.isFinite(n) ? n : 0; };
  return [...levels].sort((a, b) => a - b).map((lvl) => {
    const cur = slotNum((slots || {})[lvl]);
    const capRaw = (max || {})[lvl];
    const cap = capRaw == null ? "?" : slotNum(capRaw);
    return t("worldDetail.spells.slot", { level: lvl, current: cur, max: cap });
  }).join(", ");
}
function statEntries(v) {
  return objEntries(v).filter(([, x]) => x != null && txt(x));
}

const abilityNames = ["str", "dex", "con", "int", "wis", "cha"];

function abilityLabel(k, t, form) {
  return abilityNames.includes(k.toLowerCase())
    ? t(`worldDetail.abilities.${form}.${k.toUpperCase()}`)
    : k;
}
function skillLabel(k, t) {
  const key = SKILL_KEYS[String(k).toLowerCase()];
  return key ? t(`worldDetail.skills.${key}`) : k;
}
function displayUnits(s, t) {
  const feet = t("worldDetail.units.feetShort");
  return txt(s).replace(/\bfeet\b/gi, feet).replace(/\bft\b/gi, feet);
}

function abilityMod(score) {
  const n = Number(score);
  if (!Number.isFinite(n)) return null;
  return Math.floor((n - 10) / 2);
}
function fmtMod(mod) {
  return mod >= 0 ? `+${mod}` : String(mod);
}

function abilityOrder(key) {
  const index = abilityNames.indexOf(key.toLowerCase());
  return index < 0 ? abilityNames.length : index;
}

function Abilities({ pc, narrative }) {
  const { t } = useTranslation("studio");
  const entries = narrative
    ? abilityNames.map(key => [key, narrative.abilities?.[key] ?? narrative.abilities?.[key.toUpperCase()] ?? 10])
    : statEntries(pc.abilities).sort(([a], [b]) => abilityOrder(a) - abilityOrder(b));
  if (!entries.length) return null;
  return (
    <section className="sheet-abilities">
      <h4>{t("worldDetail.character.abilities")}</h4>
      <div className="sheet-scores">
        {entries.map(([key, score]) => {
          const label = narrative ? t("narrative:stats." + key) : abilityLabel(key, t, "full");
          const mod = narrative ? null : abilityMod(score);
          return (
            <Tooltip
              key={key}
              as="div"
              className="sheet-score"
              tipClassName="ui-tip-wrap"
              content={<TipContent
                title={label}
                subtitle={t("worldDetail.abilities.subtitle")}
                rows={[
                  [t("worldDetail.abilities.value"), txt(score)],
                  ...(mod == null ? [] : [[t("worldDetail.abilities.modifier"), fmtMod(mod)]]),
                ]}
              />}
            >
              <>
                <span>{label}</span>
                <b>{txt(score)}</b>
                {mod != null && <small>{fmtMod(mod)}</small>}
              </>
            </Tooltip>
          );
        })}
      </div>
    </section>
  );
}

function Ratings({ title, rows }) {
  if (!rows.length) return null;
  return (
    <section>
      <h4>{title}</h4>
      <dl className="sheet-ratings">
        {rows.map(([key, value], i) => <div key={i}><dt>{key}</dt><dd>{value}</dd></div>)}
      </dl>
    </section>
  );
}

function Spells({ pc }) {
  const { t } = useTranslation("studio");
  const spells = arr(pc.spells).map(spell => spellLine(spell, t)).filter(Boolean);
  const slots = slotsLine(pc.spell_slots, pc.spell_slots_max, t);
  const concentration = txt(pc.concentration);
  if (!spells.length && !slots && !concentration) return null;
  return (
    <section>
      <h4>{t("worldDetail.character.spells")}</h4>
      {spells.map((line, i) => <p key={i}>{line}</p>)}
      {slots && <p>{t("worldDetail.spells.slotsPrefix")} {slots}</p>}
      {concentration && <p>{t("worldDetail.spells.concentrationPrefix")} {concentration}</p>}
    </section>
  );
}

function NarrativeTechniques({ sheet }) {
  const { t } = useTranslation("narrative");
  const techniques = arr(sheet.techniques).filter(technique =>
    txt(technique?.name) && (technique.unique || !Object.hasOwn(sheet.skills || {}, technique.school)));
  if (!techniques.length) return null;
  return (
    <section>
      <h4>{t("techniques")}</h4>
      {techniques.map((technique, i) => (
        <div key={i}>
          <b>{txt(technique.name)}</b>
          {txt(technique.school) && <span> · {txt(technique.school)}</span>}
          {txt(technique.effect) && <p>{txt(technique.effect)}</p>}
        </div>
      ))}
    </section>
  );
}

function NarrativeFacts({ sheet }) {
  const { t } = useTranslation("narrative");
  const facts = arr(sheet.facts).filter(fact => playerCanReadFact(fact, true) && txt(fact.text));
  if (!facts.length) return null;
  return (
    <Fold title={t("facts")} open>
      {facts.map((fact, i) => <p key={i}>{txt(fact.text)}</p>)}
    </Fold>
  );
}

function Fold({ title, children, open = false }) {
  return (
    <details className="sheet-fold" open={open}>
      <summary>{title}<Icon name="chevron-down" size={15} /></summary>
      {children}
    </details>
  );
}

function Profile({ pc, onRegenerate, basePortraitActions, saveCharacterControl }) {
  const { t, i18n } = useTranslation("studio");
  const language = (i18n.resolvedLanguage || i18n.language || "en").startsWith("ru") ? "ru" : "en";
  const [failed, setFailed] = useState("");
  const name = txt(pc.name) || t("worldDetail.character.playerCharacter");
  const image = txt(pc.portrait_url);
  const pronoun = txt(pc.pronouns);
  const status = txt(pc.life_status);
  const condition = txt(pc.condition);
  const note = txt(pc.life_status_note);
  const meta = [
    txt(pc.class_role),
    txt(pc.level) && t("worldDetail.character.levelShort", { level: pc.level }),
    txt(pc.age),
    pronoun && t("worldDetail.pronouns." + pronoun.toUpperCase(), { defaultValue: pronoun }),
    status && t("worldDetail.lifeStatus." + status.toLowerCase(), { defaultValue: status }),
  ].filter(Boolean);
  const hasActions = basePortraitActions || (pc.portrait_reference_url && pc.portrait_reference_url !== image);
  return (
    <div className="sheet-profile">
      <div className="sheet-identity">
        {image && image !== failed ? (
          <div className="sheet-photo" onErrorCapture={() => setFailed(image)}>
            <ZoomableImage
              portrait
              src={image}
              title={name}
              alt={name}
              className="wd-character-portrait"
              onRegenerate={onRegenerate && (() => onRegenerate({ kind: "portrait", key: "player" }))}
              regenerateLabel={t("game:scenePanel.regeneratePortrait", { name })}
            />
          </div>
        ) : <span className="sheet-initial" aria-hidden="true">{Array.from(name)[0]}</span>}
        <div>
          <h2>{name}</h2>
          {meta.length > 0 && <p>{meta.join(" · ")}</p>}
          {arr(pc.personality_tags).map(tag => (
            <Tooltip key={tag.id} className="sheet-mode-trait" pinnable
              content={<TipContent title={t("settings:mode21Plus.label")} note={tag[language + "_speech"]} />}>
              21+ · {tag[language]}
            </Tooltip>
          ))}
        </div>
      </div>
      {(condition || note) && (
        <div className="sheet-condition">
          <Icon name="alert" size={15} />
          <div><b>{condition || t("worldDetail.character.condition")}</b>{note && note !== condition && <p>{note}</p>}</div>
        </div>
      )}
      {saveCharacterControl}
      {hasActions && (
        <Fold title={t("worldDetail.character.portrait")}>
          <CharacterReference character={pc} characterId="player" actions={basePortraitActions} />
        </Fold>
      )}
    </div>
  );
}

function Vitals({ pc }) {
  const { t } = useTranslation("studio");
  const hp = [pc.hp?.current, pc.hp?.max].map(txt).filter(Boolean).join(" / ");
  const rows = [
    ["hp", hp],
    ["armorClass", txt(pc.ac)],
    ["passivePerception", txt(pc.passive_perception)],
    ["speed", displayUnits(pc.speed, t)],
  ].filter(([, value]) => value);
  if (!rows.length) return null;
  return (
    <dl className="sheet-vitals">
      {rows.map(([key, value]) => (
        <div key={key}><dt>{t("worldDetail.character." + key)}</dt><dd>{value}</dd></div>
      ))}
    </dl>
  );
}

function Biography({ pc }) {
  const { t } = useTranslation("studio");
  const fields = [
    ["background", txt(pc.background)],
    ["appearance", [pc.physical_type, pc.distinctive_features, pc.current_appearance].map(txt).filter(Boolean).join(" ")],
    ["personalitySection", [txt(pc.personality), txt(pc.values)].filter(Boolean).join(" ")],
    ["senses", txt(pc.senses)],
    ["languages", txt(pc.languages)],
  ].filter(([, value]) => value);
  if (!fields.length) return null;
  return (
    <Fold title={t("worldDetail.character.biography")} open>
      {fields.map(([key, value]) => (
        <section key={key}>
          <h4>{t("worldDetail.character." + key)}</h4><p>{value}</p>
        </section>
      ))}
    </Fold>
  );
}

export default function CharacterSheet({ pc, narrativeSheet, onRegenerate, basePortraitActions, saveCharacterControl, onEquipmentTurn }) {
  const { t } = useTranslation("studio");
  const hero = pc || narrativeSheet || {};
  const skills = statEntries(hero.skills).map(([key, value]) => [
    skillLabel(key, t), typeof value === "number" ? fmtMod(value) : txt(value),
  ]);
  const saves = statEntries(hero.saving_throws).map(([key, value]) => [
    abilityLabel(key, t, "short"), typeof value === "number" ? fmtMod(value) : txt(value),
  ]);
  const features = arr(hero.features).map(txt).filter(Boolean);
  const inventory = arr(hero.inventory).map(txt).filter(Boolean);
  return (
    <div className="wd-char">
      <Profile
        pc={hero}
        onRegenerate={onRegenerate}
        basePortraitActions={basePortraitActions}
        saveCharacterControl={saveCharacterControl}
      />
      <div className="sheet-page">
        <Vitals pc={hero} />
        <Abilities pc={hero} narrative={narrativeSheet} />
        {narrativeSheet && <NarrativeResources resources={narrativeSheet.resources} concentration={narrativeSheet.concentration} />}
        <Equipment pc={hero} onTurn={onEquipmentTurn} />
        <div className="sheet-columns">
          {narrativeSheet ? <NarrativeSkills sheet={narrativeSheet} />
            : <Ratings title={t("worldDetail.character.skills")} rows={skills} />}
          <div className="sheet-extra">
            {narrativeSheet && <NarrativeTechniques sheet={narrativeSheet} />}
            <Ratings title={t("worldDetail.character.savingThrows")} rows={saves} />
            <Spells pc={hero} />
          </div>
        </div>
        {features.length > 0 && (
          <Fold title={t("worldDetail.character.traits")}>
            {features.map((line, i) => <p key={i}>{line}</p>)}
          </Fold>
        )}
        <p className="sheet-empty">{t("worldDetail.character.empty")}</p>
      </div>
      <div className="sheet-sections">
        {hero.wallet && (
          <Fold title={t("game:scenePanel.money")}>
            <CoinBalance wallet={hero.wallet} showAll />
          </Fold>
        )}
        {inventory.length > 0 && (
          <Fold title={t("worldDetail.character.inventory")}>
            <ul className="wd-list">{inventory.map((line, i) => <li key={i}>{line}</li>)}</ul>
          </Fold>
        )}
        <Biography pc={hero} />
        {narrativeSheet && <NarrativeFacts sheet={narrativeSheet} />}
      </div>
    </div>
  );
}
