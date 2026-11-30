import { useTranslation } from "react-i18next";

export default function FateActorSheet({ actor }) {
  const { t } = useTranslation("game");
  return <div className="fate-sheet-details">
    <p>{(actor.aspects || []).map((aspect) => aspect.name || aspect.label || aspect).join(" · ")}</p>
    <p>{t("fate.refresh")} · {actor.refresh}</p>
    <p>{Object.entries(actor.skills || {}).map(([skill, rating]) => `${skill} +${rating}`).join(" · ")}</p>
    {(actor.stunts || []).map((stunt) => <div key={stunt.name || stunt}>
      {stunt.name || stunt}{stunt.condition && " · " + stunt.condition}{stunt.bonus > 0 && ` (+${stunt.bonus})`}
    </div>)}
    {["physical", "mental"].map((kind) => actor[kind] && <span key={kind}>
      {t("fate." + kind)} {actor[kind].used}/{actor[kind].max}{"　"}
    </span>)}
    {Object.entries(actor.consequences || {}).map(([slot, consequence]) => <div key={slot}>
      {t("fate." + slot)} · {consequence.label}{consequence.recovering && " · " + t("fate.recovering")}
    </div>)}
  </div>;
}
