import { uiFetch } from "./api.js";
import {
  characterVoice, gmSegments, npcSegments, playRoleSegment, postTts, speechParts, ttsStop,
} from "./ttsStore.js";

export function prepareCast(chatId, scene, roster, prepared, signal, provider = "openai") {
  function prepare(id, body) {
    if (prepared.has(id)) return;
    prepared.add(id);
    uiFetch(`/tts/${provider}/voice`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
      signal,
    }).then(response => {
      if (!response.ok) prepared.delete(id);
    }).catch(() => prepared.delete(id));
  }
  if (["voicestudio", "omnivoice"].includes(provider)) prepare("gm", { provider, role: "gm" });
  const present = new Set(scene?.present_npcs || []);
  for (const npc of roster || []) {
    if (present.has(npc.id)) prepare(`npc:${npc.id}`, characterVoice(chatId, npc, provider));
  }
}

function partsFor(event, chatId, roster, provider) {
  if (event.kind === "gm_narration") return gmSegments(event.data, chatId, provider);
  if (event.kind !== "npc_speech") return [];
  const data = event.data || {};
  const npc = roster.find(n => data.npc_id ? n.id === data.npc_id : n.name === event.agent)
    || { id: data.npc_id, name: event.agent };
  return npcSegments({ ...data, npc, chatId, provider });
}

function visiblePart({ event, parts, count }) {
  if (parts.length === 1) return event;
  const { segmentIndex = count - parts.length, end } = parts[0];
  const data = event.data;
  if (event.kind === "gm_narration") return { ...event, data: data.slice(0, end).trimEnd() };
  const beats = data.beats?.slice(0, segmentIndex + 1) || [];
  const prefix = text => text.trim().slice(0, end).trimEnd();
  if (beats.length && end != null) {
    const last = beats.at(-1);
    beats[beats.length - 1] = { ...last, text: prefix(last.text) };
  }
  const response = beats.length ? beats.map(beat => beat.text).join(" ")
    : [data.speech || (!data.action && data.response), data.action].filter(Boolean)
      .slice(0, segmentIndex + 1).map((text, i) => i === segmentIndex ? prefix(text) : text).join(" ");
  return { ...event, data: { npc_id: data.npc_id, beats, response } };
}

function lineText(event) {
  return event.kind === "gm_narration" ? event.data : event.data.response || "";
}

function showPart(item, dispatch, event = visiblePart(item)) {
  dispatch(event);
  item.shown = event === item.event;
  item.written = lineText(event).length;
  item.timer = null;
}

function writeLine(item, dispatch) {
  const event = visiblePart(item);
  const text = lineText(event);
  const gm = event.kind === "gm_narration";
  let length = item.written || 0;
  const remaining = text.length - length;
  const step = Math.max(4, Math.ceil(remaining / 80));
  function write() {
    length += step;
    if (remaining <= 24 || length >= text.length) {
      showPart(item, dispatch, event);
      return;
    }
    const partial = text.slice(0, length);
    dispatch({ ...event, data: gm ? partial : { npc_id: event.data.npc_id, response: partial } });
    item.timer = setTimeout(write, 85);
  }
  write();
}

export function createSpokenTurn({
  chatId, provider = "openai", model = "omnivoice", syncText = false,
  dispatch, onError, play = playRoleSegment, request = postTts,
}) {
  const queue = [];
  const seen = new Set();
  const spoken = new Map();
  let active = null;
  let draining = Promise.resolve();
  let disabled = false;
  let notified = false;

  function prefetch() {
    const waitForStart = ["voicestudio", "omnivoice"].includes(provider) && model === "omnivoice" && !active?.parts[0]?.started;
    const limit = waitForStart ? 1 : 2;
    let count = 0;
    for (const item of queue) {
      for (const part of item.parts) {
        if (++count > limit) return;
        if (part.request) continue;
        part.abort = new AbortController();
        part.request = request(part, { stream: true, signal: part.abort.signal });
        part.request.catch(() => {});
      }
    }
  }

  function flush(show) {
    if (active) ttsStop(active.key);
    active = null;
    for (const item of queue.splice(0)) {
      clearTimeout(item.timer);
      for (const part of item.parts) part.abort?.abort();
      if (show && !item.shown) dispatch(item.event);
    }
  }

  async function drain() {
    while (queue.length) {
      const item = queue[0];
      active = item;
      while (item.parts.length) {
        const part = item.parts[0];
        const index = item.count - item.parts.length;
        const outcome = await play(item.key, part, () => {
          if (active !== item) return;
          part.started = true;
          spoken.set(item.key, index + 1);
          if (syncText) writeLine(item, dispatch);
          prefetch();
        });
        if (active !== item) return;
        clearTimeout(item.timer);
        if (outcome === "stopped") {
          disabled = true;
          flush(true);
          return;
        }
        if (outcome !== "ended") {
          part.abort?.abort();
          if (!notified) onError(outcome);
          notified = true;
        }
        if (syncText && item.parts.length > 1 && (item.timer != null || !part.started)) showPart(item, dispatch);
        item.parts.shift();
        prefetch();
      }
      if (!item.shown) dispatch(item.event);
      queue.shift();
      active = null;
    }
  }

  return {
    syncText,
    accept(event, roster) {
      if (disabled || !syncText) dispatch(event);
      if (disabled) return;
      if (event.kind === "delta" && ["npc_speech", "gm_narration"].includes(event.data?.channel)) return;
      const key = event.sid + (event.kind === "npc_speech" ? ":npc" : ":narration");
      const parts = seen.has(key) ? [] : speechParts(partsFor(event, chatId, roster, provider), model);
      if (parts.length) seen.add(key);
      if (!syncText && !parts.length) return;
      if (!parts.length && !queue.length) {
        dispatch(event);
        return;
      }
      const count = parts.length;
      const skip = spoken.get(key) || 0;
      const written = syncText && skip && skip < count
        ? lineText(visiblePart({ event, parts: parts.slice(skip - 1), count })).length : 0;
      queue.push({ key, parts: parts.slice(skip), event, count, shown: !syncText, written });
      if (parts.length) prefetch();
      if (!active) draining = drain();
    },
    finish: () => draining,
    reconnect() { flush(false); seen.clear(); },
    cancel() { disabled = true; flush(false); },
    skip() { disabled = true; flush(true); },
  };
}
