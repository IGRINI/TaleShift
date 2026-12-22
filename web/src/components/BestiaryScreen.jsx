import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import { bestiaryProgress, runBestiaryAction, subscribeBestiary } from "../bestiaryActivity.js";
import { creatureMetadata, defaultCreaturePrompt, downloadPack, drawCreature, generateSpecies, imageData, requireOk, reviseSpecies } from "../bestiaryImages.js";
import BestiaryActivity from "./BestiaryActivity.jsx";
import { CatalogPicker, emptyFilters } from "./BestiaryBrowse.jsx";
import { CreatureRegistry, RegistryToolbar, TypeBar, useRegistry } from "./BestiaryRegistry.jsx";
import CreatureGuide from "./CreatureGuide.jsx";
import { maxBestiarySelection, toggleLoadedSelection } from "../bestiaryFeed.js";
import BestiaryRevisionForm from "./BestiaryRevisionForm.jsx";
import { CollectionForm, CreatureForm } from "./BestiaryEditors.jsx";
import { NARRATIVE, LEGACY } from "./RulesetPicker.jsx";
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
    Promise.all([NARRATIVE, LEGACY].map(mode => api.worlds(mode))).then(result => {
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
  const [type, setType] = useState("");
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
  const result = useRegistry(book?.id, filters, type, version + reload);
  const workspace = useRef(null);
  useEffect(() => { workspace.current.scrollTop = 0; }, [bookId, type, filters, result.sort]);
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
    if (!dialog || dialog.type === "profile") return;
    const close = e => {
      if (e.key !== "Escape") return;
      if (discarding) setDiscarding(false);
      else closeDialog();
    };
    document.addEventListener("keydown", close);
    return () => document.removeEventListener("keydown", close);
  }, [dialog, discarding, busy]);

  function choose(id) {
    setBookId(id); resetRegistry(); show(null);
  }
  function resetRegistry() {
    setType("");
    setFilters(emptyFilters);
    setSelection([]);
  }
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
    }, result => { if (asNew) choose(result.collection.id); else { resetRegistry(); show(null); } });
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
  const selectedCount = result.rows.filter(card => selectedSet.has(card.id)).length;
  const outsideView = selection.length - selectedCount;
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
  const confirmation = discarding && <div className="book-form"><p>{t("discardPrompt")}</p><div className="book-tools">
    <button className="btn primary" autoFocus onClick={() => setDiscarding(false)}>{t("keepEditing")}</button>
    <button className="btn" onClick={() => show(afterDiscard.current)}>{t("discard")}</button></div></div>;
  return <main className="bestiary-screen">
    <RegistryToolbar book={book} books={books} choose={choose} busy={busy} open={open} filters={filters} onChange={setFilters}
      onReset={() => { setFilters(emptyFilters); setType(""); }}
      onImport={asNew => (asNew ? newFile : memberFile).current?.click()}
      onExport={() => runBestiaryAction(async () => downloadPack(requireOk(await api.exportBestiary(bookId)), bookId), { writes: false })} />
    <input hidden ref={newFile} type="file" accept=".json,application/json" onChange={e => importFile(e, true)} />
    <input hidden ref={memberFile} type="file" accept=".json,application/json" onChange={e => importFile(e, false)} />
    {book && <TypeBar result={result} value={type} onChange={setType} />}
    {!!selection.length && <div className="book-selection">
      <strong>{t("selected", { count: selection.length })}</strong>
      {outsideView > 0 && !result.loading && !result.more && <span>{t("outsideView", { count: outsideView })}</span>}
      <button className="btn" disabled={busy || selectionTooLarge} onClick={() => open("revise")}><Icon name="sparkles" size={14} />{t("reviseSelected")}</button>
      <button className="btn" disabled={busy || selectionTooLarge || !otherBooks.length} onClick={() => open("copy")}>{t("copy")}</button>
      <button className="btn" disabled={busy || selectionTooLarge} onClick={() => open("assign")}>{t("assign")}</button>
      <button className="btn" disabled={busy || !imageEnabled} onClick={() => redraw(selection)}>{t("drawSelected")}</button>
      <button className="btn quiet" onClick={() => setSelection([])}>{t("clear")}</button>
      {selectionTooLarge && <small>{t("selectionLimit", { limit: maxBestiarySelection })}</small>}
    </div>}
    <section className="book-workspace" aria-label={t("title")} ref={workspace}>
      {book?.description && <p className="registry-description">{book.description}</p>}
      {!dialog && status}
      {(bookError || result.error) && <button className="btn" onClick={bookError ? () => setReload(n => n + 1) : result.retry}>{t("retry")}</button>}
      {!ready || (book && result.loading) ? <p role="status">{t("loading")}</p> : book ? <>
        {!result.rows.length && !result.error && <p className="book-empty">{t(result.more ? "loading" : type || Object.values(filters).some(Boolean) ? "empty" : "emptyBook")}</p>}
        {!!result.rows.length && <CreatureRegistry result={result} version={version + reload} busy={busy}
          selected={selectedSet} selectedCount={selectedCount} toggle={toggle} open={open}
          toggleAll={() => setSelection(rows => toggleLoadedSelection(rows, result.rows, c => c.id))} />}
      </> : !bookError && <p className="book-empty">{t("chooseBook")}</p>}
    </section>
    {dialog?.type === "profile" ? <CreatureGuide card={currentCard} rows={result.rows} open={open} version={version + reload}
      confirmation={confirmation} status={status} onClose={discarding ? () => setDiscarding(false) : closeDialog}
      busy={busy} imageEnabled={imageEnabled} prompt={promptDraft ?? savedPrompt} promptChanged={promptDraft !== null}
      onPromptChange={changePrompt} onSavePrompt={() => applyPrompt()} onResetPrompt={() => applyPrompt({ reset: true })}
      onDraw={() => applyPrompt({ draw: true })} onUpload={file => save(async () => api.setCreatureImage(currentCard.id, await imageData(file), bookId), () => {})} />
      : dialog && <Modal wide={["edit","species","variant","pick"].includes(dialog.type)} className="book-dialog"
      title={t(titles[dialog.type])} subtitle={dialog.type === "generate" ? book?.name : undefined} onClose={closeDialog}>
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
        save(() => api.addBestiaryMembers(bookId, ids, source === "*" ? undefined : source), () => { resetRegistry(); show(null); })} />}
      {["species","edit","variant"].includes(dialog.type) && <CreatureForm key={dialog.type} creature={dialog.type === "edit" || dialog.type === "variant" ? currentCard : null}
        duplicate={dialog.type === "variant"} busy={busy} onSubmit={data => save(() => saveSpecies(data), () => { resetRegistry(); show(null); })} />}
      {dialog.type === "generate" && <GenerateForm busy={busy} onGenerate={(brief, count) => save(
        report => generateSpecies({ brief, count, collection_id: bookId, ...binding }, report),
        () => { resetRegistry(); show(null); }, { activity: { subject: book.name } })} />}
      {dialog.type === "remove" && <div className="book-form"><p>{t("confirmRemove", { name: currentCard.name, book: book.name })}</p>
        <button className="btn danger" disabled={busy} onClick={() => save(() => api.removeBestiaryCreature(bookId, currentCard.id), () => {
          setSelection(rows => rows.filter(c => c.id !== currentCard.id)); show(null);
        })}>{t("removeMember")}</button></div>}
      {(dialog.type === "copy" || dialog.type === "assign") && <Destination targets={otherBooks} busy={busy} world={dialog.type === "assign"}
        onApply={target => save(() => dialog.type === "copy" ? api.addBestiaryMembers(target, selectedIds, bookId) : api.assignBestiaryMembers(bookId, selectedIds, target))} />}
      </div>
      {confirmation}
      {status}
    </Modal>}
  </main>;
}
