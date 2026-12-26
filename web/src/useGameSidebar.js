import { useCallback, useEffect, useState } from "react";
import { isIPad, isMini } from "./mini.js";
import { isTelegram } from "./telegram.js";

const storageKey = "gmlab.chatsOpen";
const sceneKey = "gmlab.miniSceneOpen";
const narrowQuery = "(max-width: 700px)";
const portraitQuery = "(max-width: 1220px) and (orientation: portrait)";
const wideQuery = "(min-width: 620px)";
export const drawerQuery = isTelegram || isMini || isIPad(globalThis.navigator) ? "all" : narrowQuery + ", " + portraitQuery;

export function gameLayout(view = window) {
  const narrow = view.matchMedia(narrowQuery).matches;
  const portrait = view.matchMedia(portraitQuery).matches;
  const pulse = isTelegram || isMini || isIPad(view.navigator) || portrait;
  return {
    mobile: pulse || narrow,
    tablet: !isMini && pulse && !narrow,
    pulse,
    wide: pulse && view.matchMedia(wideQuery).matches,
  };
}

function usePanelPreference(key) {
  const [open, setOpen] = useState(() => {
    try {
      return window.localStorage.getItem(key) !== "0";
    } catch {
      return true;
    }
  });
  useEffect(() => {
    try {
      window.localStorage.setItem(key, open ? "1" : "0");
    } catch {}
  }, [key, open]);
  return [open, setOpen];
}

export default function useGameSidebar() {
  const [layout, setLayout] = useState(gameLayout);
  const { mobile } = layout;
  const [desktopOpen, setDesktopOpen] = usePanelPreference(storageKey);
  const [sceneOpen, setSceneOpen] = usePanelPreference(sceneKey);
  const [drawerOpen, setDrawerOpen] = useState(false);

  useEffect(() => {
    const queries = [narrowQuery, portraitQuery, wideQuery].map(query => window.matchMedia(query));
    const onChange = () => {
      setLayout(gameLayout());
      setDrawerOpen(false);
    };
    for (const query of queries) query.addEventListener("change", onChange);
    return () => {
      for (const query of queries) query.removeEventListener("change", onChange);
    };
  }, []);

  const toggleScene = useCallback(() => setSceneOpen(open => !open), [setSceneOpen]);
  const closeDrawer = useCallback(() => setDrawerOpen(false), []);
  const toggle = useCallback(() => {
    const setOpen = mobile ? setDrawerOpen : setDesktopOpen;
    setOpen(open => !open);
  }, [mobile, setDesktopOpen]);

  return { ...layout, sceneOpen, toggleScene, open: mobile ? drawerOpen : desktopOpen, toggle, closeDrawer };
}
