import { useSyncExternalStore } from "react";

const STORAGE_KEY = "gmlab.interfaceSettings";
const DEFAULTS = Object.freeze({ sceneTransparency: 50, speechMuted: false });

function transparency(value) {
  return Number.isFinite(value)
    ? Math.max(0, Math.min(100, Math.round(value)))
    : DEFAULTS.sceneTransparency;
}

function load() {
  if (typeof window === "undefined") return DEFAULTS;
  try {
    const saved = JSON.parse(window.localStorage.getItem(STORAGE_KEY) || "null");
    return {
      sceneTransparency: transparency(saved?.sceneTransparency),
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
  setState({ ...state, sceneTransparency: transparency(value) });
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
