import { useCallback, useEffect, useState } from "react";

const storageKey = "gmlab.chatsOpen";
const breakpoint = "(max-width: 700px)";

function readDesktopPreference() {
  try {
    return window.localStorage.getItem(storageKey) !== "0";
  } catch {
    return true;
  }
}

export default function useGameSidebar() {
  const [mobile, setMobile] = useState(() => window.matchMedia(breakpoint).matches);
  const [desktopOpen, setDesktopOpen] = useState(readDesktopPreference);
  const [drawerOpen, setDrawerOpen] = useState(false);

  useEffect(() => {
    const query = window.matchMedia(breakpoint);
    const onChange = () => {
      setDrawerOpen(false);
      setMobile(query.matches);
    };
    query.addEventListener("change", onChange);
    return () => query.removeEventListener("change", onChange);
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

  return { mobile, open: mobile ? drawerOpen : desktopOpen, toggle, closeDrawer };
}
