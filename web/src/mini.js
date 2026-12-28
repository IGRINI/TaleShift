import { isTelegram } from "./telegram.js";

export function miniMode(search) {
  return new URLSearchParams(search).get("mini") === "1";
}

export const isMini = !isTelegram && typeof window !== "undefined" && miniMode(window.location?.search);
export const isNativeMini = isMini && !!window.__TAURI__;
export const isMacMini = isNativeMini && /^Mac/.test(window.navigator?.platform) && !isIPad(window.navigator);

export function isIPad({ userAgent = "", platform = "", maxTouchPoints = 0 } = {}) {
  return /\biPad\b/i.test(userAgent)
    || (maxTouchPoints > 1 && (platform === "MacIntel" || /\bMacintosh\b/.test(userAgent)));
}

export function windowAction(action) {
  if (!isMini) return;
  return window.__TAURI__?.core.invoke("mini_window", { action });
}
