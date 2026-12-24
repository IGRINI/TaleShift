import { maxCreatureStrength } from "../bestiaryRegistry.js";
import { useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { creatureLootRows, creatureTypeLabel } from "./CreatureLootFields.jsx";
import { PortraitStatus } from "./BestiaryBrowse.jsx";
import { Portrait, SpeciesMenu, Temper } from "./BestiaryRegistry.jsx";
import Icon from "./Icon.jsx";
import "./creature-guide.css";

function Illustration({ card, busy, imageEnabled, prompt, promptChanged, onPromptChange,
  onSavePrompt, onResetPrompt, onDraw, onUpload }) {
  const { t } = useTranslation("bestiary");
  return (
    <div className="book-art-editor">
      <label>{t("imagePrompt")}<textarea name="image_prompt" value={prompt} maxLength={4000} disabled={busy}
        aria-describedby="book-prompt-hint" onChange={e => onPromptChange(e.target.value)} /></label>
      <small id="book-prompt-hint">{t("imagePromptHint")}</small>
      <div className="book-tools">
        <button className="btn" disabled={busy || !imageEnabled} onClick={onDraw}><Icon name="image" size={14} />{t(card.image ? "redraw" : "draw")}</button>
        <button className="btn" disabled={busy || !promptChanged} onClick={onSavePrompt}>{t("savePrompt")}</button>
        <button className="btn quiet" disabled={busy || (!promptChanged && !card.image_prompt)} onClick={onResetPrompt}>{t("resetPrompt")}</button>
        <label className="btn book-upload">{t("imageFile")}<input type="file" accept="image/png,image/jpeg,image/webp" disabled={busy} onChange={e => {
          const file = e.target.files?.[0]; e.target.value = ""; if (file) onUpload(file);
        }} /></label>
      </div>
    </div>
  );
}

function GuideDetails({ card, open, version, busy, ...art }) {
  const { t } = useTranslation("bestiary");
  const [tab, setTab] = useState("overview");
  const skills = Object.entries(card.skills || {});
  const fields = [
    ["biome", card.biomes?.join(" · ")], ["behavior", card.behavior], ["intelligence", card.intelligence],
    ["faction", card.factions?.join(" · ")], ["group", card.groups?.join(" · ")],
  ];
  return <article className="guide-page">
    <div className="guide-hero">
      <div className="guide-picture">
        <Portrait card={card} version={version} />
        <PortraitStatus status={card.image_status} />
      </div>
      <div className="guide-intro">
        <div className="guide-tools">
          <span><b>{creatureTypeLabel(t, card.creature_type) || t("unspecified")}</b> · {t("sizes." + (card.size || "medium"))}</span>
          <button className="btn" disabled={busy} onClick={() => open("edit", card)}><Icon name="pen" size={14} />{t("edit")}</button>
          <SpeciesMenu card={card} open={open} busy={busy} />
        </div>
        <h2>{card.name}</h2>
        <p>{card.description}</p>
        <dl className="guide-metrics">
          <div><dt>{t("speciesStrength")}</dt><dd>{card.strength}/{maxCreatureStrength}</dd></div>
          <div><dt>{t("initiative")}</dt><dd>{card.initiative}/4</dd></div>
          <div><dt>{t("aggression")}</dt><dd><Temper level={card.aggression} /></dd></div>
          <div><dt>{t("speech")}</dt><dd>{t(card.can_speak ? "yes" : "no")}</dd></div>
        </dl>
      </div>
    </div>
    <div className="guide-tabs" role="group" aria-label={t("profile")}>
      {["overview", "traits", "loot", "illustration"].map(key =>
        <button key={key} aria-pressed={tab === key} onClick={() => setTab(key)}>
          {key === "illustration" && <Icon name="image" size={15} />}{t(key)}{key === "illustration" && art.promptChanged && " •"}
        </button>)}
    </div>
    {tab === "overview" && <>
      <dl className="guide-abilities">
        {["str", "dex", "con", "int", "wis", "cha"].map(key =>
          <div key={key}><dt>{t("narrative:stats." + key)}</dt><dd>{card.abilities?.[key] ?? "—"}</dd></div>)}
      </dl>
      {fields.map(([key, text]) => text && <section key={key}><h3>{t(key)}</h3><p>{text}</p></section>)}
    </>}
    {tab === "traits" && <>
      <section><h3>{t("skills")}</h3>
        {skills.length ? <dl className="guide-skills">{skills.map(([name, value]) =>
          <div key={name}><dt>{name}</dt><dd>{value}/10</dd></div>)}</dl> : <p>{t("unspecified")}</p>}
      </section>
      {["capabilities", "facts"].map(key => card[key]?.length > 0 && <section key={key}>
        <h3>{t(key)}</h3><ul className="wd-list">{card[key].map((text, i) => <li key={i}>{text}</li>)}</ul>
      </section>)}
    </>}
    {tab === "loot" && creatureLootRows(t, card).map(([key, value]) => key !== "creatureType" && value &&
      <section key={key}><h3>{t(key)}</h3><p>{value}</p></section>)}
    {tab === "illustration" && <Illustration card={card} busy={busy} {...art} />}
  </article>;
}

export default function CreatureGuide({ rows, onClose, confirmation, status, ...props }) {
  const { card, version, open } = props;
  const { t } = useTranslation("bestiary");
  const modal = useRef(null);
  const current = useRef(null);
  const index = rows.findIndex(row => row.id === card.id);
  useLayoutEffect(() => {
    const node = modal.current;
    node.showModal();
    return () => node.close();
  }, []);
  useLayoutEffect(() => {
    current.current?.scrollIntoView({ block: "nearest" });
  }, [card.id]);
  return <dialog ref={modal} className="creature-guide" aria-label={t("profile")}
    onCancel={e => { e.preventDefault(); onClose(); }}
    onMouseDown={e => { if (e.target === e.currentTarget) onClose(); }}>
    <div className="guide-content">
      <header className="guide-header">
        <strong>{t("profile")}</strong>
        <div className="guide-jump" hidden={!!confirmation}>
          <button className="icon-btn" disabled={index <= 0} aria-label={t("previous")} onClick={() => open("profile", rows[index - 1])}><Icon name="chevron-left" /></button>
          <select aria-label={t("species")} value={card.id} onChange={e => open("profile", rows.find(c => c.id === e.target.value))}>
            {rows.map(c => <option value={c.id} key={c.id}>{c.name}</option>)}
          </select>
          <button className="icon-btn" disabled={index < 0 || index === rows.length - 1} aria-label={t("next")} onClick={() => open("profile", rows[index + 1])}><Icon name="chevron-right" /></button>
        </div>
        <button className="icon-btn" aria-label={t("game:common.closeAria")} onClick={onClose}><Icon name="x" /></button>
      </header>
      <div className="guide-body" hidden={!!confirmation}>
        <nav className="guide-list" aria-label={t("species")}>
          {rows.map(row => <button key={row.id} aria-current={row.id === card.id ? "true" : undefined}
            ref={row.id === card.id ? current : null} onClick={() => { if (row.id !== card.id) open("profile", row); }}>
            <Portrait card={row} version={version} />
            <span>{row.name}<small>{creatureTypeLabel(t, row.creature_type) || t("unspecified")} · {t("strength")} {row.strength}</small></span>
            {row.id === card.id && <Icon name="chevron-right" size={14} />}
          </button>)}
        </nav>
        <GuideDetails key={card.id} {...props} />
      </div>
      {confirmation}
      <div className="guide-status">{status}</div>
    </div>
  </dialog>;
}
