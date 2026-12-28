import { useTranslation } from "react-i18next";
import Icon from "./Icon.jsx";
import "./narrative-skills.css";

const stages = ["basic", "standard", "advanced", "expert", "master", "archmage", "divine"];

function stageOf(rank) {
  return stages[Math.min(6, Math.floor(rank / 10))];
}

function skillTitle(key, stage, t) {
  const name = key.trim();
  const school = name.match(/^магия\s+(.+)$/iu)?.[1] || name.match(/^(.+)\s+magic$/i)?.[1];
  if (school && ["basic", "advanced"].includes(stage)) {
    return t(stage === "advanced" ? "advancedMagic" : "basicMagic", { school });
  }
  const title = name.charAt(0).toUpperCase() + name.slice(1);
  if (!stage || stage === "basic" || (school && stage === "standard")) return title;
  const label = stage === "archmage" && !school ? t("grandmaster") : t("stages." + stage);
  return [title, label].join(" · ");
}

function when(gain, t) {
  const date = gain.day ? t("gainDay", { day: gain.day }) : "";
  const time = [date, gain.time].filter(Boolean).join(", ");
  return [t("gainTurn", { turn: gain.turn }), time].filter(Boolean).join(" · ");
}

export function SkillGain({ gain }) {
  const { t } = useTranslation("narrative");
  return (
    <div className="skill-gain" role="status">
      <Icon name={gain.evolved ? "sparkles" : "arrow-up"} size={19} />
      <div>
        <span>{t(gain.evolved ? "skillEvolved" : "skillRaised")}</span>
        <strong>{skillTitle(gain.discipline || gain.skill, gain.stage || (gain.evolved ? "advanced" : "basic"), t)}</strong>
        <small>{when(gain, t)}</small>
      </div>
      <b>{gain.previous_rank} → {gain.rank}/{gain.max_rank ?? 10}</b>
    </div>
  );
}

const skillIcons = {
  magical: "sparkles", physical: "target", hybrid: "bolt", intellectual: "book", social: "users",
};

function Combination({ progress, compact = false }) {
  const { t } = useTranslation("narrative");
  if (!Array.isArray(progress?.parents)) return null;
  const parents = progress.parents.map(({ skill, rank }) =>
    compact ? skill : skill + " (" + rank + ")").join(" + ");
  return (
    <small className="skill-combination">
      {progress.discovered && <b>{t("schoolDiscovered")} · </b>}
      {parents}
      {!compact && <span>{progress.effective_rank == null ? t("schoolLocked") : t("castingRank", {
        rank: progress.effective_rank, power: t("power." + progress.max_spell_power),
      })}</span>}
    </small>
  );
}

export function SkillXpCard({ awards }) {
  const { t, i18n } = useTranslation("narrative");
  const number = new Intl.NumberFormat(i18n.resolvedLanguage || i18n.language, { maximumFractionDigits: 1 });
  return (
    <section className="play-card skill-xp" role="status" aria-label={t("experienceGained")}>
      {awards.map(row => {
        const name = skillTitle(row.discipline || row.skill, row.stage, t);
        const raised = row.rank > row.previous_rank;
        const maxed = row.rank === row.max_rank;
        const current = maxed ? row.xp_per_level : Math.min(row.xp, row.xp_per_level);
        const before = raised ? 0 : Math.max(0, current - row.xp_earned);
        const progress = maxed ? t("maxLevel") : number.format(current) + " / " + number.format(row.xp_per_level);
        const level = raised ? row.previous_rank + " → " + row.rank : row.rank;
        return (
          <div className="skill-xp-row" key={row.skill} data-kind={row.skill_type}>
            <Icon name={skillIcons[row.skill_type] || "sparkles"} size={17} />
            <div className="skill-xp-main">
              <div className="skill-xp-line">
                <div className="skill-xp-title">
                  <b>{name}</b>
                  <span className={raised ? "skill-xp-level raised" : "skill-xp-level"}>
                    {raised && <Icon name="arrow-up" size={12} />}
                    {t("levelShort", { level })}
                  </span>
                </div>
                <strong>+{number.format(row.xp_earned)} XP</strong>
              </div>
              <Combination progress={row} compact />
              <div className="skill-xp-line">
                <div className="skill-xp-bar" role="progressbar" aria-label={name}
                  aria-valuemin={0} aria-valuemax={row.xp_per_level} aria-valuenow={current} aria-valuetext={progress}>
                  <span style={{ width: (100 * current / row.xp_per_level) + "%" }} />
                  <span className="skill-xp-before" style={{ width: (100 * before / row.xp_per_level) + "%" }} />
                </div>
                <span className="skill-xp-value">{progress}</span>
              </div>
            </div>
          </div>
        );
      })}
    </section>
  );
}

export function NarrativeResources({ resources, concentration }) {
  const { t } = useTranslation("narrative");
  const pools = ["mana", "stamina"].filter(key => resources?.[key]);
  if (!pools.length && !concentration) return null;
  return (
    <section className="sheet-resources">
      {pools.map(name => {
        const { current, maximum, recovery_per_hour: recovery } = resources[name];
        return <div key={name} className={"sheet-resource " + name}>
          <div className="sheet-resource-name">
            <b>{t(name)}</b><strong>{current}<span>/{maximum}</span></strong>
          </div>
          <meter min={0} max={maximum} value={current} aria-label={t(name)} />
          {Number.isFinite(recovery) && <small>{t("regen", { rate: Number(recovery.toFixed(2)) })}</small>}
        </div>;
      })}
      {concentration && <div className="sheet-resource concentration">
        <div className="sheet-resource-name">
          <b>{t("concentration")}</b>
          <strong>{concentration.used}<span>/{concentration.capacity}</span></strong>
        </div>
        <meter min={0} max={concentration.capacity} value={concentration.used} aria-label={t("concentration")} />
        <small>{t("focusAvailable", { available: concentration.available })}</small>
        {concentration.effects.map(effect => <small key={effect.id}>
          {effect.name} · {effect.cost}
        </small>)}
      </div>}
    </section>
  );
}

export function NarrativeSkills({ sheet }) {
  const { t } = useTranslation("narrative");
  const rows = Object.entries(sheet.skills || {});
  if (!rows.length) return null;
  const techniques = Array.isArray(sheet.techniques) ? sheet.techniques : [];
  return (
    <section className="sheet-skills">
      <h4>{t("skills")}</h4>
      {rows.map(([key, rank]) => {
        const progress = sheet.skill_progress?.[key];
        const last = progress?.last_gain;
        const stage = progress?.stage ?? stageOf(rank);
        const level = progress?.stage_level ?? (rank === 70 ? 10 : rank % 10);
        const kind = sheet.skill_types?.[key];
        const evolved = last && stageOf(last.previous_rank) !== stageOf(last.rank);
        const specialty = sheet.specialties?.[key];
        const applications = techniques.filter(item => !item?.unique && item?.school === key && item.name);
        return (
          <div className="sheet-skill" key={key}>
            <div className="sheet-skill-name">
              <b>{skillTitle(progress?.discipline || key, stage, t)}</b>
              <strong>{level}<span>/10</span></strong>
            </div>
            <div className="sheet-skill-track" aria-hidden="true">
              {Array.from({ length: 10 }, (_, i) => <i key={i} className={i < level ? "earned" : ""} />)}
            </div>
            {kind && <small>{t("types." + kind)}</small>}
            <Combination progress={progress} />
            {progress && rank < 70 && <small>
              {t("practice", { done: progress.practice_turns, needed: progress.needed })}
              {progress.xp != null && <> · {t("xp", { xp: progress.xp, total: progress.xp_per_level })}</>}
              {progress.xp_multiplier > 1 && <> · {t("xpRate", { factor: progress.xp_multiplier })}</>}
            </small>}
            {last && <small className="sheet-skill-gain">
              {t(evolved ? "skillEvolved" : "skillRaised")} {last.previous_rank} → {last.rank} · {when(last, t)}
            </small>}
            {specialty && <span>{specialty}</span>}
            {applications.length > 0 && (
              <details>
                <summary>{t("applications")} · {applications.length}</summary>
                {applications.map(item => <p key={item.name}><b>{item.name}</b> {item.effect}</p>)}
              </details>
            )}
          </div>
        );
      })}
    </section>
  );
}
