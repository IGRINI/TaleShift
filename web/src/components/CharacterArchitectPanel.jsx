import Icon from "./Icon.jsx";
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import { narrativePlayerSheet } from "../narrativeVisibility.js";
import { ZoomableImage } from "./ImagePreview.jsx";
import WorldDetailModal from "./WorldDetailModal.jsx";
import { EquipmentSlotSelect } from "./Equipment.jsx";
import { itemName, slotEntries } from "../equipment.js";
import useArchitectCancellation from "../useArchitectCancellation.js";
import useConnectorModelBinding from "../useConnectorModelBinding.js";
import { bindingReady } from "../connectorCatalog.js";
import { DEFAULT_LANGUAGE } from "../i18n/catalog.js";
import { createServerMessageError, localizeServerMessage } from "../serverMessages.js";
import {
  EMPTY_ARCHITECT_USAGE,
  textValue,
  normalizeVisibleMessage,
  lastUserMessageText,
  useLiveSegments,
  useLocalizedFallbackMessage,
  ArchitectChatPane,
  ArchitectDebugModal,
  accumulateUsage,
  debugFromDone,
} from "./architectShared.jsx";
import { asObject, useStringRows, NamedListEditor } from "./sheetEditors.jsx";
import { Coin } from "./CoinBalance.jsx";
import { coinTiers } from "../sceneInventory.js";
import { NarrativeEditor } from "./NarrativeSheet.jsx";
import { NARRATIVE } from "../ruleset.js";

function defaultArchitectMessages(t, {
  worldId = "",
  storyId = "",
  worldTitle = "",
  storyTitle = "",
  language = DEFAULT_LANGUAGE,
} = {}) {
  // Prefer whichever base is actually AVAILABLE (a dangling story must not
  // hide a live world); only when every recorded base is gone say so.
  const closing =
    storyId && storyTitle
      ? t("character.architect.closing.story", { story: storyTitle, lng: language })
      : worldId && worldTitle
        ? t("character.architect.closing.world", { world: worldTitle, lng: language })
        : worldId || storyId
          ? t("character.architect.closing.missing", { lng: language })
          : t("narrative:standalone", { lng: language });
  return [
    {
      role: "assistant",
      content: t("narrative:characterIntro", { closing, lng: language }),
      uiFallback: true,
    },
  ];
}

const DEEP_MERGE_KEYS = new Set(["abilities", "skills"]);

function asArray(value) {
  return Array.isArray(value) ? value : [];
}

// Deterministic stringify (keys sorted) for dirty tracking — key order in the
// sheet is not stable across edits, so a plain JSON.stringify would false-flag.
function stableStringify(value) {
  if (Array.isArray(value)) return `[${value.map(stableStringify).join(",")}]`;
  if (value && typeof value === "object") {
    return `{${Object.keys(value)
      .sort()
      .map((k) => `${JSON.stringify(k)}:${stableStringify(value[k])}`)
      .join(",")}}`;
  }
  return JSON.stringify(value);
}

// Build the panel sheet from a saved character catalog row. The full sheet lives
// in `payload.player_character`; keep EVERY key verbatim (incl. card_revision and
// any field the panel does not render) so the snapshot-replace round-trips it.
function characterSheetFromSaved(character) {
  const payload = asObject(character?.payload) || {};
  const pc = asObject(payload.player_character) || {};
  return narrativePlayerSheet(pc);
}

// Restore the visible conversation from the server's architect block
// (`GET /characters/{id}/architect` → `{architect: {messages}}`). The chat lives
// in the dialogs SQLite (architect_chats kind='character'), never in the package.
// `fallback` is the base-aware greeting for an empty conversation.
function characterMessagesFromChat(architect, fallback) {
  const messages = asArray(architect?.messages).map(normalizeVisibleMessage).filter(Boolean);
  return messages.length > 0 ? messages : fallback;
}

function mergeCharacterSheet(current, args) {
  const patch = asObject(args);
  if (!patch) return current;
  const next = { ...current };
  for (const [key, value] of Object.entries(patch)) {
    if (DEEP_MERGE_KEYS.has(key) && asObject(value)) {
      const base = asObject(next[key]) || {};
      next[key] = { ...base, ...value };
    } else {
      next[key] = value;
    }
  }
  return next;
}

export default function CharacterArchitectPanel({
  character,
  // The OPTIONAL base the hero is built on. For a fresh draft these come from
  // the BasePickerModal or the wizard's «Создать персонажа» ctx (App state) and
  // ride with the create (first architect turn / manual save) so the backend
  // pins world_ref/story_ref and feeds the architect the base's public context;
  // for an existing character they mirror the refs already stored in the
  // package (display-only — the binding is fixed at creation). A missing flag
  // marks a ref whose package is gone from the library (dangling by design):
  // the title is then empty and the header/greeting say so honestly.
  worldId = "",
  storyId = "",
  worldTitle = "",
  storyTitle = "",
  worldMissing = false,
  storyMissing = false,
  locked,
  connectors = [],
  models = [],
  connectorModelsLoadingIds = [],
  onEnsureConnectorModels,
  initialModelBinding = null,
  connectorAuthBusyIds = [],
  connectorAuthCancellingIds = [],
  connectorAuthPrompts = {},
  onConnectorAuthStart,
  onConnectorAuthCancel,
  onArchitectStream,
  onArchitectAttach,
  onPlayCharacter,
  onCharacterPersisted,
  notify,
  responseLanguage = DEFAULT_LANGUAGE,
  className = "",
}) {
  const { t } = useTranslation("studio");
  const architectLanguage = String(responseLanguage || "").trim() || DEFAULT_LANGUAGE;
  // The full sheet (the `.gmchar` payload's player_character). Seeded from the
  // catalog row's `payload` (the /characters list carries it); the conversation
  // comes from the architect fetch below. Model history + cache ids are SERVER-
  // side (the dialogs SQLite) — the panel holds only the visible chat.
  const greeting = useMemo(
    () => defaultArchitectMessages(t, {
      worldId,
      storyId,
      worldTitle,
      storyTitle,
      language: architectLanguage,
    }),
    [architectLanguage, storyId, storyTitle, t, worldId, worldTitle]
  );
  const [sheet, setSheet] = useState(() => characterSheetFromSaved(character));
  const [messages, setMessages] = useState(() => characterMessagesFromChat(null, greeting));
  useLocalizedFallbackMessage(setMessages, greeting[0].content);
  const [input, setInput] = useState("");
  const [architectBusy, setArchitectBusy] = useState(false);
  const [architectError, setArchitectError] = useState("");
  const cancellation = useArchitectCancellation(t, setArchitectError);
  // The last message whose turn FAILED — powers the «Повторить» button.
  const [retryText, setRetryText] = useState("");
  const retryReceipt = useRef(null);
  const [architectUsage, setArchitectUsage] = useState(EMPTY_ARCHITECT_USAGE);
  const [architectDebug, setArchitectDebug] = useState(null);
  const [debugOpen, setDebugOpen] = useState(false);
  const [architectElapsed, setArchitectElapsed] = useState(0);
  const [sheetOpen, setSheetOpen] = useState(false);
  const { liveSegments, liveSegmentsRef, appendLiveDelta, pushLiveTool, clearLive } =
    useLiveSegments();
  // The character id captured from the last architect_done (a create returns the
  // new id); until then a fresh character sends no character_id.
  const [currentCharacterId, setCurrentCharacterId] = useState(() => textValue(character?.id) || "");
  // Start as `null` (not the mount id) so the load effect ALWAYS runs on mount —
  // for an existing character that means restoring its conversation on open.
  const loadedCharacterIdRef = useRef(null);
  // Current-value mirror of `architectBusy` for async attach flows whose
  // closures predate the latest render.
  const architectBusyRef = useRef(false);
  const {
    modelBinding,
    setModelBinding,
    effortOptions,
    connectorLocked,
    bindingLoading,
    setBindingLoading,
    bindingLoadFailed,
    setBindingLoadFailed,
    lockConnector,
    resetModelBinding,
  } = useConnectorModelBinding(initialModelBinding, connectors, models);
  const bindingContextPending =
    (textValue(character?.id) || null) !== loadedCharacterIdRef.current;

  const commitListField = (field) => (rows) => {
    const list = rows.map((row) => row.text).filter((text) => text.trim() !== "");
    setSheet((current) => ({ ...current, [field]: list }));
  };
  const invRows = useStringRows(sheet.inventory, commitListField("inventory"));
  const equipRows = useStringRows(sheet.equipment, commitListField("equipment"));
  function editEquipment(i, text) {
    const name = itemName(equipRows.rows[i].text);
    const slots = slotEntries(sheet.equipment_slots);
    const slot = Object.keys(slots).find(key => slots[key].toLowerCase() === name.toLowerCase());
    if (slot) {
      if (itemName(text)) slots[slot] = itemName(text);
      else delete slots[slot];
      updateField("equipment_slots", slots);
    }
    if (text == null) equipRows.remove(i);
    else equipRows.edit(i, text);
  }
  // A monotonic token bumped only when the sheet is REPLACED wholesale (load,
  // architect_done adopt, direct-save adopt) — the reseed effect below rebuilds
  // the row buffers from it. Ordinary in-place edits never bump it, so typing in
  // a row never triggers a reseed (which would drop focus / empty rows).
  const [externalRev, setExternalRev] = useState(0);
  const sheetRef = useRef(sheet);
  sheetRef.current = sheet;

  // The stable-stringified draft last known to be PERSISTED (server-side). Dirty
  // tracking compares the live draft against it; it is refreshed on every adopt.
  const draftPayload = useMemo(() => narrativePlayerSheet(sheet), [sheet]);
  const [persistedKey, setPersistedKey] = useState(() =>
    stableStringify(characterSheetFromSaved(character))
  );
  const dirty = useMemo(
    () => stableStringify(draftPayload) !== persistedKey,
    [draftPayload, persistedKey]
  );

  const [saveBusy, setSaveBusy] = useState(false);
  const [saveError, setSaveError] = useState("");

  const ready = Boolean(sheet.name?.trim());
  const architectLocked =
    locked || architectBusy || bindingContextPending || bindingLoading || bindingLoadFailed
    || !bindingReady(modelBinding, connectors, models);
  // The manual editor is frozen while an architect turn is in flight (a turn
  // replaces the sheet on `done`) and while a direct save is round-tripping.
  const editDisabled = locked || architectBusy || saveBusy;

  // Adopt a server-authoritative sheet as the new source of truth: replace the
  // sheet, mark it persisted (clears dirty), and reseed the row buffers.
  const adoptSheet = (pc) => {
    const raw = asObject(pc) || {};
    const next = narrativePlayerSheet(raw);
    setSheet(next);
    setPersistedKey(stableStringify(next));
    setExternalRev((v) => v + 1);
  };

  // Draw the saved character's portrait again. The server replaces the stored
  // picture; the sheet only takes over the new URL, so edits in progress stay.
  const regeneratePortrait = async () => {
    if (!currentCharacterId) return;
    try {
      const data = await api.regenerateCharacterPortrait(currentCharacterId);
      if (!data?.ok) throw createServerMessageError(data);
      const saved = asObject(asObject(data.character?.payload)?.player_character);
      const url = textValue(saved?.portrait_url);
      if (!url) return;
      if (dirty) {
        setSheet((current) => ({ ...current, portrait_url: url }));
      } else {
        adoptSheet(saved);
      }
      onCharacterPersisted?.(data.character);
    } catch (error) {
      notify?.(localizeServerMessage(error, t, { fallbackCode: "architect_character_save_failed" }));
    }
  };

  // Reseed the row buffers whenever the sheet was replaced wholesale.
  useEffect(() => {
    const s = sheetRef.current;
    invRows.reseed(s.inventory);
    equipRows.reseed(s.equipment);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [externalRev]);

  // Reload the sheet + conversation only when the user opens a DIFFERENT character
  // (or switches from a fresh draft to a saved one). The character our own turn
  // just created/updated is already ours — reloading would wipe the live chat.
  //
  // The sheet is restored SYNCHRONOUSLY from the `character` prop's `payload`
  // (the /characters catalog row carries the full sheet); only the conversation
  // is fetched (`GET /characters/{id}/architect` → `{architect.messages}`).
  useEffect(() => {
    const id = textValue(character?.id) || null;
    if (id === loadedCharacterIdRef.current) return undefined;
    loadedCharacterIdRef.current = id;
    const nextSheet = characterSheetFromSaved(character);
    setSheet(nextSheet);
    setPersistedKey(stableStringify(nextSheet));
    setExternalRev((v) => v + 1);
    setMessages(characterMessagesFromChat(null, greeting));
    setCurrentCharacterId(id || "");
    clearLive();
    setInput("");
    setArchitectError("");
    setRetryText("");
    setSaveError("");
    setArchitectUsage(EMPTY_ARCHITECT_USAGE);
    setArchitectDebug(null);
    setDebugOpen(false);
    resetModelBinding(null);
    if (!id) return undefined;
    setBindingLoading(true);
    // `cancelled` guards a stale response when the user reopens a different
    // character before this resolves.
    let cancelled = false;
    api
      .characterArchitect(id)
      .then((data) => {
        if (cancelled || loadedCharacterIdRef.current !== id) return;
        if (!data?.ok) {
          throw createServerMessageError(data);
        }
        const restored = characterMessagesFromChat(data.architect, greeting);
        setMessages(restored);
        resetModelBinding(data.architect?.model_binding);
        // The server keeps generating after a closed tab; if a turn is still
        // running for this character, re-attach to its live feed.
        void maybeAttachArchitect(id, restored);
      })
      .catch((error) => {
        if (cancelled || loadedCharacterIdRef.current !== id) return;
        setBindingLoading(false);
        setBindingLoadFailed(true);
        setArchitectError(localizeServerMessage(error, t, { fallbackCode: "architect_load_failed" }));
      });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [character?.id]);

  // Tick an elapsed-seconds counter while the architect works (visible progress).
  useEffect(() => {
    if (!architectBusy) {
      setArchitectElapsed(0);
      return undefined;
    }
    const startedAt = Date.now();
    const id = window.setInterval(() => {
      setArchitectElapsed(Math.floor((Date.now() - startedAt) / 1000));
    }, 1000);
    return () => window.clearInterval(id);
  }, [architectBusy]);

  const updateField = (field, value) => {
    setSheet((current) => ({ ...current, [field]: value }));
  };
  // One architect turn. `appendUser=false` is the RETRY path: the visible chat
  // already carries the user message (and the failure note) from the failed
  // attempt, so only the request is repeated.
  const runArchitectTurn = async (text, appendUser, { attach = false, baseMessages = null, receipt } = {}) => {
    if (architectBusyRef.current) return;
    cancellation.begin();
    const source = baseMessages || messages;
    const last = source.at(-1);
    const visibleMessages = appendUser && !(last?.role === "user" && last.content === text)
      ? [...source, { role: "user", content: text }]
      : [...source];
    setArchitectError("");
    setArchitectBusy(true);
    architectBusyRef.current = true;
    clearLive();
    setMessages(visibleMessages);
    let adopted = false;
    let failure = null;
    let attachResult;
    lockConnector();
    try {
      // The server owns the conversation (model history + cache ids live in the
      // dialogs SQLite). The body carries only the message, the target id, and
      // the FULL sheet — the server snapshot-replaces the package with it before
      // the turn, so hand-edited fields are never lost.
      // An attach sends nothing: it replays the live feed.
      const transport = attach
        ? (handler) => onArchitectAttach?.(handler)
        : (handler) =>
            onArchitectStream?.(
              {
                message: text,
                draft: draftPayload,
                ...modelBinding,
                // A create sends no id; an edit carries the resolved character_id.
                // The base world/story ids ride ONLY with the create (the server pins
                // them into the new package; for an existing character it reads the
                // stored refs and ignores request ids).
                ...(currentCharacterId
                  ? { character_id: currentCharacterId }
                  : {
                      ...(worldId ? { world_id: worldId } : {}),
                      ...(storyId ? { story_id: storyId } : {}),
                    }),
              },
              handler,
              receipt
            );
      attachResult = await transport(
        (ev) => {
          cancellation.observe(ev);
          if (ev.kind === "architect_character") {
            setCurrentCharacterId(ev.character_id);
          } else if (ev.kind === "architect_delta") {
            const d = ev.data || {};
            const sid = textValue(d.sid) || "arch";
            const role = d.channel === "thinking" ? "think" : "assistant";
            appendLiveDelta(sid, role, String(d.text || ""));
          } else if (ev.kind === "architect_tool") {
            const call = ev.data || {};
            const name = textValue(call.name);
            if (!name) return;
            const rawArgs = asObject(call.arguments) || {};
            const args = name === "edit_narrative_draft" ? narrativePlayerSheet(rawArgs) : rawArgs;
            const sid = textValue(call.sid) || "arch";
            pushLiveTool(sid, name, args);
          } else if (ev.kind === "architect_cancelled") {
            if (ev.model_binding) resetModelBinding(ev.model_binding);
            setInput(ev.message || text);
            setMessages(ev.messages ? characterMessagesFromChat({ messages: ev.messages }, greeting) : source);
            clearLive();
            if (ev.character_id) {
              setCurrentCharacterId(ev.character_id);
              loadedCharacterIdRef.current = ev.character_id;
            }
            if (ev.character) adoptSheet(ev.character.payload?.player_character);
          } else if (ev.kind === "architect_error") {
            failure = ev;
            if (ev.model_binding) resetModelBinding(ev.model_binding);
            // The server creates the package (and saves the user message into
            // its conversation) BEFORE the model call, and its error events
            // carry the persisted character_id as a SIBLING of `data`. Pin it,
            // or «Повторить» would re-post without an id and mint a DUPLICATE
            // package with the same base refs, stranding this one.
            const errId = textValue(ev.character_id);
            if (errId && !currentCharacterId) {
              setCurrentCharacterId(errId);
              loadedCharacterIdRef.current = errId;
            }
          } else if (ev.kind === "architect_done") {
            adopted = true;
            const data = ev.data || {};
            if (data.model_binding) resetModelBinding(data.model_binding);
            const usage = asObject(data.usage);
            if (usage) setArchitectUsage((current) => accumulateUsage(current, usage));
            setArchitectDebug(data.messages ? null : debugFromDone(data, usage));
            const savedChar = asObject(data.character);
            const savedPayload = savedChar ? asObject(savedChar.payload) : null;
            const savedPc = savedPayload ? asObject(savedPayload.player_character) : null;
            if (savedPc) {
              adoptSheet(savedPc);
            } else if (asObject(data.draft)) {
              adoptSheet(mergeCharacterSheet(sheetRef.current, data.draft));
            }
            // The conversation: fold this turn's live segments into the visible
            // chat — the same shape the server just persisted.
            setMessages(Array.isArray(data.messages)
              ? characterMessagesFromChat(data, greeting)
              : [...visibleMessages, ...liveSegmentsRef.current]);
            // The character we just created/updated is ours — pin its id so a
            // parent characters-list refresh (which may re-key the `character`
            // prop) does not wipe this live conversation, and route the next turn
            // as an edit.
            const persistedId = textValue(data.character_id) || textValue(savedChar?.id);
            if (persistedId) {
              setCurrentCharacterId(persistedId);
              loadedCharacterIdRef.current = persistedId;
            }
            clearLive();
          }
        }
      );
      if (failure !== null) throw createServerMessageError(failure);
      setRetryText("");
    } catch (error) {
      retryReceipt.current = error.characterReceipt;
      const message = localizeServerMessage(error, t, { fallbackCode: "architect_turn_failed" });
      setArchitectError(message);
      // A re-attached turn never saw the original send; seed the retry with
      // the last persisted user message instead of the (empty) attach text.
      setRetryText(attach ? lastUserMessageText(visibleMessages) : text);
      if (!adopted) {
        setMessages((current) => [
          ...current,
          ...liveSegmentsRef.current,
          { role: "assistant", content: t("character.errors.updateFailed", { message }) },
        ]);
        clearLive();
      }
    } finally {
      cancellation.finish();
      setArchitectBusy(false);
      architectBusyRef.current = false;
    }
    return attachResult;
  };

  // Reopened panel: if the server still runs an architect turn for this
  // character, join its feed; a false attach (the turn ended between the
  // active check and the GET) refetches the now-complete conversation.
  const maybeAttachArchitect = async (id, restoredMessages) => {
    if (!id || architectBusyRef.current || typeof onArchitectAttach !== "function") return;
    let active = null;
    try {
      active = await api.architectActive("character", id);
    } catch {
      return; // discovery is best-effort; the stored chat is already shown
    }
    if (loadedCharacterIdRef.current !== id || architectBusyRef.current) return;
    if (active?.active !== true) {
      const last = restoredMessages.at(-1);
      if (last?.role === "user") setInput(current => current || last.content);
      return;
    }
    const attached = await runArchitectTurn("", false, {
      attach: true,
      baseMessages: restoredMessages,
    });
    if (attached === false && loadedCharacterIdRef.current === id) {
      try {
        const data = await api.characterArchitect(id);
        if (data?.ok && loadedCharacterIdRef.current === id) {
          setMessages(characterMessagesFromChat(data.architect, greeting));
          resetModelBinding(data.architect?.model_binding);
        }
      } catch {
        // keep the restored view; the user can reload the panel
      }
    }
  };

  const sendArchitectMessage = async () => {
    const text = input.trim();
    if (!text || architectLocked) return;
    setInput("");
    await runArchitectTurn(text, true);
  };

  const retryArchitectTurn = async () => {
    if (!retryText || architectLocked) return;
    await runArchitectTurn(retryText, false, { receipt: retryReceipt.current });
  };

  // Direct manual save — no architect turn. An existing package is snapshotted
  // (POST /characters/{id}/draft); a fresh draft is created (POST /characters),
  // whose returned id is pinned via `onCharacterPersisted` (App re-selects it
  // WITHOUT bumping the studio epoch, so this live panel is not remounted).
  const saveSheet = async () => {
    if (editDisabled || !dirty) return;
    const payload = draftPayload;
    setSaveBusy(true);
    setSaveError("");
    try {
      let character;
      if (currentCharacterId) {
        const data = await api.saveCharacterDraft(currentCharacterId, payload);
        if (!data?.ok) throw createServerMessageError(data);
        character = data.character;
      } else {
        const title = textValue(payload.name) || t("character.defaultTitle");
        const data = await api.createCharacter({
          ruleset_id: NARRATIVE,
          title,
          payload: { player_character: payload },
          // The picked base rides with the create so the package pins its
          // world_ref/story_ref even on the no-chat manual path.
          ...(worldId ? { world_id: worldId } : {}),
          ...(storyId ? { story_id: storyId } : {}),
        });
        if (!data?.ok) throw createServerMessageError(data);
        character = data.character;
        const newId = textValue(character?.id);
        if (newId) {
          setCurrentCharacterId(newId);
          loadedCharacterIdRef.current = newId;
        }
      }
      // Adopt the server-authoritative sheet (clears dirty, reseeds the buffers);
      // fall back to what we sent if the response omits the payload.
      const savedPc =
        asObject(asObject(character?.payload)?.player_character) || payload;
      adoptSheet(savedPc);
      onCharacterPersisted?.(character);
    } catch (error) {
      const message = localizeServerMessage(error, t, {
        fallbackCode: "architect_character_save_failed",
      });
      setSaveError(message);
      notify?.(message);
    } finally {
      setSaveBusy(false);
    }
  };

  const heroName = textValue(sheet.name);
  const portraitUrl = textValue(sheet.portrait_url);
  const baseLabels = [];
  if (worldId) {
    baseLabels.push(
      worldMissing
        ? t("character.base.worldMissing")
        : t("character.base.world", { world: worldTitle })
    );
  }
  if (storyId) {
    baseLabels.push(
      storyMissing
        ? t("character.base.storyMissing")
        : t("character.base.story", { story: storyTitle })
    );
  }
  const hasWorldCanon = Boolean(worldId && !worldMissing);
  const hasStoryCanon = Boolean(storyId && !storyMissing);
  const canonScope =
    hasWorldCanon && hasStoryCanon
      ? t("character.base.scope.both")
      : hasStoryCanon
        ? t("character.base.scope.story")
        : hasWorldCanon
          ? t("character.base.scope.world")
          : "";
  const subtitle =
    worldId || storyId
      ? canonScope
        ? t("character.base.summaryAvailable", {
            bases: baseLabels.join(" · "),
            scope: canonScope,
          })
        : t("character.base.summaryMissing", { bases: baseLabels.join(" · ") })
      : t("character.subtitle");

  return (
    <div className={`world-studio character-studio${className ? ` ${className}` : ""}`}>
      <header className="world-studio-head">
        <div className="world-studio-id">
          <span className="world-studio-emblem" aria-hidden="true"><Icon name="user" size={18} /></span>
          <div className="world-studio-title">
            <span className="world-studio-kicker">{t("character.kicker")}</span>
            <b>{t("character.title")}</b>
            <p className="world-studio-sub">{subtitle}</p>
          </div>
        </div>
        <span className={`world-studio-chip${ready ? " ready" : ""}`}>
          {ready ? t("character.readiness.ready") : t("character.readiness.notReady")}
        </span>
      </header>

      <div className="world-studio-body">
        <ArchitectChatPane
          headKicker={t("architect.kicker")}
          headTitle={t("character.architect.title")}
          usageTitle={t("character.architect.usageTitle")}
          helpTitle={t("character.architect.helpTitle")}
          helpSubtitle={t("architect.helpSubtitle")}
          helpNote={t("narrative:characterHelp")}
          thinkLabel={t("architect.thinking")}
          placeholder={t("character.architect.placeholder")}
          messages={messages}
          liveSegments={liveSegments}
          busy={architectBusy}
          elapsed={architectElapsed}
          error={architectError}
          usage={architectUsage}
          debug={architectDebug}
          onOpenDebug={() => setDebugOpen(true)}
          input={input}
          onInputChange={setInput}
          onSend={sendArchitectMessage}
          cancellation={cancellation}
          onRetry={retryText ? retryArchitectTurn : undefined}
          locked={architectLocked}
          connectors={connectors}
          models={models}
          connectorModelsLoadingIds={connectorModelsLoadingIds}
          onEnsureConnectorModels={onEnsureConnectorModels}
          modelBinding={modelBinding}
          effortOptions={effortOptions}
          onModelBindingChange={setModelBinding}
          connectorLocked={connectorLocked}
          modelPickerDisabled={
            locked || architectBusy || bindingContextPending || bindingLoading || bindingLoadFailed
          }
          connectorAuthBusyIds={connectorAuthBusyIds}
          connectorAuthCancellingIds={connectorAuthCancellingIds}
          connectorAuthPrompts={connectorAuthPrompts}
          onConnectorAuthStart={onConnectorAuthStart}
          onConnectorAuthCancel={onConnectorAuthCancel}
        />

        <section
          className={`world-studio-pane world-inspector character-sheet${ready ? " is-live" : ""}`}
          aria-label={t("character.inspector.ariaLabel")}
        >
          <div className="world-inspector-head">
            <span className="world-inspector-kicker">{t("character.inspector.kicker")}</span>
            <b>{heroName || t("character.unnamed")}</b>
          </div>

          <div className="world-inspector-body">
            {portraitUrl && (
              <ZoomableImage
                portrait
                className="character-architect-portrait"
                src={portraitUrl}
                alt={heroName || t("character.unnamed")}
                title={heroName || t("character.unnamed")}
                onRegenerate={
                  currentCharacterId && !editDisabled ? regeneratePortrait : undefined
                }
                regenerateLabel={t("character.regeneratePortrait")}
              />
            )}
            <NarrativeEditor sheet={sheet} update={updateField} disabled={editDisabled} />
            <NamedListEditor
              label={t("game:gear.title")}
              rows={equipRows.rows}
              onEdit={editEquipment}
              onAdd={equipRows.add}
              onRemove={i => editEquipment(i, null)}
              rowControl={row => <EquipmentSlotSelect entry={row.text} slots={sheet.equipment_slots}
                onChange={slots => updateField("equipment_slots", slots)} disabled={editDisabled} />}
              disabled={editDisabled}
            />
            <NamedListEditor
              label={t("character.editors.inventory")}
              rows={invRows.rows}
              onEdit={invRows.edit}
              onAdd={invRows.add}
              onRemove={invRows.remove}
              disabled={editDisabled}
            />
            <div className="world-bible">
              <div className="world-bible-fields">
                <p className="world-bible-hint">{t("game:scenePanel.money")}</p>
                <div className="world-field-grid">
                  {coinTiers.map(tier => (
                    <label className="world-field" key={tier}>
                      <span><Coin tier={tier} /> {t(`game:scenePanel.coins.${tier}`)}</span>
                      <input type="number" min="0" step="1" placeholder="0" disabled={editDisabled}
                        value={sheet.wallet?.[tier] ?? ""}
                        onChange={event => {
                          const amount = event.target.valueAsNumber;
                          const wallet = { ...sheet.wallet };
                          if (event.target.value === "") delete wallet[tier];
                          else if (Number.isSafeInteger(amount) && amount >= 0) wallet[tier] = amount;
                          else return;
                          updateField("wallet", wallet);
                        }} />
                    </label>
                  ))}
                </div>
                <p className="world-bible-hint">{t("game:scenePanel.exchange")}</p>
              </div>
            </div>
          </div>

          <div className="world-inspector-foot">
            <div className="sheet-save-row">
              <button
                type="button"
                className="btn primary sheet-save-btn"
                onClick={saveSheet}
                disabled={editDisabled || !dirty}
              >
                {saveBusy ? t("character.save.saving") : t("character.save.action")}
              </button>
              {saveError ? (
                <span className="sheet-save-status is-error">{saveError}</span>
              ) : dirty ? (
                <span className="sheet-save-status">{t("character.save.dirty")}</span>
              ) : (
                <span className="sheet-save-status is-ok">{t("character.save.saved")}</span>
              )}
            </div>
            <div className="world-inspector-launch">
              <button
                type="button"
                className="btn"
                onClick={() => setSheetOpen(true)}
                disabled={!ready}
              >
                {t("character.actions.sheet")}
              </button>
              {currentCharacterId && (
                <button
                  type="button"
                  className="btn primary"
                  onClick={() => onPlayCharacter?.(currentCharacterId)}
                  disabled={editDisabled || !ready || dirty}
                >
                  {t("character.actions.play")}
                </button>
              )}
            </div>
            <p className="world-manager-note">
              {t("character.saveNote")}
            </p>
          </div>
        </section>
      </div>

      <ArchitectDebugModal
        debug={debugOpen ? architectDebug : null}
        onClose={() => setDebugOpen(false)}
      />
      {sheetOpen && (
        <WorldDetailModal
          kind="character"
          playerCharacter={sheet}
          narrativeSheet={sheet}
          onClose={() => setSheetOpen(false)}
        />
      )}
    </div>
  );
}
