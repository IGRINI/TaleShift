import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import { createBestiaryFeed } from "../bestiaryFeed.js";
import { requireOk } from "../bestiaryImages.js";

export function useCreatureFeed(source, filters, version, worldId, limit = 24) {
  const [result, setResult] = useState(null);
  const feed = useRef(null);
  const lastVersion = useRef(version);
  const key = JSON.stringify([source, filters, worldId, limit]);
  useEffect(() => {
    if (!source) return;
    const controller = new AbortController();
    const request = async offset => {
      const query = { ...filters, offset, limit, world_id: worldId };
      return requireOk(await (source === "*" ? api.bestiary(query, controller.signal) : api.bestiaryMembers(source, query, controller.signal)));
    };
    const current = createBestiaryFeed(request, state => setResult({ ...state, key }), limit);
    feed.current = current;
    const timer = setTimeout(current.next, 140);
    return () => {
      clearTimeout(timer);
      current.stop();
      controller.abort();
      feed.current = null;
    };
  }, [source, filters, worldId, limit, key]);
  useEffect(() => {
    if (lastVersion.current !== version) feed.current?.reload();
    lastVersion.current = version;
  }, [version]);
  if (result?.key !== key) return { rows: [], loading: true };
  return { ...result, loadMore: feed.current?.next, retry: feed.current?.retry };
}

export function FeedEnd({ result }) {
  const { t } = useTranslation("bestiary");
  const target = useRef(null);
  const { more, working, error, loadMore } = result;
  useEffect(() => {
    const node = target.current;
    if (!node || !more || working || error || !loadMore) return;
    const observer = new IntersectionObserver(entries => {
      if (entries.some(entry => entry.isIntersecting)) loadMore();
    }, { root: node.closest(".book-workspace, .dbg-modal-body"), rootMargin: "160px 0px" });
    observer.observe(node);
    return () => observer.disconnect();
  }, [more, working, error, loadMore, result.rows]);
  if (error) return <button type="button" className="btn" onClick={result.retry}>{t("retry")}</button>;
  if (!more) return null;
  return <div ref={target} style={{ minHeight: 1 }}>{working && <small role="status">{t("loading")}</small>}</div>;
}
