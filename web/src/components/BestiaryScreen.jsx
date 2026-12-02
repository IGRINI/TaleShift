import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import { bestiaryProgress, runBestiaryAction, subscribeBestiary } from "../bestiaryActivity.js";
import { creatureMetadata, defaultCreaturePrompt, downloadPack, drawCreature, generateSpecies, imageData, requireOk, reviseSpecies } from "../bestiaryImages.js";
import BestiaryActivity from "./BestiaryActivity.jsx";
import { CatalogPicker, CreatureCard, CreatureDetails, emptyFilters, MemberFilters } from "./BestiaryBrowse.jsx";
import { FeedEnd, useCreatureFeed } from "./BestiaryFeed.jsx";
import { maxBestiarySelection, toggleLoadedSelection } from "../bestiaryFeed.js";
import BestiaryRevisionForm from "./BestiaryRevisionForm.jsx";
import { CollectionForm, CreatureForm } from "./BestiaryEditors.jsx";
import { LEGACY, FATE, NARRATIVE } from "./RulesetPicker.jsx";
import Icon from "./Icon.jsx";
import Modal from "./Modal.jsx";
import "./bestiary-screen.css";

function GenerateForm({ busy, onGenerate }) {
  const { t } = useTranslation("bestiary");
  const [brief, setBrief] = useState("");
  const [count, setCount] = useState(1);
  return <form className="book-form" onSubmit={e => { e.preventDefault(); onGenerate(brief.trim(), Number(count)); }}>
    <label>{t("settingBrief")}<textarea autoFocus name="brief" required disabled={busy} value={brief} maxLength={8000}
      placeholder={t("settingExample")} onChange={e => setBrief(e.target.value)} /></label>
    <label>{t("count")}<input name="count" type="number" required disabled={busy} min="1" max="20" value={count} onChange={e => setCount(e.target.value)} /></label>
    <button className="btn primary" disabled={busy || !brief.trim()}>{t("generate")}</button>
  </form>;
}

function Destination({ targets, busy, onApply, world }) {
  const { t } = useTranslation("bestiary");
  const [target, setTarget] = useState("");
  const [worlds, setWorlds] = useState(null);
  const [error, setError] = useState("");
  useEffect(() => {
    if (!world) return;
    let active = true;
    Promise.all([LEGACY, FATE, NARRATIVE].map(mode => api.worlds(mode))).then(result => {
      if (active) setWorlds(result.flatMap(r => requireOk(r).worlds));
    }).catch(e => { if (active) setError(e.message); });
    return () => { active = false; };
  }, [world]);
  const choices = world ? worlds : targets;
  return <form className="book-form" onSubmit={e => { e.preventDefault(); onApply(target); }}>
    {error && <p role="alert">{error}</p>}
    {choices == null ? <p role="status">{t("working")}</p> : choices.length ? <label>{t(world ? "scope" : "destinationBook")}
      <select value={target} onChange={e => setTarget(e.target.value)} required><option value="">{t("choose")}</option>
        {choices.map(b => <option key={b.id} value={b.id}>{b.title || b.name}</option>)}</select></label> : <p>{t(world ? "noWorlds" : "noOtherBooks")}</p>}
    <button className="btn primary" disabled={busy || !target}>{t(world ? "assign" : "copy")}</button>
  </form>;
}

export default function BestiaryScreen({ binding, imageEnabled }) {
  const { t } = useTranslation("bestiary");
  const { busy, version, error: actionError, saved, activity } = useSyncExternalStore(subscribeBestiary, bestiaryProgress);
  const [books, setBooks] = useState([]);
  const [bookId, setBookId] = useState(() => { try { return localStorage.getItem("taleshift.bestiary") || "default"; } catch { return "default"; } });
  const [bookError, setBookError] = useState("");
  const [reload, setReload] = useState(0);
  const [ready, setReady] = useState(false);
  const [filters, setFilters] = useState(emptyFilters);
  const [selection, setSelection] = useState([]);
  const [dialog, setDialog] = useState(null);
  const [discarding, setDiscarding] = useState(false);
  const [promptDraft, setPromptDraft] = useState(null);
  const newFile = useRef(null);
  const memberFile = useRef(null);
  const viewToken = useRef(0);
  const dirty = useRef(false);
  const afterDiscard = useRef(null);
  const book = books.find(b => b.id === bookId);
  const result = useCreatureFeed(book?.id, filters, version + reload);
  const currentCard = dialog?.card && (result.rows.find(c => c.id === dialog.card.id) || dialog.card);
  const savedPrompt = currentCard && (currentCard.image_prompt || defaultCreaturePrompt(currentCard));

  useEffect(() => {
    const controller = new AbortController();
    api.bestiaries(controller.signal).then(result => {
      if (controller.signal.aborted) return;
      const list = requireOk(result).collections;
      setBooks(list); setReady(true); setBookError("");
      setBookId(id => list.some(b => b.id === id) ? id : (list.find(b => b.id === "default") || list[0])?.id || "");
    }).catch(e => { if (!controller.signal.aborted) { setBookError(e.message); setReady(true); } });
    return () => controller.abort();
  }, [version, reload]);
  useEffect(() => { try { if (bookId) localStorage.setItem("taleshift.bestiary", bookId); } catch {} }, [bookId]);
  useEffect(() => () => { viewToken.current++; }, []);
  function show(next) {
    viewToken.current++; dirty.current = false; afterDiscard.current = null;
    setPromptDraft(null); setDiscarding(false); setDialog(next);
  }
  function closeDialog() {
    if (dirty.current) { afterDiscard.current = null; setDiscarding(true); }
    else show(null);
  }
  useEffect(() => {
    if (!dialog) return;
    const close = e => {
      if (e.key !== "Escape") return;
      if (discarding) setDiscarding(false);
      else closeDialog();
    };
    document.addEventListener("keydown", close);
    return () => document.removeEventListener("keydown", close);
  }, [dialog, discarding, busy]);

  function choose(id) {
    setBookId(id); setSelection([]); setFilters(emptyFilters); show(null);
  }
  function filter(values) { setFilters(values); setSelection([]); }
  function toggle(card) {
    setSelection(rows => rows.some(c => c.id === card.id) ? rows.filter(c => c.id !== card.id) : [...rows, card]);
  }
  function save(operation, done = () => show(null), options) {
    const token = viewToken.current;
    return runBestiaryAction(async report => {
      const result = requireOk(await operation(report));
      if (viewToken.current === token && !result.cancelled) done(result);
    }, options);
  }
  function importFile(event, asNew) {
    const file = event.target.files?.[0]; event.target.value = "";
    if (!file) return;
    save(async () => {
      const input = JSON.parse(await file.text());
      if (asNew && input?.format !== "taleshift.bestiary-collection.v1") throw new Error(t("useMemberImport"));
      const pack = Array.isArray(input) ? { format: "taleshift.bestiary.v1", creatures: input } : input;
      return asNew ? api.importBestiary(pack) : api.importBestiaryMembers(bookId, pack);
    }, result => { if (asNew) choose(result.collection.id); else { filter(emptyFilters); show(null); } });
  }
  function redraw(cards) {
    runBestiaryAction(async report => {
      for (const [i, card] of cards.entries()) {
        report({ stage: "drawing", name: card.name, current: i + 1, total: cards.length });
        await drawCreature(card, binding, t, bookId, undefined, report);
        if (cards.length > 1) setReload(n => n + 1);
      }
    }, { activity: { subject: book.name } });
  }
  function open(type, card) {
    const next = { type, card };
    if (dirty.current) { afterDiscard.current = next; setDiscarding(true); }
    else show(next);
  }
  function changePrompt(text) {
    const draft = text === savedPrompt ? null : text;
    setPromptDraft(draft); dirty.current = draft !== null;
  }
  function applyPrompt({ draw = false, reset = false } = {}) {
    const token = viewToken.current;
    const stored = currentCard.image_prompt || "";
    const desired = reset ? "" : promptDraft === null ? stored : promptDraft.trim();
    const prompt = desired === defaultCreaturePrompt(currentCard) ? "" : desired;
    const card = currentCard;
    runBestiaryAction(async report => {
      if (stored !== prompt) {
        if (draw) report({ stage: "save_prompt" });
        requireOk(await api.setBestiaryImagePrompt(bookId, card.id, prompt));
        if (token === viewToken.current) {
          setDialog(d => ({ ...d, card: { ...card, image_prompt: prompt } }));
          setReload(n => n + 1);
        }
      }
      if (token === viewToken.current) { dirty.current = false; setPromptDraft(null); }
      if (draw) await drawCreature(card, binding, t, bookId, undefined, report);
    }, { activity: draw ? { subject: card.name } : null });
  }
  async function saveSpecies(data) {
    if (dialog.type === "edit") {
      const expected = creatureMetadata(dialog.card);
      const result = await api.updateBestiaryCreature(bookId, expected.id, data, expected);
      if (result.httpStatus === 409) {
        setReload(n => n + 1);
        throw new Error(t("concurrentEdit"));
      }
      return result;
    }
    if (dialog.type === "variant" && (currentCard.image || currentCard.image_prompt)) {
      const { creature } = requireOk(await api.bestiaryMember(bookId, currentCard.id));
      return api.createBestiaryCreature(bookId, { ...data, image: creature.image, image_prompt: creature.image_prompt || undefined });
    }
    return api.createBestiaryCreature(bookId, data);
  }
  const selectedIds = selection.map(c => c.id);
  const selectedSet = new Set(selectedIds);
  const selectionTooLarge = selection.length > maxBestiarySelection;
  const otherBooks = books.filter(b => b.id !== bookId);
  const notice = (!activity && actionError) || bookError || result.error;
  const status = <>
    {notice && <p role="alert" className="lib-notice lib-notice--error">{notice}</p>}
    {activity ? <BestiaryActivity revisionFormVisible={dialog?.type === "revise" && !discarding} /> : !notice && (busy || saved)
      ? <p className="book-status" role="status">{t(busy ? "working" : "saved")}</p> : null}
  </>;
  const titles = { create: "newBook", settings: "bookSettings", pick: "addFrom", species: "newSpecies", edit: "editSpecies", variant: "duplicate",
    generate: "generate", revise: "reviseSelected", remove: "removeMember", removeBook: "deleteBook", copy: "copy", assign: "assign" };
  return <main className="bestiary-screen">
    <aside className="book-shelf"><h2><Icon name="paw" size={19} />{t("books")}</h2>
      <div className="book-shelf-list">{books.map(b => <button key={b.id} className={b.id === bookId ? "chosen" : ""} onClick={() => choose(b.id)} aria-current={b.id === bookId ? "true" : undefined}>
        <Icon name="book" size={15} /><span>{b.name}</span>{Number.isInteger(b.creature_count) && <small>{b.creature_count}</small>}</button>)}</div>
      <div className="book-shelf-actions"><button className="btn" disabled={busy} onClick={() => open("create")}><Icon name="plus" size={14} />{t("newBook")}</button>
        <button className="btn quiet" disabled={busy} onClick={() => newFile.current?.click()}><Icon name="upload" size={14} />{t("importBook")}</button></div>
      <input hidden ref={newFile} type="file" accept=".json,application/json" onChange={e => importFile(e, true)} />
    </aside>
    <section className="book-workspace" aria-label={t("title")}>
      {book && <>
        <header className="book-heading"><div><h2>{book.name}</h2>{book.description && <p>{book.description}</p>}</div>
          <div className="book-tools">
            <button className="btn" disabled={busy} onClick={() => open("settings")}><Icon name="sliders" size={14} />{t("bookSettings")}</button>
            <button className="btn" disabled={busy} onClick={() => runBestiaryAction(async () => downloadPack(requireOk(await api.exportBestiary(bookId)), bookId), { writes: false })}><Icon name="download" size={14} />{t("export")}</button>
            <button className="btn" disabled={busy} onClick={() => memberFile.current?.click()}><Icon name="upload" size={14} />{t("importInto")}</button>
            <input hidden ref={memberFile} type="file" accept=".json,application/json" onChange={e => importFile(e, false)} />
          </div></header>
        <div className="book-toolbar"><MemberFilters filters={filters} onChange={setFilters} />
          <div className="book-tools">
            <button className="btn primary" disabled={busy} onClick={() => open("pick")}><Icon name="plus" size={14} />{t("addFrom")}</button>
            <button className="btn" disabled={busy} onClick={() => open("species")}>{t("newSpecies")}</button>
            <button className="btn" disabled={busy} onClick={() => open("generate")}><Icon name="sparkles" size={14} />{t("generate")}</button>
          </div></div>
        {Boolean(result.rows.length || selection.length) && <div className="book-selection">
          <label><input type="checkbox" disabled={!result.rows.length}
            checked={!!result.rows.length && result.rows.every(c => selectedSet.has(c.id))}
            onChange={() => setSelection(rows => toggleLoadedSelection(rows, result.rows, c => c.id))} />{t("selectLoaded")}</label>
          {!!selection.length && <><strong>{t("selected", { count: selection.length })}</strong>
            <button className="btn" disabled={busy || selectionTooLarge} onClick={() => open("revise")}><Icon name="sparkles" size={14} />{t("reviseSelected")}</button>
            <button className="btn" disabled={busy || selectionTooLarge || !otherBooks.length} onClick={() => open("copy")}>{t("copy")}</button>
            <button className="btn" disabled={busy || selectionTooLarge} onClick={() => open("assign")}>{t("assign")}</button>
            <button className="btn" disabled={busy || !imageEnabled} onClick={() => redraw(selection)}>{t("drawSelected")}</button>
            <button className="btn quiet" onClick={() => setSelection([])}>{t("clear")}</button></>}
          {selectionTooLarge && <small>{t("selectionLimit", { limit: maxBestiarySelection })}</small>}
        </div>}
      </>}
      {!dialog && status}
      {bookError && <button className="btn" onClick={() => setReload(n => n + 1)}>{t("retry")}</button>}
      {!ready || (book && result.loading) ? <p role="status">{t("loading")}</p> : book ? <>
        {!result.rows.length && !result.error && <p className="book-empty">{t(Object.values(filters).some(Boolean) ? "empty" : "emptyBook")}</p>}
        <div className="book-grid">{result.rows.map(card => <CreatureCard key={card.id} card={card} version={version + reload}
          selected={selectedSet.has(card.id)} onToggle={() => toggle(card)} onOpen={() => open("profile", card)} />)}</div>
        <FeedEnd result={result} />
      </> : !bookError && <p className="book-empty">{t("chooseBook")}</p>}
    </section>
    {dialog && <Modal wide={["profile","edit","species","variant","pick"].includes(dialog.type)} className="book-dialog"
      title={dialog.type === "profile" ? currentCard.name : t(titles[dialog.type])} subtitle={dialog.type === "generate" ? book?.name : undefined} onClose={closeDialog}>
      <div hidden={discarding} onChangeCapture={() => { if (["create","settings","species","edit","variant","generate","revise"].includes(dialog.type)) dirty.current = true; }}>
      {dialog.type === "revise" && <BestiaryRevisionForm count={selectedIds.length} busy={busy} activity={activity} onCancel={() => show(null)} onSubmit={prompt => save(
        report => reviseSpecies({ ids: selectedIds, prompt, collection_id: bookId, ...binding }, report),
        () => { dirty.current = false; }, { activity: { subject: book.name } })} />}
      {dialog.type === "create" && <CollectionForm busy={busy} onSubmit={data => save(() => api.createBestiary(data), r => choose(r.collection.id))} />}
      {dialog.type === "settings" && <><CollectionForm key={bookId} book={book} busy={busy} onSubmit={data => save(() => api.updateBestiary(bookId, data))} />
        {bookId !== "default" && <button className="btn danger book-delete" disabled={busy} onClick={() => open("removeBook")}>{t("deleteBook")}</button>}</>}
      {dialog.type === "removeBook" && <div className="book-form"><p>{t("confirmDeleteBook", { name: book.name })}</p>
        <button className="btn danger" disabled={busy} onClick={() => save(() => api.deleteBestiary(bookId), () => choose("default"))}>{t("deleteBook")}</button></div>}
      {dialog.type === "pick" && <CatalogPicker book={book} books={books} busy={busy} version={version} onAdd={(ids, source) =>
        save(() => api.addBestiaryMembers(bookId, ids, source === "*" ? undefined : source), () => { filter(emptyFilters); show(null); })} />}
      {["species","edit","variant"].includes(dialog.type) && <CreatureForm key={dialog.type} creature={dialog.type === "edit" || dialog.type === "variant" ? currentCard : null}
        duplicate={dialog.type === "variant"} busy={busy} onSubmit={data => save(() => saveSpecies(data), () => { filter(emptyFilters); show(null); })} />}
      {dialog.type === "generate" && <GenerateForm busy={busy} onGenerate={(brief, count) => save(
        report => generateSpecies({ brief, count, collection_id: bookId, ...binding }, report),
        () => { filter(emptyFilters); show(null); }, { activity: { subject: book.name } })} />}
      {dialog.type === "profile" && <CreatureDetails card={currentCard} version={version + reload} busy={busy} imageEnabled={imageEnabled}
        prompt={promptDraft ?? savedPrompt} promptChanged={promptDraft !== null} onPromptChange={changePrompt}
        onSavePrompt={() => applyPrompt()} onResetPrompt={() => applyPrompt({ reset: true })}
        onEdit={() => open("edit", currentCard)} onDuplicate={() => open("variant", currentCard)} onRemove={() => open("remove", currentCard)}
        onDraw={() => applyPrompt({ draw: true })} onUpload={file => save(async () => api.setCreatureImage(currentCard.id, await imageData(file), bookId), () => {})} />}
      {dialog.type === "remove" && <div className="book-form"><p>{t("confirmRemove", { name: currentCard.name, book: book.name })}</p>
        <button className="btn danger" disabled={busy} onClick={() => save(() => api.removeBestiaryCreature(bookId, currentCard.id), () => {
          setSelection(rows => rows.filter(c => c.id !== currentCard.id)); show(null);
        })}>{t("removeMember")}</button></div>}
      {(dialog.type === "copy" || dialog.type === "assign") && <Destination targets={otherBooks} busy={busy} world={dialog.type === "assign"}
        onApply={target => save(() => dialog.type === "copy" ? api.addBestiaryMembers(target, selectedIds, bookId) : api.assignBestiaryMembers(bookId, selectedIds, target))} />}
      </div>
      {discarding && <div className="book-form"><p>{t("discardPrompt")}</p><div className="book-tools">
        <button className="btn primary" autoFocus onClick={() => setDiscarding(false)}>{t("keepEditing")}</button>
        <button className="btn" onClick={() => show(afterDiscard.current)}>{t("discard")}</button></div></div>}
      {status}
    </Modal>}
  </main>;
}
