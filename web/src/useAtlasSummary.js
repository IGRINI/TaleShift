import { useCallback, useEffect, useState } from "react";
import { api } from "./api.js";
import { artPending } from "./atlasGeneration.js";

export default function useAtlasSummary(id, refreshToken = 0) {
  const [record, setRecord] = useState(null);
  const [version, setVersion] = useState(0);
  const refresh = useCallback(() => setVersion(n => n + 1), []);
  useEffect(() => {
    if (!id) return;
    const controller = new AbortController();
    let timer;
    async function read() {
      try {
        const data = await api.worldAtlasSummary(id, controller.signal);
        if (controller.signal.aborted) return;
        if (!data.ok) throw new Error(data.error);
        setRecord({ id, version, refreshToken, data });
        if (artPending(data.art_status)) timer = setTimeout(read, 2000);
      } catch (error) {
        if (!controller.signal.aborted) setRecord({ id, version, refreshToken, error: error.message });
      }
    }
    read();
    return () => { controller.abort(); clearTimeout(timer); };
  }, [id, refreshToken, version]);
  const current = record?.id === id && record.version === version && record.refreshToken === refreshToken ? record : null;
  return { ...current, loading: Boolean(id && !current), refresh };
}
