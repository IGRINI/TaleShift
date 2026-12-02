import { useRef, useState } from "react";
import { api } from "./api.js";
import { createServerMessageError, localizeServerMessage } from "./serverMessages.js";

export default function useArchitectCancellation(t, setError) {
  const active = useRef(null);
  const [phase, setPhase] = useState("idle");

  function begin() {
    active.current = { id: "", phase: "generating" };
    setPhase("generating");
  }

  function change(turn, next) {
    turn.phase = next;
    setPhase(next);
  }

  async function sendCancel(turn) {
    try {
      const result = await api.cancelArchitect(turn.id);
      if (active.current !== turn) return;
      if (result?.code === "architect_not_running") return;
      if (!result?.ok) throw createServerMessageError(result);
      if (result.status === "saving") change(turn, "saving");
    } catch (error) {
      if (active.current !== turn || turn.phase !== "cancelling") return;
      change(turn, "generating");
      setError(localizeServerMessage(error, t, { fallbackCode: "architect_cancel_failed" }));
    }
  }

  function cancel() {
    const turn = active.current;
    if (turn?.phase !== "generating") return;
    setError("");
    change(turn, "cancelling");
    if (turn.id) void sendCancel(turn);
  }

  function observe(event) {
    const turn = active.current;
    if (!turn) return;
    if (event.kind === "architect_started") {
      turn.id = event.request_id;
      if (turn.phase === "cancelling") void sendCancel(turn);
    } else if (event.kind === "architect_saving") {
      change(turn, "saving");
    }
  }

  function finish() {
    active.current = null;
    setPhase("idle");
  }

  return { phase, begin, cancel, observe, finish };
}
