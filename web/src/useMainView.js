import { useEffect, useState } from "react";
import { isTelegram } from "./telegram.js";

const STORAGE_KEY = "gmlab.mainView";
const MAIN_TABS = new Set(["chat", "library", "bestiary", "atlas"]);

function readMainView() {
  if (isTelegram) return "chat";
  try {
    const saved = window.sessionStorage.getItem(STORAGE_KEY);
    if (MAIN_TABS.has(saved)) return saved;
  } catch {}
  return "chat";
}

export default function useMainView() {
  const [mainView, setMainView] = useState(readMainView);

  useEffect(() => {
    try {
      const tab = MAIN_TABS.has(mainView) ? mainView : "library";
      window.sessionStorage.setItem(STORAGE_KEY, tab);
    } catch {}
  }, [mainView]);

  return { mainView, setMainView };
}
