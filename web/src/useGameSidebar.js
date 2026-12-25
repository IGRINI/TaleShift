import { useCallback, useEffect, useState } from "react";
import { isMini } from "./mini.js";

const storageKey = "gmlab.chatsOpen";
const portraitTablet = "(min-width: 701px) and (max-width: 1220px) and (orientation: portrait)";
export const drawerQuery = isMini ? "all" : "(max-width: 700px), " + portraitTablet;

function readDesktopPreference() {
  try {
    return window.localStorage.getItem(storageKey) !== "0";
  } catch {
    return true;
  }
}

export default function useGameSidebar() {
  const [tablet, setTablet] = useState(() => window.matchMedia(portraitTablet).matches);
  const [mobile, setMobile] = useState(() => window.matchMedia(drawerQuery).matches);
  const [desktopOpen, setDesktopOpen] = useState(readDesktopPreference);
  const [drawerOpen, setDrawerOpen] = useState(false);

  useEffect(() => {
    const query = window.matchMedia(drawerQuery);
    const portrait = window.matchMedia(portraitTablet);
    const onChange = () => {
      setTablet(portrait.matches);
      setDrawerOpen(false);
      setMobile(query.matches);
    };
    query.addEventListener("change", onChange);
    portrait.addEventListener("change", onChange);
    return () => {
      query.removeEventListener("change", onChange);
      portrait.removeEventListener("change", onChange);
    };
  }, []);

  useEffect(() => {
    try {
      window.localStorage.setItem(storageKey, desktopOpen ? "1" : "0");
    } catch {}
  }, [desktopOpen]);

  const closeDrawer = useCallback(() => setDrawerOpen(false), []);
  const toggle = useCallback(() => {
    const setOpen = mobile ? setDrawerOpen : setDesktopOpen;
    setOpen(open => !open);
  }, [mobile]);

  return { mobile, tablet: !isMini && tablet, open: mobile ? drawerOpen : desktopOpen, toggle, closeDrawer };
}
