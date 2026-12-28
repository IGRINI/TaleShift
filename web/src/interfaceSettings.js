import { useSyncExternalStore } from "react";
import { isMacMini } from "./mini.js";

const STORAGE_KEY = "gmlab.interfaceSettings";
export const DEFAULT_MINI_TRANSPARENCY = isMacMini ? 100 : 0;
const DEFAULTS = Object.freeze({ sceneTransparency: 50, miniTransparency: DEFAULT_MINI_TRANSPARENCY, speechMuted: false });

function transparency(value, fallback) {
  return Number.isFinite(value)
    ? Math.max(0, Math.min(100, Math.round(value)))
    : fallback;
}

function load() {
  if (typeof window === "undefined") return DEFAULTS;
  try {
    const saved = JSON.parse(window.localStorage.getItem(STORAGE_KEY) || "null");
    return {
      sceneTransparency: transparency(saved?.sceneTransparency, DEFAULTS.sceneTransparency),
      miniTransparency: transparency(saved?.miniTransparency, DEFAULTS.miniTransparency),
      speechMuted: saved?.speechMuted === true,
    };
  } catch {
    return { ...DEFAULTS };
  }
}

let state = load();
const listeners = new Set();

function persist() {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
  } catch {
    // Private browsing or disabled storage must not break the interface.
  }
}

function setState(next) {
  state = next;
  persist();
  listeners.forEach((listener) => listener());
}

export function setSceneTransparency(value) {
  setState({ ...state, sceneTransparency: transparency(value, DEFAULTS.sceneTransparency) });
}

export function setMiniTransparency(value) {
  setState({ ...state, miniTransparency: transparency(value, DEFAULTS.miniTransparency) });
}

export function setSpeechMuted(speechMuted) {
  setState({ ...state, speechMuted });
}

function subscribe(listener) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useSpeechMuted() {
  return useSyncExternalStore(subscribe, () => state.speechMuted, () => DEFAULTS.speechMuted);
}

export function useSceneTransparency() {
  return useSyncExternalStore(subscribe, () => state.sceneTransparency, () => DEFAULTS.sceneTransparency);
}

export function useMiniTransparency() {
  return useSyncExternalStore(subscribe, () => state.miniTransparency, () => DEFAULTS.miniTransparency);
}
