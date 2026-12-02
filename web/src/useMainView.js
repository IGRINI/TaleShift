import { useEffect, useState } from "react";

const STORAGE_KEY = "gmlab.mainView";
const MAIN_TABS = new Set(["chat", "library", "bestiary", "image", "atlas"]);

function readMainView() {
  try {
    const saved = window.sessionStorage.getItem(STORAGE_KEY);
    if (MAIN_TABS.has(saved)) return saved;
  } catch {}
  return "chat";
}

export default function useMainView({ developerMode, imageEnabled, initialStateLoading }) {
  const [selectedView, setMainView] = useState(readMainView);
  const imageLabEnabled = developerMode && imageEnabled === true;
  const imageLabVisible = imageLabEnabled || (
    selectedView === "image" && developerMode && initialStateLoading && imageEnabled === undefined
  );
  const mainView = selectedView === "image" && !imageLabVisible ? "chat" : selectedView;

  useEffect(() => {
    if (selectedView !== mainView) {
      setMainView(mainView);
      return;
    }
    try {
      const tab = MAIN_TABS.has(mainView) ? mainView : "library";
      window.sessionStorage.setItem(STORAGE_KEY, tab);
    } catch {}
  }, [mainView, selectedView]);

  return { mainView, setMainView, imageLabEnabled, imageLabVisible };
}
