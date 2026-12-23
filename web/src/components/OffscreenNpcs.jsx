import { useTranslation } from "react-i18next";
import "./offscreen-npcs.css";

export default function OffscreenNpcs({ groups, className, children }) {
  const { t } = useTranslation("studio", { keyPrefix: "worldDetail.location" });
  return groups.map(({ hex, current, settlement, nearby, members, grouped }) => {
    const list = <div className={className}>{members.map(({ npc, row }) => children(npc, row))}</div>;
    if (!grouped) return <div key="legacy">{list}</div>;
    const title = settlement && (nearby ? t("nearSettlement", { name: settlement }) : settlement);
    return (
      <details className="npc-hex" key={hex ? `${hex.x},${hex.y}` : "unmapped"} open={current}>
        <summary>
          <strong>{title || (hex ? t("hex", hex) : t("unmapped"))}</strong>
          {hex && title && <span className="npc-hex-coords">{hex.x}, {hex.y}</span>}
          {current && <span className="npc-hex-current">{t("currentHex")}</span>}
          <span className="npc-hex-count">{members.length}</span>
        </summary>
        {list}
      </details>
    );
  });
}
