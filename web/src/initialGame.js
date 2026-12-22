import { createServerMessageError } from "./serverMessages.js";

function eventsOf(transcript) {
  const events = Array.isArray(transcript) ? transcript : transcript?.events;
  if (transcript?.ok === false || !Array.isArray(events)) throw createServerMessageError(transcript);
  return events;
}

async function discover(api, chatId) {
  try {
    const turn = await api.activeTurn(chatId, { signal: AbortSignal.timeout(5000) });
    if (turn?.ok !== false && (!chatId || turn.chat_id === chatId)) return turn;
  } catch {}
  return null;
}

export async function loadInitialGame(api, selectedId) {
  let turn = await discover(api, selectedId);
  const id = selectedId || turn?.chat_id;
  if (!turn?.request_id) {
    try {
      const signal = AbortSignal.timeout(8000);
      const [state, transcript] = await Promise.all([api.state({ signal }), api.transcript({ signal })]);
      if (!state || state.ok === false) throw createServerMessageError(state);
      const current = state.visuals?.chat_id || state.chat_id || id;
      if (!current || (id && current !== id)) throw createServerMessageError(state);
      return { session: { chat: { id: current }, state, transcript: { events: eventsOf(transcript) } } };
    } catch (error) {
      if (!id) throw error;
      turn = await discover(api, id);
    }
  }
  const session = await api.activateChat(id, { signal: AbortSignal.timeout(15000) });
  if (!session?.ok || session.chat?.id !== id || !session.state || session.state.ok === false) {
    throw createServerMessageError(session);
  }
  return { session: { ...session, transcript: { events: eventsOf(session.transcript) } }, turn };
}
