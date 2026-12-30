import { useEffect, useState } from "react";

export default function useDebugLog(fetchPage, clearLog, refreshKey, chatId) {
  const [cursors, setCursors] = useState([null]);
  const [page, setPage] = useState(null);
  const [error, setError] = useState("");
  const [clearing, setClearing] = useState(false);
  const before = cursors.at(-1);
  const current = page?.before === before ? page : null;

  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    const cursor = cursors.at(-1);
    let timer;
    let revision;
    async function load() {
      let delay = 3000;
      try {
        const data = await fetchPage({ chatId, before: cursor, revision, signal });
        if (signal.aborted) return;
        if (!data.ok) throw new Error(data.error);
        setPage({ enabled: data.enabled, before: cursor, entries: Array.isArray(data.entries) ? data.entries : [], next: data.next_before, receivedAt: performance.now() });
        if (Number.isSafeInteger(data.revision)) {
          revision = data.revision;
          delay = 0;
        }
        setError("");
      } catch (e) {
        if (!signal.aborted) setError(String(e?.message || e));
      }
      if (!signal.aborted) timer = window.setTimeout(load, delay);
    }
    void load();
    return () => {
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [fetchPage, chatId, cursors, refreshKey]);

  const clear = async () => {
    setClearing(true);
    try {
      const data = await clearLog(chatId);
      if (!data.ok) throw new Error(data.error);
      setError("");
      setPage(null);
      setCursors([null]);
    } catch (e) {
      setError(String(e?.message || e));
    } finally {
      setClearing(false);
    }
  };

  return {
    current, error, clearing, clear,
    refresh: () => setCursors(value => [...value]),
    newer: before == null ? null : () => setCursors(cursors.slice(0, -1)),
    older: current?.next == null ? null : () => setCursors([...cursors, current.next]),
  };
}
