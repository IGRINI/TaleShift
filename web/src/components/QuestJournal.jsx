import { useId, useRef } from "react";
import { useTranslation } from "react-i18next";
import { questHex } from "../questMap.js";
import CoinBalance from "./CoinBalance.jsx";
import Icon from "./Icon.jsx";
import "./quest-journal.css";

function QuestEntry({ quest, initiallyOpen, actionsDisabled, currentLocation, onDecision, onTravel, onShowHex }) {
  const { t } = useTranslation("game", { keyPrefix: "questJournal" });
  const confirmation = useRef(null);
  const questionId = useId();
  const noteId = useId();
  const active = quest.status === "active";
  const offered = quest.status === "offered";
  const hex = questHex(quest);
  const canTravel = active && !quest.arrived && quest.destination &&
    (!quest.destination_id || quest.destination_id !== currentLocation);
  return (
    <details className="quest-entry" open={initiallyOpen}>
      <summary>
        <strong>{quest.title}</strong>
        <span className={"quest-status quest-status--" + quest.status}>{t("status." + quest.status)}
          {hex && <span className="quest-summary-hex"> · {t("hex", hex)}</span>}
        </span>
        <Icon name="chevron-down" size={14} className="quest-caret" />
      </summary>
      <div className="quest-entry-body">
        <p>{quest.description}</p>
        <dl>
          <div><dt>{t("giver")}</dt><dd>{quest.giver}</dd></div>
          <div><dt>{t("destination")}</dt><dd>{quest.destination}
            {hex && <button className="quest-hex" type="button" onClick={() => onShowHex(hex)}
              title={t("showHex", hex)} aria-label={t("showHex", hex)}>
              <Icon name="map" size={14} />{t("hex", hex)}
            </button>}
            {quest.arrived && <span className="quest-arrived"><Icon name="check" size={13} />{t("visited")}</span>}
          </dd></div>
          <div><dt>{t("difficulty")}</dt><dd>{t("difficulties." + quest.difficulty)}</dd></div>
          <div><dt>{t("reward")}</dt><dd>{quest.reward_coins ? <CoinBalance wallet={quest.reward_coins} /> : quest.reward}</dd></div>
          {quest.travel_bonus && <div><dt>{t("travelBonus")}</dt><dd><CoinBalance wallet={quest.travel_bonus} /></dd></div>}
        </dl>
        <div>
          <h3>{t("objectives")}</h3>
          <ul>
            {quest.objectives.map((objective, index) => (
              <li key={index}>
                <span className={"quest-mark" + (objective.done ? " is-done" : "")}
                  role="img" aria-label={t(objective.done ? "done" : "pending")}>
                  {objective.done && <Icon name="check" size={11} />}
                </span>
                <span>{objective.text}</span>
              </li>
            ))}
          </ul>
        </div>
        {quest.reason && <p>{quest.reason}</p>}
        {(offered || active) && <div className="quest-actions">
          {offered && <button className="btn primary" type="button" disabled={actionsDisabled}
            onClick={() => onDecision(quest, "accept")}>{t("accept")}</button>}
          {canTravel && <button className="btn" type="button" disabled={actionsDisabled}
            onClick={() => onTravel(quest)}><Icon name="walk" size={15} />{t("travel")}</button>}
          <button className="btn danger" type="button" disabled={actionsDisabled} aria-haspopup="dialog"
            onClick={() => confirmation.current.showModal()}>{t("abandon")}</button>
        </div>}
      </div>
      {(offered || active) && <dialog ref={confirmation} className="confirm-card quest-confirm"
        aria-labelledby={questionId} aria-describedby={noteId}>
        <h3 id={questionId}>{t("abandonQuestion", { title: quest.title })}</h3>
        <p id={noteId} className="confirm-note">{t("abandonNote")}</p>
        <div className="confirm-actions">
          <button type="button" className="btn" onClick={() => confirmation.current.close()}>
            {t("actions.cancel", { keyPrefix: "" })}
          </button>
          <button type="button" className="btn confirm-danger" disabled={actionsDisabled}
            onClick={() => {
              confirmation.current.close();
              onDecision(quest, "abandon");
            }}>{t("abandon")}</button>
        </div>
      </dialog>}
    </details>
  );
}

export default function QuestJournal({ quests, busy, currentLocation, onTurn, onTravel, onShowHex, compact = false }) {
  const { t } = useTranslation("game", { keyPrefix: "questJournal" });
  const { t: atlas } = useTranslation("atlas");
  const dialog = useRef(null);
  const titleId = useId();
  const active = quests.filter((quest) => quest.status === "active");
  const offered = quests.filter((quest) => quest.status === "offered");
  const archive = quests.filter((quest) => ["completed", "failed", "abandoned"].includes(quest.status));
  const openQuests = [...active, ...offered];
  const current = active[0];
  const objective = current?.objectives?.find(item => !item.done);

  function send(text) {
    dialog.current.close();
    onTurn(text);
  }

  function decide(quest, op) {
    const label = t(op === "accept" ? "acceptIntent" : "abandonIntent", { title: quest.title });
    send("/quest " + JSON.stringify({ op, id: quest.id, label }));
  }

  function travel(quest) {
    if (quest.travel_hex) {
      const destination = quest.travel_hex;
      const label = atlas("travel.plan", destination);
      send("/atlas " + JSON.stringify({ plan: true, origin: quest.travel_origin, destination, label }));
      return;
    }
    dialog.current.close();
    onTravel({ id: quest.destination_id, title: quest.destination });
  }

  function entry(quest, initiallyOpen = false) {
    return <QuestEntry key={quest.id} quest={quest} initiallyOpen={initiallyOpen}
      actionsDisabled={busy} currentLocation={currentLocation} onDecision={decide} onTravel={travel} onShowHex={onShowHex} />;
  }

  return (
    <section className="scene-group scene-quests">
      {compact ? (
        <button type="button" className="icon-btn" title={t("title")} aria-label={t("title")}
          aria-haspopup="dialog" onClick={() => dialog.current.showModal()}>
          <Icon name="book-quill" size={18} />
        </button>
      ) : <div className="quest-heading">
        {current && <h3 className="scene-group-kicker">{t("current")}</h3>}
        <button type="button" className="quest-launch" aria-haspopup="dialog" title={t("title")}
          onClick={() => dialog.current.showModal()}>
          <Icon name="book" size={16} className={current ? "tablet-book" : ""} />
          {t(current ? "open" : "title")}
          {openQuests.length > 0 && <span className="quest-count">{openQuests.length}</span>}
          <Icon name="chevron-right" size={14} />
        </button>
      </div>}
      {!compact && current && (
        <button type="button" className="quest-preview" aria-haspopup="dialog" onClick={() => dialog.current.showModal()}>
          <Icon name="target" size={16} />
          <span>
            <b>{current.title}</b>
            {objective && <span>{objective.text}</span>}
          </span>
          <Icon name="chevron-right" size={14} />
        </button>
      )}
      <dialog ref={dialog} className="quest-journal" aria-labelledby={titleId}
        onClick={(event) => { if (event.target === dialog.current) dialog.current.close(); }}>
        <div className="quest-page">
          <header>
            <Icon name="book" size={20} />
            <h2 id={titleId}>{t("title")}</h2>
            <button type="button" className="icon-btn" onClick={() => dialog.current.close()}
              aria-label={t("common.closeAria", { keyPrefix: "" })}><Icon name="x" size={16} /></button>
          </header>
          <div className="quest-list">
            {!openQuests.length && <p className="quest-empty">{t("empty")}</p>}
            {openQuests.map((quest, index) => entry(quest, index === 0))}
            {archive.length > 0 && <details className="quest-archive">
              <summary>{t("archive", { total: archive.length })}</summary>
              {archive.map((quest) => entry(quest))}
            </details>}
          </div>
          <footer>
            <button type="button" className="btn" disabled={busy} onClick={() => send(t("askIntent"))}>
              <Icon name="message" size={15} />{t("ask")}
            </button>
          </footer>
        </div>
      </dialog>
    </section>
  );
}
