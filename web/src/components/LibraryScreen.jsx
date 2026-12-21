import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { buildLibraryCatalog } from "../libraryCatalog.js";
import { localizeServerMessage } from "../serverMessages.js";
import useAsyncSearch from "../useAsyncSearch.js";
import { Avatar, Collection, Gallery, HeroRow, More } from "./LibraryGallery.jsx";
import { characterMeta, characterTitle, storyTitle, worldTitle } from "./WizCard.jsx";
import Icon from "./Icon.jsx";
import SearchField from "./SearchField.jsx";
import SearchSkeleton from "./SearchSkeleton.jsx";
import "./library.css";

const titles = { world: worldTitle, story: storyTitle, character: characterTitle };
const types = Object.keys(titles);

function indexed(items) {
  return new Map(items.map(item => [String(item.id), item]));
}

function LibraryActions({ menu, handlers, onClose, origin, unavailable, locked }) {
  const { t } = useTranslation("library");
  const { entity, kind } = menu;
  const title = entity ? titles[kind](entity, t) : t("title");
  const [confirming, setConfirming] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const dialog = useRef(null);
  const cancel = useRef(null);

  useEffect(() => {
    const node = dialog.current;
    node.showModal();
    return () => node.close();
  }, []);
  useEffect(() => {
    if (confirming) cancel.current?.focus();
  }, [confirming]);

  const dismiss = () => {
    if (!deleting) onClose();
  };
  const remove = async () => {
    if (locked || deleting) return;
    setDeleting(true);
    try {
      await handlers.onDelete(entity, kind);
      onClose();
    } finally {
      setDeleting(false);
    }
  };

  function choice(icon, label, action, style = "") {
    return (
      <button type="button" className={`lib-action ${style}`} disabled={locked} onClick={() => {
        dialog.current.close();
        onClose();
        action();
      }}>
        <Icon name={icon} />{label}
      </button>
    );
  }

  const sheet = entity?.payload?.player_character;
  const background = [sheet?.background, sheet?.personality].find(value => typeof value === "string" && value.trim());
  const canEdit = kind !== "story" || (entity?.world_ref && entity.kind === "authored" && !unavailable);

  return (
    <dialog ref={dialog} className="lib-actions" aria-labelledby="lib-actions-title"
      onCancel={event => { event.preventDefault(); dismiss(); }}
      onClick={event => {
        if (event.target !== dialog.current) return;
        const box = event.currentTarget.getBoundingClientRect();
        if (event.clientX < box.left || event.clientX > box.right || event.clientY < box.top || event.clientY > box.bottom) dismiss();
      }}>
      <div className="lib-row">
        {kind === "character" && <Avatar hero={entity} />}
        <h2 id="lib-actions-title">{confirming ? t(`delete.${kind}Title`) : title}</h2>
        <span className="lib-fill" />
        <button type="button" className="lib-icon" aria-label={t("game:common.closeAria")} disabled={deleting} onClick={dismiss}>
          <Icon name="x" size={18} />
        </button>
      </div>
      {confirming ? <>
        <p><b>{title}</b></p>
        <p>{t(`delete.${kind}Note`)}</p>
        <div className="lib-choices">
          <button type="button" className="lib-action" ref={cancel} disabled={deleting} onClick={dismiss}>
            {t("actions.cancel")}
          </button>
          <button type="button" className="lib-action danger" disabled={locked || deleting} onClick={remove}>
            <Icon name="trash" />{deleting ? t("delete.inProgress") : t("actions.delete")}
          </button>
        </div>
      </> : !entity ? (
        <div className="lib-choices">
          {choice("book", t("actions.createStoryBare"), () => handlers.onCreate("story"))}
          {choice("user", t("actions.createCharacterBare"), () => handlers.onCreate("character"))}
          {choice("upload", t("import.action"), handlers.importFile)}
          {choice("folder", t("actions.openFolder"), handlers.onReveal)}
          {choice("paw", t("bestiary:title"), handlers.onBestiary)}
        </div>
      ) : <>
        {kind === "character" && <>
          <p>{[characterMeta(entity, t), origin(entity)].filter(Boolean).join(" · ")}</p>
          {background && <p>{background}</p>}
        </>}
        {unavailable && <p>{t("gallery.missingWorld")}</p>}
        <div className="lib-choices">
          {kind !== "story" && choice("play", t("actions.play"), () => handlers.onPlay(entity, kind), "primary")}
          {canEdit && choice("pen", t("actions.studio"), () => handlers.onOpenStudio(entity, kind))}
          {kind === "character" && handlers.onRename &&
            choice("user", t("actions.rename"), () => handlers.onRename(entity, kind))}
          {choice("download", t("actions.export"), () => handlers.onExport(entity, kind))}
          {kind === "story" && !unavailable &&
            choice("globe", t("actions.exportWithWorld"), () => handlers.onExport(entity, kind, { bake: true }))}
          <button type="button" className="lib-action danger" disabled={locked} onClick={() => setConfirming(true)}>
            <Icon name="trash" />{t("actions.delete")}
          </button>
        </div>
      </>}
    </dialog>
  );
}

function SearchResults({ result, index, catalog, origin, navigate, show }) {
  const { t } = useTranslation("library");
  if (result.initialLoading) return <SearchSkeleton variant="cards" count={3} />;
  if (result.error) return <div role="alert" className="lib-status lib-status--error">{result.error}</div>;
  const matches = result.items.filter(item => types.includes(item.type) && index[item.type].has(String(item.id)));
  return (
    <div className="lib-results">
      <div className="lib-sect">
        <h3>{t("gallery.results")}</h3><span className="lib-num">{result.total}</span>
      </div>
      {!matches.length && <p className="lib-empty">{t("search.noMatchesLibrary")}</p>}
      {matches.map(({ type, id, snippet }) => {
        const entity = index[type].get(String(id));
        const key = `${type}:${id}`;
        if (type === "character") return <HeroRow key={key} hero={entity} origin={origin(entity)} show={show} />;
        const story = type === "story";
        const worldId = String(story ? entity.world_ref?.id ?? "" : id);
        const parent = catalog.byWorld.get(worldId)?.world;
        const section = parent ? "world" : worldId ? "lost" : "classics";
        const caption = !story ? t("entities.world") : parent ? worldTitle(parent, t) : t(`gallery.${section}`);
        return (
          <button type="button" key={key} className="lib-hero"
            onClick={() => navigate({ section, worldId, storyId: story ? String(id) : undefined })}>
            <Icon name={story ? "book" : "globe"} />
            <div>
              <b>{titles[type](entity, t)}</b>
              <small>{[caption, snippet].filter(Boolean).join(" · ")}</small>
            </div>
            <span className="lib-fill" /><Icon name="arrow-right" />
          </button>
        );
      })}
    </div>
  );
}

export default function LibraryScreen({
  location,
  onNavigate,
  rulesetPicker,
  rulesetId,
  worlds = [],
  stories = [],
  characters = [],
  busy = false,
  worldsLoading,
  worldsError,
  storiesLoading,
  storiesError,
  charactersLoading,
  charactersError,
  onImport,
  ...handlers
}) {
  const { t } = useTranslation("library");
  const [query, setQuery] = useState("");
  const [menu, setMenu] = useState(null);
  const [importing, setImporting] = useState(false);
  const [notice, setNotice] = useState(null);
  const inputRef = useRef(null);
  const importInput = useRef(null);
  const loading = worldsLoading || storiesLoading || charactersLoading;
  const error = [worldsError, storiesError, charactersError].filter(Boolean).join(" · ");
  const locked = busy || importing;
  const catalog = useMemo(() => buildLibraryCatalog(worlds, stories, characters), [worlds, stories, characters]);
  const index = useMemo(() => ({
    world: indexed(worlds), story: indexed(stories), character: indexed(characters),
  }), [worlds, stories, characters]);
  const searchActive = !!query.trim();
  const refresh = useMemo(() => [worlds, stories, characters].flat()
    .map(item => `${item.id}:${item.updated_at || item.version || ""}`).join("|"), [worlds, stories, characters]);
  const result = useAsyncSearch({
    q: query, scope: "library", ruleset_id: rulesetId, types, limit: 50, _refresh: refresh,
  }, { enabled: searchActive, delay: 200 });

  useEffect(() => {
    const onKey = event => {
      if (event.key !== "/" || event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey
        || event.target.isContentEditable || event.target.closest?.("input,textarea,select")
        || document.querySelector("dialog[open],[aria-modal=true]")) return;
      event.preventDefault();
      inputRef.current?.focus();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  function origin(hero) {
    const storyId = hero.story_ref?.id;
    const worldId = hero.world_ref?.id;
    const story = index.story.get(String(storyId ?? ""));
    const world = index.world.get(String(worldId ?? ""));
    if (story && !catalog.lost.stories.includes(story)) return storyTitle(story, t);
    return [
      world ? worldTitle(world, t) : (worldId || story) && t("cards.worldUnavailable"),
      storyId && (!story || world) && t("cards.storyUnavailable"),
    ].filter(Boolean).join(" · ");
  }

  function navigate(next) {
    setQuery("");
    setNotice(null);
    onNavigate(next);
  }
  const actions = {
    locked,
    play: handlers.onPlay,
    playFree: handlers.onPlayFree,
    create(kind, context) {
      if (context.storyId) onNavigate({ ...location, storyId: context.storyId });
      handlers.onCreate(kind, context);
    },
    menu: (kind, entity) => setMenu({ kind, entity }),
  };
  const importFile = async event => {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file || locked) return;
    setImporting(true);
    setNotice(null);
    try {
      let data;
      try {
        data = await onImport(file, false);
      } catch (e) {
        const collision = e?.collision || e?.status === 409 || /already exists|уже существует/i.test(e?.message || "");
        if (!collision) throw e;
        if (!window.confirm(t("import.replaceConfirm"))) return;
        data = await onImport(file, true);
      }
      const label = data?.kind === "story" ? "successStory" : data?.kind === "character" ? "successCharacter" : "successWorld";
      setNotice({ message: t(`import.${label}`) });
    } catch (e) {
      setNotice({ message: localizeServerMessage(e, t, { fallbackText: t("import.failed") }), error: true });
    } finally {
      setImporting(false);
    }
  };

  const section = location?.section;
  const group = section === "world" ? catalog.byWorld.get(String(location.worldId)) : catalog[section];
  const emptyLost = group === catalog.lost && !group.characters.length && !group.stories.length;

  function body() {
    if (loading) return <SearchSkeleton variant="cards" count={6} />;
    if (error) return <div role="alert" className="lib-status lib-status--error">{error}</div>;
    if (searchActive) return <SearchResults result={result} index={index} catalog={catalog}
      origin={origin} navigate={navigate} show={actions.menu} />;
    if (!group || emptyLost) return <Gallery catalog={catalog} navigate={navigate} />;
    return <Collection catalog={catalog} group={group} location={location} actions={actions}
      origin={origin} navigate={navigate} />;
  }

  return (
    <div className="library-screen">
      <div className="lib-toolbar">
        <h1>{t("title")}</h1>
        {rulesetPicker}
        <span className="lib-fill" />
        <div className="lib-find">
          <SearchField compact value={query} onChange={setQuery} inputRef={inputRef}
            placeholder={t("gallery.placeholder")} ariaLabel={t("search.ariaLabel")} loading={result.revalidating}
            onKeyDown={event => { if (event.key === "Escape") setQuery(""); }} />
          {!query && <kbd aria-hidden="true">/</kbd>}
        </div>
        <button type="button" className="lib-sub" disabled={locked} onClick={() => handlers.onCreate("world")}>
          <Icon name="plus" size={15} />{t("defaults.newWorld")}
        </button>
        <More title={t("title")} disabled={locked} onClick={() => actions.menu("library")} />
        <input ref={importInput} type="file" className="visually-hidden-input"
          onChange={importFile} aria-hidden="true" tabIndex={-1} />
      </div>
      {importing && <div role="status" className="lib-status">{t("import.inProgress")}</div>}
      {notice && <div role="status" className={notice.error ? "lib-notice lib-notice--error" : "lib-notice"}>{notice.message}</div>}
      <div className="lib-body" key={searchActive ? "search" : [section, location?.worldId, location?.tab].join(":")}>
        {body()}
      </div>
      {menu && (
        <LibraryActions menu={menu} onClose={() => setMenu(null)} origin={origin} locked={locked}
          handlers={{ ...handlers, importFile: () => importInput.current?.click() }}
          unavailable={menu.kind === "story" && catalog.lost.stories.includes(menu.entity)} />
      )}
    </div>
  );
}
