import { useId, useLayoutEffect, useRef, useState } from "react";
import { autoUpdate } from "@floating-ui/dom";
import { useTranslation } from "react-i18next";
import Icon from "./Icon.jsx";
import "./narrative-journal.css";

const defended = { success: "failure", partial: "setback", stalemate: "stalemate", setback: "partial", failure: "success" };

function Participant({ side, name }) {
  const { t } = useTranslation("narrative");
  const ability = side.ability && t("stats." + side.ability);
  const skill = side.skill
    ? [side.skill, side.training].filter(value => value != null).join(" ")
    : side.training > 0 && t("check.training", { value: side.training });
  return <div className="check-participant">
    <strong>{name}</strong>
    <span>{[ability && [ability, side.ability_score].join(" ").trim(), skill,
      side.skill && side.training_bonus != null && t("check.contribution", { value: side.training_bonus }),
      side.score != null && t("check.total", { value: side.score })].filter(Boolean).join(" · ")}</span>
    {side.factors?.map((text, i) => <p key={i}>{text}</p>)}
  </div>;
}

function CheckDetails({ entry, names }) {
  const { t } = useTranslation("narrative");
  const { actor, opposition, obstacle } = entry.assessment || {};
  const consequences = entry.consequences?.filter(fact => fact.text);
  return <div className="check-details">
    {entry.approach && <div><h4>{t("check.approach")}</h4><p>{entry.approach}</p></div>}
    {(actor || opposition) && <div className="check-participants">
      {actor && <Participant side={actor} name={names.get(actor.actor) || t("check.actor")} />}
      {opposition && <Participant side={opposition} name={names.get(opposition.actor) || t("check.opponent")} />}
    </div>}
    {obstacle && <div><h4>{t("check.obstacle")}</h4><p>{obstacle}</p></div>}
    {!!consequences?.length && <div><h4>{t("check.consequences")}</h4>
      {consequences.map((fact, i) => <p key={i}>{fact.text}</p>)}
    </div>}
  </div>;
}

export function CheckList({ history = [], playerName, npcs = [], creatures = [], exchanges = [] }) {
  const { t } = useTranslation("narrative");
  const [expanded, setExpanded] = useState(history.at(-1)?.id);
  const active = useRef(null);
  const names = new Map([...npcs, ...creatures].map(npc => [npc.id, npc.label || npc.name || npc.public_label]));
  names.set("player", playerName || t("check.player"));
  useLayoutEffect(() => {
    const row = active.current;
    if (!row) return;
    const list = row.parentElement;
    const top = row.offsetTop;
    if (top < list.scrollTop || top + row.offsetHeight > list.scrollTop + list.clientHeight) {
      list.scrollTop = top;
    }
  }, [expanded]);

  return <div className="check-list">
    {exchanges.map(row => {
      const step = row.player_at_risk ? "peril" : row.phase === "withdrawing" ? "withdrawing"
        : row.counter_due ? "counter" : row.can_finish ? "opening" : row.phase;
      return <div key={row.creature_id} className="check-exchange">
        <strong>{names.get(row.creature_id) || t("check.opponent")}</strong>
        <span>{t("exchange." + step)}</span>
      </div>;
    })}
    {[...history].reverse().map(entry => {
      const current = expanded === entry.id;
      const defending = entry.opponent === "player";
      const outcome = defending ? defended[entry.outcome] : entry.outcome;
      return <section key={entry.id} className="check-entry" ref={current ? active : null}>
        <button type="button" className="check-summary" aria-expanded={current}
          onClick={() => setExpanded(current ? null : entry.id)}>
          <span className="check-outcome" data-outcome={outcome}>{t((defending ? "defense." : "outcomes.") + outcome)}</span>
          {entry.turn != null && <span className="check-turn">{t("gainTurn", { turn: entry.turn })}</span>}
          {entry.intent && <span className="check-intent">{entry.intent}</span>}
          <Icon name="chevron-down" size={15} />
        </button>
        {current && <CheckDetails entry={entry} names={names} />}
      </section>;
    })}
  </div>;
}

export default function NarrativeJournal({ state, playerName, npcs = [], creatures = [], compact = false }) {
  const { t } = useTranslation("narrative");
  const id = useId();
  const anchor = useRef(null);
  const panel = useRef(null);
  const [open, setOpen] = useState(false);
  const count = state?.history?.length || 0;
  const engaged = !!state?.exchanges?.length;
  useLayoutEffect(() => {
    if (!open || (!count && !engaged)) return;
    const node = panel.current;
    const trigger = anchor.current;
    return autoUpdate(trigger, node, () => {
      const rect = trigger.getBoundingClientRect();
      const left = compact ? rect.right + 10 : rect.left;
      const bottom = compact ? Math.min(window.innerHeight - 8, Math.max(220, rect.bottom)) : rect.bottom;
      node.style.left = left + "px";
      node.style.width = (compact ? Math.min(460, window.innerWidth - left - 10) : rect.width) + "px";
      node.style.bottom = Math.max(8, window.innerHeight - bottom) + "px";
      node.style.maxHeight = Math.min(window.innerHeight * 0.65, bottom - 8, 520) + "px";
    });
  }, [open, count, engaged, compact]);
  if (!count && !engaged) return null;
  const title = <>
    <Icon name="scroll" size={15} />
    <span>{t("journal")}</span>
    <span className="check-count">{engaged ? t("inCombat") : count}</span>
  </>;
  return <div className="narrative-journal" ref={anchor}>
    <button className="check-launch" type="button" popoverTarget={id} aria-expanded={open} aria-haspopup="dialog"
      title={compact ? t("journal") : undefined} aria-label={compact ? t("journal") + " · " + (engaged ? t("inCombat") : count) : undefined}>
      {compact ? <><Icon name="help" size={20} /><span className="check-count">{engaged ? "!" : count}</span></>
        : <>{title}<Icon name="chevron-up" size={14} /></>}
    </button>
    <div className="check-panel" id={id} role="dialog" aria-label={t("journal")} ref={panel} popover="auto"
      onToggle={event => setOpen(event.newState === "open")}>
      {open && <>
        <div className="check-heading">
          {title}
          <button type="button" className="icon-btn" autoFocus popoverTarget={id} popoverTargetAction="hide"
            aria-label={t("game:common.closeAria")}><Icon name="x" size={16} /></button>
        </div>
        <CheckList history={state.history} playerName={playerName || state.player_character?.name}
          npcs={npcs} creatures={creatures} exchanges={state.exchanges} />
      </>}
    </div>
  </div>;
}
