import { memo, useRef } from "react";
import { useTranslation } from "react-i18next";
import Icon from "./Icon.jsx";
import JournalDialog from "./JournalDialog.jsx";
import "./reputation-journal.css";

function signed(value) {
  return value > 0 ? "+" + value : String(value);
}

function tone(value) {
  return value > 0 ? "gain" : value < 0 ? "loss" : "neutral";
}

function Rating({ label, value, fame = false }) {
  const start = fame ? 0 : 50 + Math.min(0, value / 2);
  const width = fame ? value : Math.abs(value / 2);
  return <div className="reputation-rating" data-tone={fame ? "fame" : tone(value)}>
    <span>{label}</span>
    <span className="reputation-track" aria-hidden="true">
      <span style={{ left: start + "%", width: width + "%" }} />
    </span>
    <b>{fame ? value : signed(value)}</b>
  </div>;
}

function Group({ row, current, state = false }) {
  const { t } = useTranslation("game", { keyPrefix: "reputation" });
  return <article className="reputation-entry">
    <div className="reputation-name">
      <h4>{row.name}</h4>
      {current && <span><Icon name="pin" size={13} />{t("here")}</span>}
      <strong data-tone={tone(row.standing)}>{t("tiers." + row.tier)}</strong>
    </div>
    <Rating label={t("standing")} value={row.standing} />
    {state && <Rating label={t("fame")} value={row.fame} fame />}
    {row.tier === "hunted"
      ? <p data-tone="loss">{t(state ? "pursuit" : "blocked")}</p>
      : !!row.contract_percent && <p>
        <Icon name="coins" size={14} />{t("contracts", { percent: signed(row.contract_percent) })}
      </p>}
  </article>;
}

function Changes({ recent, factions, states }) {
  const { t } = useTranslation("game", { keyPrefix: "reputation" });
  const factionNames = new Map(factions.map(row => [row.id, row.name]));
  const stateNames = new Map(states.map(row => [row.id, row.name]));
  return <section>
    <h3>{t("recent")}</h3>
    <ol className="reputation-changes">
      {recent.map((event, index) => {
        const faction = factionNames.get(event.faction_id);
        const state = stateNames.get(event.state_id);
        return <li key={index}>
          <strong>{event.reason}</strong>
          {faction && <div>
            <span>{faction}</span>
            <b data-tone={tone(event.delta)}>{event.delta ? signed(event.delta) : t("unchanged")}</b>
          </div>}
          {state && <div>
            <span>{state}</span>
            {!event.state_delta && !event.fame_delta && <b data-tone="neutral">{t("unchanged")}</b>}
            {!!event.state_delta && <b data-tone={tone(event.state_delta)}>{signed(event.state_delta)}</b>}
            {!!event.fame_delta && <b data-tone="fame">{t("fame")} {signed(event.fame_delta)}</b>}
          </div>}
        </li>;
      })}
    </ol>
  </section>;
}

const ReputationList = memo(function ReputationList({ reputation }) {
  const { t } = useTranslation("game", { keyPrefix: "reputation" });
  const { factions = [], states = [], current_state_id: here, recent = [] } = reputation;
  const ordered = [...states].sort((a, b) => Number(b.id === here) - Number(a.id === here));
  return <div className="reputation-list">
    {!factions.length && !states.length && <p>{t("empty")}</p>}
    {factions.length > 0 && <section>
      <h3>{t("factions")}</h3>
      <p>{t("factionsHint")}</p>
      {factions.map(row => <Group key={row.id} row={row} />)}
    </section>}
    {states.length > 0 && <section>
      <h3>{t("states")}</h3>
      <p>{t("fameHint")}</p>
      {ordered.map(row => <Group key={row.id} row={row} state current={row.id === here} />)}
    </section>}
    {recent.length > 0 && <Changes recent={recent} factions={factions} states={states} />}
  </div>;
});

export default function ReputationJournal({ reputation, compact, onShowMap }) {
  const { t } = useTranslation("game", { keyPrefix: "reputation" });
  const dialog = useRef(null);
  if (!reputation) return null;
  return <section className="scene-group">
    <button type="button" className={compact ? "icon-btn" : "quest-launch reputation-launch"}
      aria-haspopup="dialog" title={t("title")} aria-label={t("title")} onClick={() => dialog.current.showModal()}>
      <Icon name="shield" size={compact ? 18 : 16} />
      {!compact && <>{t("title")}<Icon name="chevron-right" size={14} /></>}
    </button>
    <JournalDialog ref={dialog} icon="shield" title={t("title")} footer={reputation.states?.length > 0 && onShowMap &&
      <button type="button" className="btn" onClick={() => { dialog.current.close(); onShowMap(); }}>
        <Icon name="map" size={15} />{t("map")}
      </button>
    }>
      <ReputationList reputation={reputation} />
    </JournalDialog>
  </section>;
}
