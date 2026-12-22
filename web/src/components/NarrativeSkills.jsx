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

export function NarrativeSkills({ sheet }) {
  const { t } = useTranslation("narrative");
  const rows = Object.entries(sheet.skills || {});
  const pools = Object.entries(sheet.resources || {});
  if (!rows.length && !pools.length) return null;
  const techniques = Array.isArray(sheet.techniques) ? sheet.techniques : [];
  return (
    <section className="sheet-skills">
      {pools.map(([name, pool]) => (
        <div className="sheet-skill" key={name}>
          <div className="sheet-skill-name">
            <b>{t(name)}</b>
            <strong>{pool.current}<span>/{pool.maximum}</span></strong>
          </div>
          <small>{t("regen", { rate: Number(pool.recovery_per_hour.toFixed(2)) })}</small>
        </div>
      ))}
      {rows.length > 0 && <h4>{t("skills")}</h4>}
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
