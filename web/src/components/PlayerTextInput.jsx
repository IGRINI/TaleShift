import { useLayoutEffect, useRef } from "react";
import { playerInputEdit, playerInputSpans } from "../playerInput.js";
import "./player-text-input.css";

export default function PlayerTextInput({ inputRef, value, onValueChange, ...props }) {
  const localRef = useRef(null);
  const ref = inputRef ?? localRef;
  const mirror = useRef(null);

  useLayoutEffect(() => {
    const input = ref.current;
    let editing = false;
    function beforeInput(event) {
      if (editing || !event.cancelable || event.isComposing) return;
      const edit = playerInputEdit(input.value, input.selectionStart, input.selectionEnd, event.inputType, event.data);
      if (!edit) return;
      event.preventDefault();
      const direction = input.selectionDirection;
      if (edit.insert || edit.from !== edit.to) {
        editing = true;
        try {
          input.setSelectionRange(edit.from, edit.to);
          const command = edit.insert ? "insertText" : "delete";
          if (!input.ownerDocument.execCommand?.(command, false, edit.insert)) {
            input.setRangeText(edit.insert, edit.from, edit.to, "end");
            onValueChange(input.value);
          }
        } finally {
          editing = false;
        }
      }
      input.setSelectionRange(edit.anchor, edit.focus, direction);
    }
    input.addEventListener("beforeinput", beforeInput);
    return () => input.removeEventListener("beforeinput", beforeInput);
  }, [ref, onValueChange]);

  function syncScroll() {
    mirror.current.scrollTop = ref.current.scrollTop;
    mirror.current.scrollLeft = ref.current.scrollLeft;
  }
  useLayoutEffect(syncScroll, [value, ref]);

  return (
    <div className="player-input">
      <div className="player-input-layer player-input-highlight" ref={mirror} aria-hidden="true">
        {playerInputSpans(value).map(({ kind, start, text }) =>
          kind === "action" ? text : <span className={`player-input-${kind}`} key={start}>{text}</span>
        )}
        {value.endsWith("\n") && "\u200b"}
      </div>
      <textarea {...props} className="player-input-layer" ref={ref} value={value}
        onChange={(event) => onValueChange(event.target.value)} onScroll={syncScroll} />
    </div>
  );
}
