import { uiFetch } from "./api.js";
import {
  characterVoice, gmSegments, npcSegments, playRoleSegment, postTts, stripMarkup, ttsStop,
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
  if (provider === "voicestudio") prepare("gm", { provider, role: "gm" });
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

function visiblePart(event, index, count) {
  if (index === count - 1) return event;
  const data = event.data;
  const beats = data.beats?.length ? data.beats.slice(0, index + 1) : [];
  const response = beats.length ? beats.map(beat => beat.text).join(" ") : data.speech;
  return { ...event, data: { npc_id: data.npc_id, beats, response } };
}

function writeLine(item, dispatch) {
  const index = item.count - item.parts.length;
  const event = visiblePart(item.event, index, item.count);
  const gm = event.kind === "gm_narration";
  const text = gm ? event.data : event.data.response || "";
  let length = item.written || 0;
  const step = Math.max(4, Math.ceil((text.length - length) / 80));
  function write() {
    length += step;
    if (text.length <= 24 || length >= text.length) {
      dispatch(event);
      item.shown = index === item.count - 1;
      item.written = text.length;
      return;
    }
    const partial = text.slice(0, length);
    dispatch({ ...event, data: gm ? partial : { npc_id: event.data.npc_id, response: partial } });
    item.timer = setTimeout(write, 85);
  }
  write();
}

export function createSpokenTurn({ chatId, provider = "openai", dispatch, onError, play = playRoleSegment, request = postTts }) {
  const queue = [];
  const seen = new Set();
  const spoken = new Map();
  let active = null;
  let draining = Promise.resolve();
  let disabled = false;
  let notified = false;

  function prefetch() {
    let count = 0;
    for (const item of queue) {
      for (const part of item.parts) {
        if (++count > 2) return;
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
          spoken.set(item.key, index + 1);
          writeLine(item, dispatch);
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
          if (!item.shown && index < item.count - 1) {
            const event = visiblePart(item.event, index, item.count);
            dispatch(event);
            item.written = event.data.response?.length || 0;
          }
        }
        item.parts.shift();
        prefetch();
      }
      if (!item.shown) dispatch(item.event);
      queue.shift();
      active = null;
    }
  }

  return {
    accept(event, roster) {
      if (disabled) {
        dispatch(event);
        return;
      }
      if (event.kind === "delta" && ["npc_speech", "gm_narration"].includes(event.data?.channel)) return;
      const key = event.sid + (event.kind === "npc_speech" ? ":npc" : ":narration");
      const parts = seen.has(key) ? [] : partsFor(event, chatId, roster, provider).filter(part => stripMarkup(part.text));
      if (parts.length) seen.add(key);
      if (!parts.length && !queue.length) {
        dispatch(event);
        return;
      }
      const count = parts.length;
      const skip = spoken.get(key) || 0;
      queue.push({ key, parts: parts.slice(skip), event, count, shown: false });
      if (parts.length) prefetch();
      if (!active) draining = drain();
    },
    finish: () => draining,
    reconnect() { flush(false); seen.clear(); },
    cancel() { disabled = true; flush(false); },
    skip() { disabled = true; flush(true); },
  };
}
