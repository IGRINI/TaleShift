export const maxBestiaryPackSize = 256;
export const maxBestiarySelection = 4096;

export function toggleLoadedSelection(selected, loaded, key = value => value) {
  const selectedIds = new Set(selected.map(key));
  if (loaded.every(item => selectedIds.has(key(item)))) {
    const loadedIds = new Set(loaded.map(key));
    return selected.filter(item => !loadedIds.has(key(item)));
  }
  return [...selected, ...loaded.filter(item => !selectedIds.has(key(item)))];
}

export function createBestiaryFeed(fetchPage, publish, pageSize) {
  let pages = [];
  let working = false;
  let stopped = false;
  let needsReload = false;
  let failed = "";
  let timer;

  function snapshot(error = "") {
    const creatures = new Map();
    for (const page of pages) {
      for (const card of page.creatures) creatures.set(card.id, card);
    }
    publish({
      rows: [...creatures.values()],
      more: !!pages.at(-1)?.has_more,
      loading: working && !pages.length,
      working,
      error,
    });
  }

  async function load(action) {
    if (stopped) return;
    if (working) {
      if (action === "reload") needsReload = true;
      return;
    }
    if (action === "append" && pages.length && !pages.at(-1).has_more) return;
    working = true;
    failed = "";
    clearTimeout(timer);
    snapshot();
    try {
      const next = pages.slice();
      const first = action === "append" ? pages.length : 0;
      const end = action === "append" ? first + 1 : Math.max(1, pages.length);
      for (let i = first; i < end; i++) {
        if (action === "poll" && !pages[i].creatures.some(c => c.image_status === "pending")) continue;
        const page = await fetchPage(i * pageSize);
        if (stopped) return;
        next[i] = page;
        if (!page.has_more || !page.creatures.length) {
          next.length = i + 1;
          next[i] = { ...page, has_more: false };
          break;
        }
      }
      pages = next;
    } catch (error) {
      if (stopped) return;
      failed = action;
      working = false;
      snapshot(error.message || String(error));
    }
    if (stopped) return;
    working = false;
    if (!failed) snapshot();
    if (needsReload) {
      needsReload = false;
      return load("reload");
    }
    if ((!failed || failed === "poll") && pages.some(p => p.creatures.some(c => c.image_status === "pending"))) {
      timer = setTimeout(() => load("poll"), failed ? 5000 : 3000);
    }
  }

  return {
    next: () => !failed && load("append"),
    reload: () => load("reload"),
    retry: () => load(failed || "reload"),
    stop: () => { stopped = true; clearTimeout(timer); },
  };
}
