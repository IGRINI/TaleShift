import { playerInputSpans } from "./playerInput.js";

const preamble = /^(?:(?:давай(?:те)?|пожалуйста|можно|хочу|please|let['’]s|can we|could we)[,\s]+)*/iu;
const ru = /^(?:откат(?:и|ись|ите|ить|иться|им|имся| времени| на ход|$)|отмота(?:й|йте|ем|ть)|переигра(?:й|йте|ем|ть)|верни(?:те)? время назад)(?=$|[\s,.!?])/iu;
const en = /^(?:rewind|roll ?back|undo (?:the |my )?(?:last |previous )?(?:turn|action)|replay (?:the |that )?(?:last |previous )?(?:scene|turn))\b/i;

export function requestsRewind(text) {
  if (text.trim().toLowerCase() === "/rewind") return true;
  return playerInputSpans(text).some(({ kind, text }) => {
    if (kind !== "aside") return false;
    const request = text.slice(1).replace(/\]$/, "").trim().replace(preamble, "");
    return ru.test(request) || en.test(request);
  });
}

export function rewindChoices(messages) {
  return messages.filter(m => m.type === "player" && m.rewindable === true &&
    Number.isInteger(m.turn) && m.turn > 0 && m.text?.trim()).reverse();
}
