import { useEffect, useEffectEvent } from "react";

export const isTelegram = !!globalThis.document?.getElementById?.("taleshift-telegram");

export function prepareTelegram(app) {
  if (!app) return;
  if (app.isVersionAtLeast("6.9")) app.setHeaderColor("#232f3e");
  if (app.isVersionAtLeast("6.1")) app.setBackgroundColor("#192532");
  if (app.isVersionAtLeast("7.10")) app.setBottomBarColor("#192532");
  if (app.isVersionAtLeast("7.7")) app.disableVerticalSwipes();
  if (!app.isFullscreen) app.expand();
  app.ready();
  if (app.initData && !app.isFullscreen && app.isVersionAtLeast("8.0")) {
    try { app.requestFullscreen?.(); } catch {}
  }
}

export async function openTelegramSession(app, signal) {
  if (!app) return { status: "unavailable" };
  if (!app.initData) return { status: "outside" };
  const response = await fetch("/telegram/session", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(app.initData),
    redirect: "error",
    signal,
  });
  if (response.status === 204) return { status: "ready" };
  if (response.status === 401) return { status: "invalid" };
  if (response.status === 403) {
    const { user_id } = await response.json();
    return { status: "denied", userId: user_id };
  }
  if (response.status === 503) return { status: "setup" };
  return { status: "unavailable" };
}

export async function telegramFetch(input, init) {
  init.headers.set("X-TaleShift", "telegram");
  const response = await fetch(input, { ...init, mode: "same-origin", redirect: "error" });
  if (response.status === 401 && response.headers.get("x-taleshift-session") === "expired") {
    window.dispatchEvent(new Event("taleshift:session-expired"));
  }
  return response;
}

const backActions = new Set();

function handleBack() {
  const active = Array.from(backActions).sort((a, b) => a.priority - b.priority).at(-1);
  active?.close();
}

export function registerBack(app, close, priority) {
  if (!app?.isVersionAtLeast("6.1")) return;
  const entry = { close, priority };
  if (!backActions.size) {
    app.BackButton.onClick(handleBack);
    app.BackButton.show();
  }
  backActions.add(entry);
  return () => {
    backActions.delete(entry);
    if (!backActions.size) {
      app.BackButton.offClick(handleBack);
      app.BackButton.hide();
    }
  };
}

export function useTelegramBack(onBack, priority = 0) {
  const close = useEffectEvent(() => onBack?.());
  const active = isTelegram && !!onBack;
  useEffect(() => {
    if (active) return registerBack(window.Telegram.WebApp, close, priority);
  }, [active, priority]);
}
