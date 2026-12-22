import { useTranslation } from "react-i18next";
import Icon from "./Icon.jsx";
import "./narrative-skills.css";

function skillTitle(key, advanced, t) {
  const name = key.trim();
  const school = name.match(/^магия\s+(.+)$/iu)?.[1] || name.match(/^(.+)\s+magic$/i)?.[1];
  if (school) return t(advanced ? "advancedMagic" : "basicMagic", { school });
  const title = name.charAt(0).toUpperCase() + name.slice(1);
  return advanced ? t("mastery", { name: title }) : title;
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
        <strong>{skillTitle(gain.discipline || gain.skill, gain.evolved, t)}</strong>
        <small>{when(gain, t)}</small>
      </div>
      <b>{gain.previous_rank} → {gain.rank}/10</b>
    </div>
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
        const advanced = rank === 10;
        const specialty = sheet.specialties?.[key];
        const applications = techniques.filter(item => !item?.unique && item?.school === key && item.name);
        return (
          <div className="sheet-skill" key={key}>
            <div className="sheet-skill-name">
              <b>{skillTitle(progress?.discipline || key, advanced, t)}</b>
              <strong>{rank}<span>/10</span></strong>
            </div>
            <div className="sheet-skill-track" aria-hidden="true">
              {Array.from({ length: 10 }, (_, i) => <i key={i} className={i < rank ? "earned" : ""} />)}
            </div>
            {progress && !advanced && <small>{t("practice", { done: progress.practice_turns, needed: progress.needed })}</small>}
            {last && <small className="sheet-skill-gain">
              {t(advanced ? "skillEvolved" : "skillRaised")} {last.previous_rank} → {last.rank} · {when(last, t)}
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
