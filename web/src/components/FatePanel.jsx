import FateActorSheet from "./FateActorSheet.jsx";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { createTurnRequestId } from "../api.js";
import { harmChoice, harmSlots, outcomeOptions, zonePreview } from "../fateChoices.js";
import FateAdvancement from "./FateAdvancement.jsx";
import "./fate.css";

function diceText(dice) {
  return (dice || []).map((n) => ["−", "0", "+"][n + 1]).join(" ");
}

function Absorb({ check, pc, act, t }) {
  const [stress, setStress] = useState(0);
  const [wounds, setWounds] = useState({});
  const absorption = harmChoice(check, pc, stress, wounds);
  return <div className="fate-controls">
    <strong>{t("fate.hit", { n: check.hit })}</strong>
    <label>{t("fate.stress")} <input type="number" min="0" max={absorption.maxStress}
      value={stress} onChange={(e) => setStress(Number(e.target.value))} /></label>
    {harmSlots(pc, check.track).map(({ id, occupied }) => <label key={id}>{t("fate." + id)}
      {occupied ? <span> · {occupied}</span> : <input value={wounds[id] || ""}
        onChange={(e) => setWounds({ ...wounds, [id]: e.target.value })} />}</label>)}
    <button disabled={!absorption.valid} onClick={() => act("absorb", { stress, consequences: absorption.consequences }, "absorb")}>{t("fate.absorb")}</button>
    <button onClick={() => act("absorb", { taken_out: true }, "takenOut")}>{t("fate.takenOut")}</button>
  </div>;
}

function FateCheck({ state, reason, send, person, t }) {
  const check = state.pending;
  const pc = state.player_character;
  const aspects = state.aspects || pc.aspects || [];
  const [aspectId, chooseAspect] = useState("");
  const [preferFree, setPreferFree] = useState(true);
  const [nextActor, setNextActor] = useState("");
  const selected = aspects.find((item) => item.id === aspectId) || aspects[0];
  const hasFree = Number(selected?.free?.player ?? selected?.free ?? 0) > 0;
  const act = (op, args, label) => send(op, { check_id: check.id, ...args }, label);
  const zone = zonePreview(check, state.conflict);
  const sources = check.targets?.length ? check.targets : [check.opponent].filter(Boolean);
  if (check.stage === "before_roll") return <div className="fate-check">
    <strong>{check.intent}</strong>
    {zone && <p>{t("fate.zonePreview", { zone: zone.zone })}</p>}
    {!!sources.length && <p>{t("fate.targets", { names: sources.map(person).join(", ") })}</p>}
    {!!zone?.allies.length && <p>{t("fate.allies", { names: zone.allies.map(person).join(", ") })}</p>}
    <button onClick={() => act("roll", {}, "roll")}>{t("fate.roll")}</button>
  </div>;
  if (check.stage === "harm" && check.opponent === "player") {
    return <Absorb key={check.id + ":" + check.target_index} check={check} pc={pc} act={act} t={t} />;
  }
  if (check.stage === "gm_response") return <p>{t("fate.gmResponse")}</p>;
  if (check.stage !== "rolled") return <p>{check.intent}</p>;

  const paidAvailable = selected && !selected.boost && pc.points > 0 && !check.paid_aspects?.includes(selected.id);
  const useFree = hasFree && (preferFree || !paidAvailable);
  const canPay = selected && (useFree || paidAvailable) &&
    !(check.actor === "player" && check.target_index > 0 && check.opponent !== "player");
  const price = check.shifts === 0 ? check.minor_cost : check.major_cost;
  const next = check.actor === "player" ? check.next_actor_options || [] : [];
  const labels = { default:"acceptRoll", boost:"boost", cost:"cost", reveal:"reveal", reduce_hit:"reduceHit" };
  function conclude(choice) {
    const args = { choice };
    if (choice === "cost" && check.action === "overcome") args.price = price;
    if (next.includes(nextActor)) args.next_actor = nextActor;
    act("conclude", args, labels[choice]);
  }
  return <div className="fate-controls">
    <div><strong>{check.intent}</strong> · {check.skill} <code>{diceText(check.dice)}</code> = {check.total}
      {" / "}{check.opponent
        ? <>{check.opposition_skill} <code>{diceText(check.opposition_dice)}</code> = {check.opposition}</>
        : t("fate.fixedDifficulty", { n: check.opposition })}</div>
    {zone && <p>{t("fate.currentTarget", { name: person(check.opponent), n: check.target_index + 1, total: sources.length })}</p>}
    {aspects.length > 0 && <label>{t("fate.aspect")}
      <select value={selected?.id || ""} onChange={(e) => chooseAspect(e.target.value)}>
        {aspects.map((a) => <option key={a.id} value={a.id}>{a.name || a.label}</option>)}
      </select>
    </label>}
    {hasFree && paidAvailable && <label>
      <input type="checkbox" checked={preferFree} onChange={(e)=>setPreferFree(e.target.checked)} />{t("fate.useFree")}</label>}
    {["add", "reroll"].map((mode) => <button key={mode} disabled={!canPay || !reason.trim()}
      onClick={() => act("invoke", { aspect_id: selected.id, mode, free: useFree, reason }, mode)}>
      {t("fate." + mode)} · {useFree ? t("fate.free") : t("fate.onePoint")}
    </button>)}
    {next.length > 0 && <label>{t("fate.nextActor")} <select value={next.includes(nextActor) ? nextActor : ""} onChange={(e) => setNextActor(e.target.value)}>
      <option value="">{t("fate.defaultOrder")}</option>
      {next.map((id)=><option key={id} value={id}>{person(id)}</option>)}
    </select></label>}
    {outcomeOptions(check).filter((choice)=>labels[choice]).map((choice)=><button key={choice} onClick={()=>conclude(choice)}>
      {t("fate."+labels[choice])}
      {choice === "cost" && " · " + (check.action === "overcome" ? price : t("fate.enemyFree"))}
    </button>)}
  </div>;
}

function ShareInvoke({ aspects, conflict, send, person, t }) {
  const sources = (aspects || []).filter((aspect) => aspect.free > 0);
  const allies = conflict.participants.filter((id) => id !== "player" && !conflict.out.includes(id) &&
    conflict.sides[id] === conflict.sides.player);
  const [aspectId, chooseAspect] = useState("");
  const [recipient, chooseRecipient] = useState("");
  if (!sources.length || !allies.length) return null;
  const source = sources.find((aspect) => aspect.id === aspectId) || sources[0];
  const to = allies.includes(recipient) ? recipient : allies[0];
  return <details><summary>{t("fate.shareInvoke")}</summary><div className="fate-controls">
    <select aria-label={t("fate.aspect")} value={source.id} onChange={(e)=>chooseAspect(e.target.value)}>
      {sources.map((aspect)=><option value={aspect.id} key={aspect.id}>{aspect.name}</option>)}
    </select>
    <select aria-label={t("fate.recipient")} value={to} onChange={(e)=>chooseRecipient(e.target.value)}>
      {allies.map((id)=><option value={id} key={id}>{person(id)}</option>)}
    </select>
    <button onClick={()=>send("share_invoke", {aspect_id:source.id,to}, "shareInvoke")}>{t("fate.shareInvoke")}</button>
  </div></details>;
}

function Task({ task, t }) {
  const steps = Object.entries(task.steps || {});
  return <div className="fate-task">
    <strong>{task.goal}</strong>
    {task.kind === "countdown" && <span> · {task.count}/{task.target}</span>}
    {task.kind === "contest" && <span> · {Object.entries(task.victories || {}).map(([side,n])=>side+" "+n).join(" / ")}</span>}
    {task.kind === "challenge" && <ul>{steps.map(([step,result])=><li key={step}>{step} · {t(result ? (result.achieved ? "fate.achieved" : "fate.missed") : "fate.pendingStep")}</li>)}</ul>}
    {task.finished && <span> · {task.winner || t("fate.finished")}</span>}
  </div>;
}

export default function FatePanel({ state, npcs = [], busy, onDecision }) {
  const { t } = useTranslation("game");
  const [reason, setReason] = useState("");
  const pc = state.player_character;
  if (!pc) return null;
  const send = (op, args, label) => {
    const text = t("fate." + label);
    onDecision("/fate " + JSON.stringify({ op, args: { ...args, request_id: createTurnRequestId() }, label: text }));
    setReason("");
  };
  const conflict = state.conflict;
  const person = (id) => {
    if (id === "player") return pc.name;
    return npcs.find((npc)=>npc.id === id)?.name || t("fate.participant", { n:Math.max(1, (conflict?.participants || []).indexOf(id)+1) });
  };
  const prompt = state.pending || state.compel || conflict || state.advancement?.length > 0;
  const canConcede = conflict && !conflict.out?.includes("player") && !state.compel &&
    (!state.pending || state.pending.stage === "before_roll");
  const canGiveReason = state.pending?.stage === "rolled" || state.compel || canConcede;
  return <section className="fate-panel" aria-label="Fate Condensed">
    <details><summary><strong>Fate · {pc.name}</strong> · {t("fate.points", { n: pc.points })}</summary>
      <FateActorSheet actor={pc} />
      {(state.facts || []).map((f) => <div key={f.id}>{f.text}</div>)}
      {state.observations?.length > 0 && <details><summary>{t("fate.observations")}</summary><ul>{state.observations.map((o,i)=><li key={o.revision + ":" + i}>{o.text}</li>)}</ul></details>}
      {(state.techniques || []).map((technique) => <details key={technique.id}><summary>{technique.name} · {technique.school}</summary>
        <p>{t("fate."+technique.action)} · {technique.skill} · {technique.effect}</p>
        <p>{[technique.targets,technique.permission,technique.conditions,...(technique.aliases || [])].filter(Boolean).join(" · ")}</p></details>)}
      {state.tasks?.map((task)=><Task key={task.id} task={task} t={t} />)}
    </details>
    {conflict && <p><strong>{conflict.goal}</strong> · {t("fate.conflictTurn",{n:conflict.exchange,name:person(conflict.current)})}</p>}
    {prompt && <fieldset disabled={busy}>
      {conflict && <ShareInvoke aspects={state.aspects} conflict={conflict} send={send} person={person} t={t} />}
      {canGiveReason && <input aria-label={t("fate.reason")} placeholder={t("fate.reason")} value={reason} onChange={(e) => setReason(e.target.value)} />}
      {state.pending && <FateCheck key={state.pending.id} state={state} reason={reason} send={send} person={person} t={t} />}
      {state.compel && <div className="fate-controls"><strong>{state.compel.reason}</strong>
        {["accept", "refuse"].map((answer) => <button key={answer} disabled={answer === "refuse" && pc.points < 1}
          onClick={() => send("answer_compel", { id: state.compel.id, answer, reason }, answer)}>{t("fate." + answer)}</button>)}
        <button disabled={!reason.trim()} onClick={() => {
          onDecision(t("fate.disputeMessage",{offer:state.compel.reason,reason:reason.trim()})); setReason("");
        }}>{t("fate.withdraw")}</button></div>}
      {canConcede && <button disabled={!reason.trim()} onClick={() => send("concede", { terms: reason }, "concede")}>{t("fate.concede")}</button>}
      {!state.pending && !state.compel && !state.conflict && state.advancement?.map((award) => <FateAdvancement key={award.id} award={award} pc={pc} send={send} t={t} />)}
    </fieldset>}
  </section>;
}
