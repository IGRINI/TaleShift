// Thin wrappers around the TaleShift Rust backend (gml-server).

import { runtimeText } from "./i18n/runtime.js";
import { isTelegram, telegramFetch } from "./telegram.js";
import { DEFAULT_LANGUAGE } from "./i18n/catalog.js";
import {
  createServerMessageError,
  localizeServerMessage,
  serverMessageDetail,
} from "./serverMessages.js";

function apiText(key, defaultValue, options = {}) {
  return runtimeText(`app:api.${key}`, { defaultValue, ...options });
}

function safeServerText(payload, fallbackText, fallbackCode = "generic") {
  return localizeServerMessage(
    payload,
    (key, options) => runtimeText(key, options),
    { fallbackCode, fallbackText }
  );
}

function sanitizeErrorEnvelope(data, response) {
  if (response.ok && data?.ok !== false) return data;
  const detail = serverMessageDetail(data);
  const localized = safeServerText(
    data,
    apiText("requestFailed", `Request failed (HTTP ${response.status})`, {
      status: response.status,
    })
  );
  const fields = data && typeof data === "object" && !Array.isArray(data) ? data : {};
  const safe = { ...fields, ok: false, error: localized };
  if (detail) {
    Object.defineProperty(safe, "serverDetail", {
      value: detail,
      enumerable: false,
    });
  }
  return safe;
}

function activeUiLanguage() {
  if (typeof document === "undefined") return DEFAULT_LANGUAGE;
  return String(document.documentElement?.lang || DEFAULT_LANGUAGE).trim() || DEFAULT_LANGUAGE;
}

// The interface language belongs to this browser, while response_language is
// a separate server setting for generated game text. Send the browser choice
// with every request so HTTP/SSE errors can be localized independently.
export function uiFetch(input, init = {}) {
  const headers = new Headers(init.headers || undefined);
  headers.set("Accept-Language", activeUiLanguage());
  if (isTelegram) return telegramFetch(input, { ...init, headers });
  return fetch(input, { ...init, headers });
}

async function getJSON(url, opts) {
  const r = await uiFetch(url, opts);
  const data = r.ok ? await r.json() : await r.json().catch(() => null);
  const result = sanitizeErrorEnvelope(data, r);
  if (!r.ok && result && typeof result === "object") {
    Object.defineProperty(result, "httpStatus", { value: r.status });
  }
  return result;
}

function _post(url, body, opts = {}) {
  return getJSON(url, {
    ...opts,
    method: "POST",
    headers: { ...opts.headers, "Content-Type": "application/json" },
    body: JSON.stringify(body || {}),
  });
}

function bestiaryPath(id, suffix = "") {
  return `/bestiaries/${encodeURIComponent(id)}${suffix}`;
}

function putJSON(url, body) {
  return getJSON(url, { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
}

function withQuery(path, params) {
  const query = new URLSearchParams();
  for (const [key, raw] of Object.entries(params || {})) {
    // Keys prefixed with `_` are client-only cache/revalidation markers.
    if (key.startsWith("_") || raw == null || raw === "" || raw === false) continue;
    const value = Array.isArray(raw) ? raw.join(",") : String(raw);
    if (value) query.set(key, value);
  }
  const suffix = query.toString();
  return suffix ? `${path}?${suffix}` : path;
}

export const api = {
  cancelArchitect: id => _post(`/architect/turns/${encodeURIComponent(id)}/cancel`),
  materialCatalog: () => getJSON("/economy/catalog"),
  bestiary: (filters, signal) => getJSON(withQuery("/bestiary", filters), { signal }),
  creatureTypes: signal => getJSON("/bestiary/taxonomy/types", { signal }),
  reviseCreatures: (body, onProgress) => bestiaryRequest("/bestiary/actions/revise", body, onProgress),
  cancelBestiaryJob: job => _post(`/bestiary/jobs/${encodeURIComponent(job)}/cancel`),
  importCreatures: body => _post("/bestiary/import", body),
  exportCreatures: body => _post("/bestiary/export", body),
  generateCreatures: (body, onProgress) => bestiaryRequest("/bestiary/generate", body, onProgress),
  cancelBestiaryGeneration: job => _post(`/bestiary/generate/${encodeURIComponent(job)}/cancel`),
  setCreatureImage: (id, image, bestiaryId, worldId) => _post(withQuery(`/bestiary/${encodeURIComponent(id)}/image`, { bestiary_id: bestiaryId, world_id: worldId }), { image }),
  bestiaries: signal => getJSON("/bestiaries", { signal }),
  createBestiary: body => _post("/bestiaries", body),
  updateBestiary: (id, body) => putJSON(bestiaryPath(id), body),
  deleteBestiary: id => getJSON(bestiaryPath(id), { method: "DELETE" }),
  importBestiary: pack => _post("/bestiaries/import", pack),
  importBestiaryMembers: (id, pack) => _post(bestiaryPath(id, "/import"), pack),
  exportBestiary: id => getJSON(bestiaryPath(id, "/export")),
  bestiaryMembers: (id, filters, signal) => getJSON(withQuery(bestiaryPath(id, "/creatures"), filters), { signal }),
  bestiaryMember: (id, species) => getJSON(bestiaryPath(id, "/creatures/" + encodeURIComponent(species))),
  setBestiaryImagePrompt: (id, species, prompt) =>
    putJSON(bestiaryPath(id, "/creatures/" + encodeURIComponent(species) + "/image-prompt"), { prompt }),
  addBestiaryMembers: (id, ids, sourceBook) => _post(bestiaryPath(id, "/members"), { ids, source_bestiary_id: sourceBook }),
  assignBestiaryMembers: (id, ids, worldId) => _post(bestiaryPath(id, "/assign"), { ids, world_id: worldId }),
  createBestiaryCreature: (id, body) => _post(bestiaryPath(id, "/creatures"), body),
  updateBestiaryCreature: (id, species, creature, expected) => putJSON(bestiaryPath(id, "/creatures/" + encodeURIComponent(species)), { creature, expected }),
  removeBestiaryCreature: (id, species) => getJSON(bestiaryPath(id, "/creatures/" + encodeURIComponent(species)), { method: "DELETE" }),
  state: ({ signal, chatId } = {}) => getJSON(withQuery("/state", { chat_id: chatId }), { signal }),

  debug: () => getJSON("/debug"),

  models: () => getJSON("/models"),

  connectors: () => getJSON("/connectors"),

  ttsKeyStatus: () => getJSON("/tts/openai/key", { cache: "no-store" }),
  reportSpeechError: stage => uiFetch("/tts/playback-error", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(stage),
  }).catch(() => {}),
  updateTtsKey: key => putJSON("/tts/openai/key",
    key === null ? { action: "remove" } : { action: "save", api_key: key }),

  ragKeyStatus: () => getJSON("/rag/openai/key", { cache: "no-store" }),
  updateRagKey: key => putJSON("/rag/openai/key",
    key === null ? { action: "remove" } : { action: "save", api_key: key }),

  imageKeyStatus: () => getJSON("/images/openai/key", { cache: "no-store" }),
  updateImageKey: key => putJSON("/images/openai/key",
    key === null ? { action: "remove" } : { action: "save", api_key: key }),

  configureConnectorEndpoint: (connectorId, endpoint) =>
    putJSON(`/connectors/${encodeURIComponent(connectorId)}/endpoint`, endpoint),

  connectorModels: (connectorId) =>
    getJSON(`/connectors/${encodeURIComponent(connectorId)}/models`),

  connectorAuthStatus: (connectorId, { signal } = {}) =>
    getJSON(`/connectors/${encodeURIComponent(connectorId)}/auth/status`, { signal }),

  connectorAuthStart: (connectorId, methodId, { signal } = {}) =>
    _post(`/connectors/${encodeURIComponent(connectorId)}/auth/start`, {
      method_id: methodId,
    }, { signal }),

  connectorAuthCancel: (connectorId, { signal } = {}) =>
    _post(`/connectors/${encodeURIComponent(connectorId)}/auth/cancel`, null, { signal }),

  connectorAuthLogout: (connectorId, { signal } = {}) =>
    _post(`/connectors/${encodeURIComponent(connectorId)}/auth/logout`, null, { signal }),

  settings: () => getJSON("/settings"),

  sidecarStatus: () => getJSON("/sidecar/status"),
  imageCatalog: (family, port, signal) =>
    getJSON(withQuery(`/images/catalog/${encodeURIComponent(family)}`, { port }), { signal }),

  transcript: ({ signal } = {}) => getJSON("/transcript", { signal }),

  stories: (ruleset) => getJSON(withQuery("/stories", { ruleset_id: ruleset })),

  // GET /stories/{id}/draft — the GM-scoped plot draft `{story}` plus the
  // architect conversation `{architect: {messages}}` (the chat lives in the
  // package's architect.json now). The PLAYER-facing /stories catalog omits
  // both (hidden_truth is GM-only). 404 unknown / 400 builtin|procedural.
  storyDraft: (storyId) => getJSON(`/stories/${encodeURIComponent(storyId)}/draft`),

  // GET /worlds/{id}/architect — the world-architect conversation
  // `{architect: {messages}}` for the panel's reopen restore.
  worldArchitect: (worldId) => getJSON(`/worlds/${encodeURIComponent(worldId)}/architect`),

  createStory: (body) => _post("/stories", body),

  // POST /stories/{id} — shallow-merge a patch (title/description/seed/meta) into
  // an existing world-bound authored story. 400 for builtin/procedural/unknown.
  updateStory: (storyId, body) => _post(`/stories/${encodeURIComponent(storyId)}`, body),

  deleteStory: (storyId) => _post(`/stories/${encodeURIComponent(storyId)}/delete`),

  // --- K1: character packages (§К1.5) ---
  // GET /characters -> {ok, characters:[{id,version,title,preview,created_at,
  // updated_at,payload, world_ref?, story_ref?}]} — the refs are the OPTIONAL
  // base packages the hero was authored for ({id, version}, may dangle).
  characters: (ruleset) => getJSON(withQuery("/characters", { ruleset_id: ruleset })),
  // POST /characters {title, payload, world_id?, story_id?} -> {ok, character:{...}}
  // The optional ids pin base world_ref/story_ref provenance (400 on a dangling
  // id and on a procedural story — it has no authored plot to base a hero on).
  createCharacter: (body) => _post("/characters", body),
  // POST /characters/{id} (metadata patch, e.g. {title}) -> {ok, character:{...}}
  updateCharacter: (id, body) => _post(`/characters/${encodeURIComponent(id)}`, body),
  // POST /characters/{id}/draft {player_character:{...}} -> {ok, character:{...}}
  // Direct manual save of the edited sheet: snapshots it (full replace + version
  // bump), follows the title to the hero name, no architect chat. 400 non-object
  // player_character, 404 unknown id.
  saveCharacterDraft: (id, playerCharacter) =>
    _post(`/characters/${encodeURIComponent(id)}/draft`, {
      player_character: playerCharacter,
    }),
  // POST /characters/{id}/delete -> {ok, deleted:bool}
  deleteCharacter: (id) => _post(`/characters/${encodeURIComponent(id)}/delete`),
  // GET /characters/{id}/export -> {id}.gmchar.zip attachment (download URL)
  exportCharacterUrl: (id) => `/characters/${encodeURIComponent(id)}/export`,
  // POST /chats/{chatId}/save-character {character_id?} -> {ok, character:{id,version,title}}
  saveCharacterFromChat: (chatId, body) =>
    _post(`/chats/${encodeURIComponent(chatId)}/save-character`, body),
  characterNotes: (chatId, signal) =>
    getJSON(`/chats/${encodeURIComponent(chatId)}/notes`, { signal }),
  saveCharacterNotes: (chatId, text, revision) =>
    _post(`/chats/${encodeURIComponent(chatId)}/notes`, { text, revision }, { signal: AbortSignal.timeout(20000) }),
  // GET /characters/{id}/architect -> {architect:{messages}} for the panel reopen.
  characterArchitect: (id) =>
    getJSON(`/characters/${encodeURIComponent(id)}/architect`),
  // POST /stories/{id}/save-protagonist -> {ok, character} — a .gmchar from the
  // story draft's seed.player_character. 404/400 like the other story routes.
  saveProtagonist: (storyId) =>
    _post(`/stories/${encodeURIComponent(storyId)}/save-protagonist`),

  chats: ({ signal } = {}) => getJSON("/chats", { signal }),
  syncChat: (id, { since, signal } = {}) =>
    getJSON(withQuery(`/chats/${encodeURIComponent(id)}/sync`, { since }), { signal, cache: "no-store" }),

  // Unified, cancellable search used by the global palette, Library and the
  // saved-games sidebar. `_refresh` may be supplied by a caller to invalidate
  // the hook after local mutations; it is intentionally not sent to the server.
  search: (params = {}, { signal } = {}) =>
    getJSON(withQuery("/search", params), { signal }),

  worlds: (ruleset) => getJSON(withQuery("/worlds", { ruleset_id: ruleset })),

  worldAtlasSummary: (id, signal) => getJSON(withQuery(`/worlds/${encodeURIComponent(id)}/atlas`, { summary: "true" }), { signal }),
  atlasTravel: (id, { x, y, mode }, signal) =>
    getJSON(withQuery(`/chats/${encodeURIComponent(id)}/atlas/travel`, { x, y, mode }), { signal }),
  worldAtlas: (scope, id, { fog, dungeonFog, preview }, signal) =>
    getJSON(withQuery(`/${scope === "world" ? "worlds" : "chats"}/${encodeURIComponent(id)}/atlas`, {
      fog: String(fog), dungeon_fog: String(dungeonFog), preview_x: preview?.x,
      preview_y: preview?.y, preview_site: preview?.place_id,
    }), { signal }),
  editAtlas: (id, body) => _post(`/worlds/${encodeURIComponent(id)}/atlas/edit`, body),
  drawAtlas: (id, body) => _post(`/worlds/${encodeURIComponent(id)}/atlas/art`, body),
  uploadAtlasArt: (id, revision, file, mediaType = file.type) =>
    getJSON(withQuery(`/worlds/${encodeURIComponent(id)}/atlas/art`, { base_revision: revision }), {
      method: "PUT", headers: { "Content-Type": mediaType }, body: file,
    }),
  exportAtlasArt: (id, body) =>
    api.downloadExport(`/worlds/${encodeURIComponent(id)}/atlas/art/export`, `atlas-${id}.zip`, {
      method: "POST", headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    }),

  createChat: (body) => _post("/chats", body),

  createWorld: (body) => _post("/worlds", body),

  updateWorld: (worldId, body) => _post(`/worlds/${encodeURIComponent(worldId)}`, body),

  activateChat: (chatId, { signal } = {}) => _post(`/chats/${encodeURIComponent(chatId)}/activate`, {}, { signal }),

  forkChat: (chatId, binding) => _post(`/chats/${encodeURIComponent(chatId)}/fork`, binding),
  finishChapter: async (chatId, onProgress) => {
    const url = `/chats/${encodeURIComponent(chatId)}/chapter`;
    if (!onProgress) return _post(url);
    const response = await uiFetch(url, {
      method: "POST",
      headers: { Accept: "text/event-stream", "Content-Type": "application/json" },
      body: "{}",
    });
    if (!response.headers.get("content-type")?.startsWith("text/event-stream")) {
      return sanitizeErrorEnvelope(await response.json(), response);
    }
    let result;
    for await (const event of sseEvents(response)) {
      if (event.kind === "compact_progress") onProgress(event.data);
      if (event.kind === "result") {
        result = event.data;
        break;
      }
    }
    if (!result) throw new Error("Missing chapter result");
    return result;
  },

  cancelTurn: (chatId, requestId, { signal } = {}) =>
    _post(
      `/turn/${encodeURIComponent(requestId)}/cancel`,
      { chat_id: chatId },
      { signal }
    ),

  // GET /architect/active?kind=&id= -> {ok, kind, id, active:bool}. Whether an
  // architect turn is still generating for this package (world/story/character)
  // — a reopened panel re-attaches instead of showing a stale "sent" tail.
  architectActive: (kind, id, { signal } = {}) =>
    getJSON(withQuery("/architect/active", { kind, id }), { signal }),

  activeTurn: (chatId, { signal } = {}) =>
    getJSON(
      withQuery("/turn/active", chatId ? { chat_id: chatId } : {}),
      { signal }
    ),

  deleteChat: (chatId) => _post(`/chats/${encodeURIComponent(chatId)}/delete`),

  deleteWorld: (worldId) => _post(`/worlds/${encodeURIComponent(worldId)}/delete`),

  generateImage: (body, onProgress) => bestiaryRequest("/images/generate", body, onProgress),
  imageDebug: ({ before, revision, signal } = {}) => getJSON(withQuery("/images/debug", { before, revision }), { signal }),
  imageDebugClear: () => _post("/images/debug/clear"),
  romanceDebug: ({ chatId, before, revision, signal }) =>
    getJSON(withQuery("/debug/romance", { chat_id: chatId, before, revision }), { signal, cache: "no-store" }),
  romanceDebugEntry: (chatId, id, signal) =>
    getJSON(withQuery(`/debug/romance/${encodeURIComponent(id)}`, { chat_id: chatId }), { signal, cache: "no-store" }),
  romanceDebugClear: chatId => _post(withQuery("/debug/romance/clear", { chat_id: chatId })),

  // POST /visuals/regenerate {kind: "location"|"portrait"|"portrait_base"|"illustration", key?} —
  // draw one picture of the ACTIVE game again. Resolves to {ok, state} (the fresh
  // game state; for an illustration also {illustration: {id, image_url}}) or
  // {ok:false, error}.
  regenerateVisual: (body) => _post("/visuals/regenerate", body),
  illustrateSceneMoment: (chatId, body) => _post(`/chats/${encodeURIComponent(chatId)}/visuals/scene-moment`, body),
  replaceBasePortrait: (chatId, characterId, file) =>
    getJSON(`/chats/${encodeURIComponent(chatId)}/visuals/portraits/${encodeURIComponent(characterId)}/base`, {
      method: "PUT",
      body: file,
    }),

  // POST /characters/{id}/portrait/regenerate -> {ok, character} — draw the saved
  // character's portrait again and replace the stored one.
  regenerateCharacterPortrait: (id) =>
    _post(`/characters/${encodeURIComponent(id)}/portrait/regenerate`),

  // --- Phase 5: share UX (export / import / reveal library folder) ---
  // Open the library root in the OS file manager. Returns {ok, path} or {ok:false,error}.
  revealLibrary: () => getJSON("/library/reveal", { method: "POST" }),

  // Download URLs for the export endpoints (used to trigger a browser download
  // via an <a download> click; the response is a zip attachment).
  exportWorldUrl: (worldId) => `/worlds/${encodeURIComponent(worldId)}/export`,
  exportStoryUrl: (storyId, bake) =>
    `/stories/${encodeURIComponent(storyId)}/export${bake ? "?bake=1" : ""}`,

  // POST raw zip bytes from a picked .zip file. Returns {ok,kind,id} or
  // {ok:false,error} (collision 409, malformed/unknown 400). Throws on network error.
  // On an id collision the thrown Error carries `.status = 409` and
  // `.collision = true` so the caller can offer an overwrite confirm.
  async importPackage(file, overwrite, ruleset) {
    const url = withQuery("/library/import", { overwrite: overwrite ? "1" : undefined, ruleset_id: ruleset });
    const r = await uiFetch(url, {
      method: "POST",
      headers: { "Content-Type": "application/zip" },
      body: file,
    });
    let data = {};
    try {
      data = await r.json();
    } catch {
      /* fall through to the generic error below */
    }
    if (!r.ok || !data.ok) {
      const err = new Error(safeServerText(
        data,
        apiText("importFailed", `Import failed (${r.status})`, { status: r.status })
      ));
      err.status = r.status;
      // 409 is the backend's distinct id-collision-without-overwrite signal.
      err.collision = r.status === 409;
      throw err;
    }
    return data;
  },

  setModel: (model, chatId) =>
    _post("/model", { ...(typeof model === "string" ? { model } : model), chat_id: chatId }),

  updateSettings: (settings) =>
    getJSON("/settings", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ settings }),
    }),

  command: async (cmd, arg, chatId) => {
    if (cmd === "new") return _post("/cmd", { cmd, arg });
    if (!chatId?.trim()) throw createServerMessageError({ code: "history_changed" });
    const data = await _post("/cmd", { cmd, arg, chat_id: chatId });
    if (data.ok && data.state?.visuals?.chat_id !== chatId) {
      throw createServerMessageError({ code: "history_changed" });
    }
    return data;
  },

  // --- dev token counter (local tiktoken) + optional OpenAI key storage ---
  tokenize: (text, model) => _post("/debug/tokenize", { text, model }),
  openaiKeyStatus: () => getJSON("/debug/openai_key"),
  saveOpenaiKey: (key) => _post("/debug/openai_key", { key }),
  deleteOpenaiKey: () => _post("/debug/openai_key/delete"),

  // --- debug-panel mutations: each returns the fresh /debug payload ---
  addFact: (text, kind) => _post("/debug/fact", { text, kind }),
  deleteFact: (id) => _post("/debug/fact_delete", { id }),
  updatePlayer: (body) => _post("/debug/player", body),
  updateNpc: (body) => _post("/debug/npc", body),
  // Debug-panel story mutation (NOT the package patch above — that one is
  // `updateStory`; this key used to shadow it as a duplicate `updateStory`).
  debugUpdateStory: (body) => _post("/debug/story", body),
  updateScene: (patch) => _post("/debug/scene", { patch }),
  stateRecord: (body) => _post("/debug/state_record", body),
  rumor: (body) => _post("/debug/rumor", body),

  async export() {
    const r = await uiFetch("/export");
    const blob = await r.blob();
    const a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = "taleshift-export.json";
    a.click();
    URL.revokeObjectURL(a.href);
  },

  // Fetch a package-export URL and trigger a robust blob download. On a non-OK
  // response the body is parsed as JSON and surfaced as a thrown Error (so a
  // failed export reports the backend message instead of navigating the SPA away).
  // The download filename comes from Content-Disposition when present, else the
  // supplied fallback. Throws on network/error so the caller can show it inline.
  async downloadExport(url, fallbackName, init) {
    const r = await uiFetch(url, init);
    if (!r.ok) {
      let data = {};
      try {
        data = await r.json();
      } catch {
        /* fall through to the generic error below */
      }
      const error = new Error(safeServerText(
        data,
        apiText("exportFailed", `Export failed (${r.status})`, { status: r.status })
      ));
      error.httpStatus = r.status;
      throw error;
    }
    const blob = await r.blob();
    const name = filenameFromContentDisposition(r.headers.get("Content-Disposition")) || fallbackName;
    const a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = name;
    a.rel = "noopener";
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(a.href);
  },
};

// Parse a download filename out of a Content-Disposition header. Handles both
// the RFC 5987 `filename*=UTF-8''…` form and a plain `filename="…"`. Returns ""
// when no usable filename is present.
function filenameFromContentDisposition(header) {
  if (!header) return "";
  const star = /filename\*=(?:UTF-8'')?([^;]+)/i.exec(header);
  if (star) {
    try {
      return decodeURIComponent(star[1].trim().replace(/^"|"$/g, ""));
    } catch {
      /* malformed encoding — fall through to the plain form */
    }
  }
  const plain = /filename="?([^";]+)"?/i.exec(header);
  return plain ? plain[1].trim() : "";
}

// Resolves to the transcribed text; throws on failure so the caller can retry.
export async function transcribeAudio(blob, signal) {
  const resp = await uiFetch("/transcribe", {
    method: "POST",
    headers: { "Content-Type": blob.type || "audio/webm" },
    body: blob,
    signal,
  });
  let data = {};
  try {
    data = await resp.json();
  } catch {
    /* fall through to the generic error below */
  }
  if (!resp.ok || !data.ok) {
    throw new Error(safeServerText(
      data,
      apiText("transcriptionFailed", `Transcription failed (${resp.status})`, {
        status: resp.status,
      })
    ));
  }
  return String(data.text || "");
}

// Stream an architect agent turn (SSE) from `endpoint`. `onEvent` fires for every
// event:
//   architect_delta {channel:"thinking"|"content", text, sid} — per-hop deltas
//   architect_tool  {name, arguments, sid}                    — a tool call
//   architect_done  {…}                                       — final payload
//   architect_error {…}
// Returns when the stream ends. Throws on network error.
//
// The architect routes validate EAGERLY and answer a plain JSON error (e.g. a
// 400 for a dangling world_id/story_id on a character create) BEFORE any SSE
// stream starts. A JSON body carries no `data:` frames, so without this check
// the read loop would drain it silently and the turn would no-op with no error
// shown — surface it as a throw instead (the panels' catch renders it).
async function streamArchitectAt(endpoint, body, onEvent) {
  const resp = await uiFetch(endpoint, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body || {}),
  });
  if (!resp.ok) {
    let payload = null;
    try {
      payload = await resp.json();
    } catch {
      // non-JSON error body — fall through to the status line
    }
    throw createServerMessageError(
      { ...(payload || { code: "architect_turn_failed" }), status: resp.status }
    );
  }
  await readArchitectStream(resp, onEvent);
}

// Shared SSE reader for architect turn streams (live POST and re-attach GET).
async function readArchitectStream(resp, onEvent) {
  let receipt;
  for await (const event of sseEvents(resp, true)) {
    if (event.kind === "architect_character") receipt = event;
    if (event.kind !== "done") onEvent(event);
    if (["architect_done", "architect_error", "architect_cancelled"].includes(event.kind)) return;
  }
  if (receipt && await recoverCharacterTurn(receipt, onEvent)) return;
  throw createServerMessageError({ code: "architect_stream_interrupted" });
}

async function recoverCharacterTurn(receipt, onEvent) {
  const { character_id, request_id } = receipt;
  let result;
  try {
    const url = `/characters/${encodeURIComponent(character_id)}/architect/turns/${encodeURIComponent(request_id)}`;
    const response = await uiFetch(url, { cache: "no-store" });
    if (response.status === 409) return false;
    if (!response.ok) throw createServerMessageError({ code: "architect_stream_interrupted" });
    result = await response.json();
    if (!result.ok || result.request_id !== request_id || result.character?.id !== character_id) {
      throw createServerMessageError({ code: "architect_stream_interrupted" });
    }
  } catch {
    const error = createServerMessageError({ code: "architect_stream_interrupted" });
    error.characterReceipt = receipt;
    throw error;
  }
  onEvent({ kind: "architect_done", data: result });
  return true;
}

async function bestiaryRequest(path, body, onProgress) {
  if (!onProgress) return _post(path, body);
  let response;
  try {
    response = await uiFetch(path, {
      method: "POST",
      headers: { "Content-Type": "application/json", Accept: "text/event-stream" },
      body: JSON.stringify(body),
    });
  } catch (error) {
    throw interruptedBestiaryRequest(error);
  }
  if (!response.ok || !response.headers.get("content-type")?.startsWith("text/event-stream")) {
    const data = await response.json().catch(() => null);
    if (response.ok && data?.ok === true) return data;
    if (response.ok && !data) throw interruptedBestiaryRequest();
    return bestiaryFailure(data, response.status);
  }
  let result;
  try {
    await readSseEvents(response, event => {
      if (event.kind === "progress") onProgress(event.data);
      if (event.kind === "result") result = event.data;
      if (event.kind === "error") result = bestiaryFailure(event.data, event.data.status);
    });
  } catch (error) {
    if (!result) throw interruptedBestiaryRequest(error);
  }
  if (!result) throw interruptedBestiaryRequest();
  return result;
}

function interruptedBestiaryRequest(cause) {
  const error = new Error(runtimeText("bestiary:progress.interrupted", {
    defaultValue: "Connection lost before confirmation. Check the bestiary before trying again.",
  }));
  error.detail = cause?.message;
  return error;
}

function bestiaryFailure(data, status) {
  const payload = data || { code: status === 502 || status === 504 ? "bestiary_gateway_failed" : "" };
  return { ...sanitizeErrorEnvelope({ ...payload, ok: false }, { ok: false, status }),
    detail: serverMessageDetail(data), httpStatus: status };
}

async function readSseEvents(resp, onEvent) {
  for await (const event of sseEvents(resp)) onEvent(event);
}

async function* sseEvents(resp, allowInterrupted = false) {
  const reader = resp.body.getReader();
  const dec = new TextDecoder();
  let buf = "";
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      buf += dec.decode(value, { stream: true });
      for (;;) {
        const part = takeSseFrame(buf);
        if (!part) break;
        buf = part.rest;
        const event = parseSseData(part.frame);
        if (event) yield event;
      }
    }
    const last = parseSseData(buf + dec.decode());
    if (last) yield last;
  } catch (error) {
    if (!allowInterrupted) throw error;
  } finally {
    void reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}

// Re-attach to an architect turn the server is still running for this package.
// Replays every buffered event, then tails to the end — the same event
// vocabulary as the live stream. Returns true when a turn was attached,
// false when nothing is running (the stored architect state is the truth).
export async function attachArchitect(kind, id, onEvent) {
  const resp = await uiFetch(
    `/architect/stream?kind=${encodeURIComponent(kind)}&id=${encodeURIComponent(id)}`
  );
  if (resp.status === 404) return false;
  if (!resp.ok) {
    let payload = null;
    try {
      payload = await resp.json();
    } catch {
      // non-JSON error body — fall through to the status line
    }
    throw createServerMessageError(
      { ...(payload || { code: "architect_turn_failed" }), status: resp.status }
    );
  }
  await readArchitectStream(resp, onEvent);
  return true;
}

// Stream a WORLD-architect turn. Endpoint defaults to the world path so existing
// callers are unchanged; the story panel uses `streamStoryArchitect` below.
export function streamArchitect(body, onEvent) {
  return streamArchitectAt("/world-architect/chat", body, onEvent);
}

// Stream a STORY-architect turn (§С1.3). Same event vocabulary as the world one;
// the done payload additionally carries {story_id, story, stories}.
export function streamStoryArchitect(body, onEvent) {
  return streamArchitectAt("/story-architect/chat", body, onEvent);
}

// Stream a CHARACTER-architect turn. Same event vocabulary as the other two; the
// done payload additionally carries {character_id, character, characters}. Body:
// {message, character_id?, draft?, world_id?, story_id?} — create-on-first-turn
// when character_id is absent; the optional base ids ride ONLY with that create
// (they pin world_ref/story_ref and give the architect the base's public canon).
export async function streamCharacterArchitect(body, onEvent, receipt) {
  if (receipt) {
    if (await recoverCharacterTurn(receipt, onEvent)) return;
    body = { ...body, character_id: receipt.character_id };
  }
  return streamArchitectAt("/character-architect/chat", body, onEvent);
}

function responseErrorMessage(response, body, fallback) {
  let payload = body;
  try {
    payload = JSON.parse(body);
  } catch {
    payload = body;
  }
  return safeServerText(payload, `${fallback} (HTTP ${response.status})`);
}

function turnStreamError(message, retryable = true) {
  const error = new Error(message);
  error.retryable = retryable;
  return error;
}

function retryableTurnStatus(status) {
  return status === 408 || status === 425 || status === 429 || status >= 500;
}

function takeSseFrame(buffer) {
  const lf = buffer.indexOf("\n\n");
  const crlf = buffer.indexOf("\r\n\r\n");
  if (lf < 0 && crlf < 0) return null;
  if (crlf >= 0 && (lf < 0 || crlf < lf)) {
    return { frame: buffer.slice(0, crlf), rest: buffer.slice(crlf + 4) };
  }
  return { frame: buffer.slice(0, lf), rest: buffer.slice(lf + 2) };
}

function parseSseData(frame) {
  const data = frame
    .split(/\r?\n/)
    .filter((line) => line === "data" || line.startsWith("data:"))
    .map((line) => line.slice(5).replace(/^ /, ""))
    .join("\n");
  if (!data) return null;
  try {
    return JSON.parse(data);
  } catch {
    throw new Error(apiText("invalidTurnEvent", "The server sent a damaged turn event"));
  }
}

export function createTurnRequestId() {
  const cryptoApi = globalThis.crypto;
  if (typeof cryptoApi?.randomUUID === "function") return cryptoApi.randomUUID();
  if (typeof cryptoApi?.getRandomValues !== "function") {
    throw new Error(apiText("requestIdFailed", "Could not create a turn identifier"));
  }
  const bytes = cryptoApi.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0"));
  return `${hex.slice(0, 4).join("")}-${hex.slice(4, 6).join("")}-${hex
    .slice(6, 8)
    .join("")}-${hex.slice(8, 10).join("")}-${hex.slice(10).join("")}`;
}

// Stream one logical player turn. The caller owns `requestId` and MUST reuse it
// for a manual retry: the backend uses it to return an already-committed turn
// without executing model calls or tools twice.
export async function streamTurn(
  text,
  requestId,
  onEvent,
  { signal, legacyResume = false, chatId = "", history = null, movementMode = "", returnToGm = false } = {}
) {
  if (!requestId || typeof onEvent !== "function") {
    throw turnStreamError(apiText("invalidTurnRequest", "Invalid turn request"), false);
  }
  const body = { text, request_id: requestId };
  if (returnToGm) body.return_to_gm = true;
  if (movementMode) body.movement_mode = movementMode;
  if (legacyResume === true) body.legacy_resume = true;
  if (String(chatId || "").trim()) body.chat_id = String(chatId).trim();
  if (history && (history.kind === "edit" || history.kind === "branch")) {
    body.history = {
      kind: history.kind,
      turn: history.turn,
      ...(history.expected_head && { expected_head: history.expected_head }),
      ...(String(history.title || "").trim()
        ? { title: String(history.title).trim() }
        : {}),
    };
  }
  const resp = await uiFetch("/turn", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
    signal,
  });
  if (!resp.ok) {
    const body = await resp.text();
    throw turnStreamError(
      responseErrorMessage(resp, body, apiText("turnFailed", "The turn failed")),
      retryableTurnStatus(resp.status)
    );
  }
  return readTurnStream(resp, requestId, onEvent);
}

// Re-attach to a turn the server is still running (or has just committed).
// Replays every buffered event, then tails the live stream to the terminal
// `done` frame — same framing contract as `streamTurn`. A turn that is gone
// without a durable commit throws a non-retryable error with
// `code === "turn_not_running"`.
export async function attachTurn(chatId, requestId, onEvent, { signal } = {}) {
  if (!requestId || typeof onEvent !== "function") {
    throw turnStreamError(apiText("invalidTurnRequest", "Invalid turn request"), false);
  }
  const query = String(chatId || "").trim()
    ? `?chat_id=${encodeURIComponent(String(chatId).trim())}`
    : "";
  const resp = await uiFetch(
    `/turn/${encodeURIComponent(requestId)}/stream${query}`,
    { signal }
  );
  if (!resp.ok) {
    const body = await resp.text();
    let code = "";
    try {
      code = JSON.parse(body)?.code || "";
    } catch {
      code = "";
    }
    if (code === "turn_not_running") {
      const error = turnStreamError(
        apiText("turnNotRunning", "The turn is no longer running on the server"),
        false
      );
      error.code = code;
      throw error;
    }
    throw turnStreamError(
      responseErrorMessage(resp, body, apiText("turnFailed", "The turn failed")),
      retryableTurnStatus(resp.status)
    );
  }
  return readTurnStream(resp, requestId, onEvent);
}

// Shared SSE reader for `streamTurn`/`attachTurn`: parses `data:` frames,
// forwards events, validates and returns the single terminal `done` frame.
async function readTurnStream(resp, requestId, onEvent) {
  if (!resp.body) {
    throw new Error(apiText("turnStreamMissing", "The server did not open the turn stream"));
  }

  let terminal = null;

  await readSseEvents(resp, ev => {
    if (terminal) {
      throw new Error(apiText("eventAfterTurn", "The server sent an event after the turn had finished"));
    }
    if (ev.kind === "done") {
      if (
        typeof ev.ok !== "boolean" ||
        typeof ev.retryable !== "boolean" ||
        typeof ev.replayed !== "boolean"
      ) {
        throw new Error(apiText("turnResultUnconfirmed", "The server did not confirm the turn result"));
      }
      if (!ev.request_id || String(ev.request_id) !== requestId) {
        throw new Error(apiText("wrongTurnConfirmed", "The server confirmed another turn"));
      }
      terminal = ev;
      return;
    }
    onEvent(ev);
  });
  if (!terminal) {
    throw new Error(
      apiText("connectionClosedBeforeTurn", "The connection closed before the turn was confirmed")
    );
  }
  return terminal;
}
