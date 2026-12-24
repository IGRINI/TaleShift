import { useState } from "react";
import { movementOptions, selectedMovement } from "./movement.js";

export function useMovement(chatId, character) {
  const [choices, setChoices] = useState({});
  const options = movementOptions(character);
  const key = "taleshift.movement." + chatId;
  let choice = choices[key];
  if (!choice) {
    try { choice = localStorage.getItem(key); } catch {}
  }
  const selected = selectedMovement(options, choice);
  function select(id) {
    setChoices(previous => ({ ...previous, [key]: id }));
    try { localStorage.setItem(key, id); } catch {}
  }
  return { options, selected, select };
}
