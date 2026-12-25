export function miniMode(search) {
  return new URLSearchParams(search).get("mini") === "1";
}

export const isMini = typeof window !== "undefined" && miniMode(window.location?.search);

export function windowAction(action) {
  if (!isMini) return;
  return window.__TAURI__?.core.invoke("mini_window", { action });
}
