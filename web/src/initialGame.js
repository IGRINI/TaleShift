import { createServerMessageError } from "./serverMessages.js";

export function readChatUpdate(data, id, requireSession = false) {
  if (!data?.ok || data.chat_id !== id || (data.turn && (data.turn.chat_id !== id || !data.turn.request_id))) {
    throw createServerMessageError(data);
  }
  if (!requireSession && !data.chat && !data.state && !data.transcript) return { turn: data.turn };
  const { chat, state, transcript } = data;
  const events = Array.isArray(transcript) ? transcript : transcript?.events;
  if (chat?.id !== id || !chat.revision || state?.visuals?.chat_id !== id || state.ok === false ||
      transcript?.ok === false || !Array.isArray(events)) {
    throw createServerMessageError(data);
  }
  return { session: { ...data, transcript: { events } }, turn: data.turn };
}

export async function loadChatSession(api, id) {
  if (!id) throw createServerMessageError({ code: "chat_not_found" });
  const data = await api.syncChat(id, { signal: AbortSignal.timeout(15000) });
  return readChatUpdate(data, id, true);
}

export async function loadInitialGame(api, selectedId) {
  const id = selectedId || (await api.activeTurn("", { signal: AbortSignal.timeout(5000) }))?.chat_id;
  return loadChatSession(api, id);
}
