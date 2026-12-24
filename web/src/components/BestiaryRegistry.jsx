import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { autoUpdate, computePosition, flip, offset, shift } from "@floating-ui/dom";
import { useTranslation } from "react-i18next";
import { maxCreatureStrength, initialSort, registryColumns, registryRows, registryTypes } from "../bestiaryRegistry.js";
import { maxBestiaryPackSize } from "../bestiaryFeed.js";
import { useCreatureFeed } from "./BestiaryFeed.jsx";
import { MemberFilters, portraitUrl, PortraitStatus } from "./BestiaryBrowse.jsx";
import { creatureTypeLabel, qualities } from "./CreatureLootFields.jsx";
import { sizes } from "./CreatureSizeField.jsx";
import Icon from "./Icon.jsx";
import "./bestiary-registry.css";

const headings = { name: "species", creature_type: "type", size: "size", strength: "strength", aggression: "behavior", loot_type: "loot", loot_quality: "quality" };

function sortValue(t, row, key) {
  if (key === "size") return sizes.indexOf(row.size || "medium");
  if (row[key] == null) return null;
  if (key === "loot_quality") return qualities.indexOf(row.loot_quality);
  if (key === "creature_type") return creatureTypeLabel(t, row.creature_type);
  if (key === "loot_type") return t("lootTypes." + row.loot_type);
  return row[key];
}

export function useRegistry(source, filters, type, version) {
  const { t, i18n } = useTranslation("bestiary");
  const [sort, setSort] = useState(initialSort);
  const result = useCreatureFeed(source, filters, version, undefined, maxBestiaryPackSize);
  useEffect(() => {
    if (result.more && !result.working && !result.error) result.loadMore();
  }, [result.more, result.working, result.error, result.loadMore, result.rows]);
  const types = useMemo(() => registryTypes(result.rows), [result.rows]);
  const rows = useMemo(() => registryRows(result.rows, type, sort, i18n.language, (row, key) => sortValue(t, row, key)),
    [result.rows, type, sort, i18n.language, t]);
  function changeSort(key) {
    setSort({ key, descending: key === sort.key ? !sort.descending : ["strength", "aggression", "loot_quality"].includes(key) });
  }
  return { ...result, rows, types, total: result.rows.length, sort, changeSort };
}

export function BookMenu({ label, children, trigger, primary, disabled }) {
  const id = useId();
  const anchor = useRef(null);
  const panel = useRef(null);
  const [open, setOpen] = useState(false);
  useLayoutEffect(() => {
    if (!open) return;
    const node = panel.current;
    const button = anchor.current;
    let active = true;
    const stop = autoUpdate(button, node, () => {
      computePosition(button, node, {
        strategy: "fixed", placement: "bottom-end", middleware: [offset(5), flip({ padding: 8 }), shift({ padding: 8 })],
      }).then(({ x, y }) => {
        if (active) Object.assign(node.style, { left: x + "px", top: y + "px", visibility: "visible" });
      });
    });
    return () => { active = false; stop(); node.style.visibility = "hidden"; };
  }, [open]);
  return <>
    <button type="button" ref={anchor} className={primary ? "btn primary" : "icon-btn"} disabled={disabled}
      aria-label={label} title={label} popoverTarget={id} aria-expanded={open}>
      {trigger || <Icon name="dots" />}
    </button>
    <div id={id} ref={panel} popover="auto" className="registry-menu" onToggle={e => setOpen(e.newState === "open")}
      onClick={e => { if (e.target.closest("button")) panel.current.hidePopover(); }}>
      {open && children}
    </div>
  </>;
}

export function RegistryToolbar({ book, books, choose, busy, open, onImport, onExport, filters, onChange, onReset }) {
  const { t } = useTranslation("bestiary");
  return <div className="registry-toolbar">
    <div className="registry-heading">
      <h1>{t("title")}</h1>
      {book && <label className="registry-book">
        <Icon name="book" size={15} /><span>{book.name}</span><Icon name="chevron-down" size={13} />
        <select aria-label={t("books")} value={book.id} onChange={e => choose(e.target.value)}>
          {books.map(b => <option value={b.id} key={b.id}>{b.name}</option>)}
        </select>
      </label>}
      <BookMenu label={t("bookActions")}>
        <button disabled={busy} onClick={() => open("create")}><Icon name="plus" />{t("newBook")}</button>
        <button disabled={busy} onClick={() => onImport(true)}><Icon name="upload" />{t("importBook")}</button>
        {book && <>
          <button disabled={busy} onClick={() => open("settings")}><Icon name="sliders" />{t("bookSettings")}</button>
          <button disabled={busy} onClick={() => onImport(false)}><Icon name="upload" />{t("importInto")}</button>
          <button disabled={busy} onClick={onExport}><Icon name="download" />{t("export")}</button>
        </>}
      </BookMenu>
    </div>
    {book && <>
      <MemberFilters filters={filters} onChange={onChange} onReset={onReset} registry />
      <div className="registry-actions">
        <button className="btn" disabled={busy} onClick={() => open("generate")}><Icon name="sparkles" size={15} />{t("generateAI")}</button>
        <BookMenu primary label={t("add")} disabled={busy} trigger={<><Icon name="plus" size={15} />{t("add")}<Icon name="chevron-down" size={13} /></>}>
          <button onClick={() => open("pick")}><Icon name="book" />{t("addFrom")}</button>
          <button onClick={() => open("species")}><Icon name="plus" />{t("newSpecies")}</button>
        </BookMenu>
      </div>
    </>}
  </div>;
}

export function TypeBar({ result, value, onChange }) {
  const { t } = useTranslation("bestiary");
  const { sort, changeSort } = result;
  const items = [["", result.total], ...result.types];
  if (value && !items.some(([key]) => key === value)) items.push([value, 0]);
  const label = type => type ? t("groups." + type, { defaultValue: creatureTypeLabel(t, type) }) : t("allSpecies");
  const countText = count => result.loading || result.more ? "…" : count;
  const active = items.findIndex(([type]) => type === value);
  if (active > 6) items.splice(6, 0, ...items.splice(active, 1));
  return <div className="registry-types" role="group" aria-label={t("creatureType")}>
    {items.slice(0, 7).map(([type, count]) => <button key={type} aria-pressed={type === value}
      onClick={() => { if (type !== value) onChange(type); }}>
      {label(type)}<span>{countText(count)}</span>
    </button>)}
    {items.length > 7 && <label className="registry-more">{t("moreTypes")}<Icon name="chevron-down" size={13} />
      <select aria-label={t("moreTypes")} value="" onChange={e => onChange(e.target.value)}>
        <option disabled value="">{t("moreTypes")}</option>
        {items.slice(7).map(([type, count]) => <option key={type} value={type}>{label(type)} · {countText(count)}</option>)}
      </select>
    </label>}
    <select className="registry-type-select" aria-label={t("creatureType")} value={value} onChange={e => onChange(e.target.value)}>
      {items.map(([type, count]) => <option key={type} value={type}>{label(type)} · {countText(count)}</option>)}
    </select>
    <div className="registry-mobile-sort">
      <select aria-label={t("sortBy")} value={sort.key} onChange={e => changeSort(e.target.value)}>
        {registryColumns.map(key => <option key={key} value={key}>{t(headings[key])}</option>)}
      </select>
      <button className="icon-btn" onClick={() => changeSort(sort.key)} aria-label={t("reverseSort")}>
        <Icon name={sort.descending ? "arrow-down" : "arrow-up"} />
      </button>
    </div>
  </div>;
}

export function Portrait({ card, version }) {
  const [failed, setFailed] = useState("");
  const url = card.image && portraitUrl(card.image, version);
  return url && failed !== url
    ? <img loading="lazy" src={url} alt="" onError={() => setFailed(url)} />
    : <span className="registry-placeholder"><Icon name="paw" size={20} /></span>;
}

export function Temper({ level }) {
  const { t } = useTranslation("bestiary");
  return <span className="registry-temper" data-level={level}>{t("temper." + level)}</span>;
}

export function SpeciesMenu({ card, open, busy }) {
  const { t } = useTranslation("bestiary");
  return <BookMenu label={t("speciesActions", { name: card.name })} disabled={busy}>
    <button onClick={() => open("edit", card)}><Icon name="pen" />{t("editSpecies")}</button>
    <button onClick={() => open("variant", card)}><Icon name="branch" />{t("duplicate")}</button>
    <button className="remove" onClick={() => open("remove", card)}><Icon name="trash" />{t("removeMember")}</button>
  </BookMenu>;
}

export function CreatureRegistry({ result, version, busy, selected, selectedCount, toggle, toggleAll, open }) {
  const { t } = useTranslation("bestiary");
  const { rows, sort, changeSort } = result;
  return (
    <table className="registry-table" aria-label={t("title")}>
      <thead><tr>
        <th><input type="checkbox" aria-label={t("selectLoaded")} title={t("selectLoaded")} checked={!!rows.length && selectedCount === rows.length}
          ref={node => { if (node) node.indeterminate = selectedCount > 0 && selectedCount < rows.length; }}
          disabled={!rows.length || result.more} onChange={toggleAll} /></th>
        {registryColumns.map(key => <th key={key} className={"col-" + key} scope="col"
          aria-sort={sort.key === key ? (sort.descending ? "descending" : "ascending") : undefined}>
          <button onClick={() => changeSort(key)}>{t(headings[key])}
            {sort.key === key && <Icon name={sort.descending ? "arrow-down" : "arrow-up"} size={13} />}
          </button>
        </th>)}
        <th aria-label={t("actions")} />
      </tr></thead>
      <tbody>{rows.map(card => <tr key={card.id} className={selected.has(card.id) ? "selected" : ""}
        onClick={e => {
          if (!e.target.closest("button, label, input, [popover]")) {
            e.currentTarget.querySelector(".registry-name").focus({ preventScroll: true });
            open("profile", card);
          }
        }}>
        <td><label><input type="checkbox" checked={selected.has(card.id)} aria-label={t("selectSpecies", { name: card.name })} onChange={() => toggle(card)} /></label></td>
        <td className="col-name"><button className="registry-name" onClick={() => open("profile", card)}>
          <Portrait card={card} version={version} />
          <span>{card.name}<small>{creatureTypeLabel(t, card.creature_type) || "—"} · {t("sizes." + (card.size || "medium"))}</small>
          {!card.image && <PortraitStatus status={card.image_status} />}</span>
        </button></td>
        <td className="col-creature_type">{creatureTypeLabel(t, card.creature_type) || "—"}</td>
        <td className="col-size">{t("sizes." + (card.size || "medium"))}</td>
        <td className="col-strength"><span className="registry-strength"><i style={{ "--power": card.strength * 100 / maxCreatureStrength + "%" }} />{card.strength}</span></td>
        <td className="col-aggression"><Temper level={card.aggression} /></td>
        <td className="col-loot_type">{card.loot_type ? t("lootTypes." + card.loot_type) : "—"}</td>
        <td className="col-loot_quality" data-quality={card.loot_quality}>{card.loot_quality ? t("qualities." + card.loot_quality) : "—"}</td>
        <td><SpeciesMenu card={card} busy={busy} open={open} /></td>
      </tr>)}</tbody>
    </table>
  );
}
