import { readChatUpdate } from "./initialGame.js";

export function watchChat(api, id, since, onUpdate) {
  let controller;
  let timer;
  let retry = 1000;

  function stop() {
    clearTimeout(timer);
    controller?.abort();
  }

  async function check() {
    stop();
    if (document.hidden) return;
    controller = new AbortController();
    const { signal } = controller;
    timer = setTimeout(check, 30000);
    try {
      const data = await api.syncChat(id, { since, signal });
      if (signal.aborted) return;
      clearTimeout(timer);
      if (data?.httpStatus === 404 && data.code === "chat_not_found") {
        onUpdate({ deleted: true });
        return;
      }
      const update = readChatUpdate(data, id);
      if (update.session || update.turn) {
        onUpdate(update);
        return;
      }
      retry = 1000;
      timer = setTimeout(check, 0);
    } catch {
      if (signal.aborted) return;
      clearTimeout(timer);
      timer = setTimeout(check, retry);
      retry = Math.min(15000, retry * 2);
    }
  }

  document.addEventListener("visibilitychange", check);
  window.addEventListener("online", check);
  window.addEventListener("focus", check);
  window.addEventListener("pageshow", check);
  void check();
  return () => {
    stop();
    document.removeEventListener("visibilitychange", check);
    window.removeEventListener("online", check);
    window.removeEventListener("focus", check);
    window.removeEventListener("pageshow", check);
  };
}
