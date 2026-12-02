import { api } from "./api.js";

const listeners = new Set();
const debugKey = "taleshift.bestiary.debug";
function loadDebug() {
  try { return localStorage.getItem(debugKey) === "true"; } catch { return false; }
}
let state = { busy: false, error: "", saved: false, version: 0, activity: null, debug: loadDebug() };

function update(changes) {
  state = { ...state, ...changes };
  for (const listener of listeners) listener();
}

export function bestiaryProgress() {
  return state;
}

export function subscribeBestiary(listener) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function setBestiaryDebug(debug) {
  try { localStorage.setItem(debugKey, String(debug)); } catch {}
  update({ debug });
}

async function sendCancellation({ job, operation }) {
  try {
    const result = await (operation === "revision" ? api.cancelBestiaryJob(job) : api.cancelBestiaryGeneration(job));
    if (!result.ok) throw new Error(result.error);
  } catch (error) {
    if (state.busy && state.activity?.job === job) {
      update({ activity: { ...state.activity, cancelling: false, cancelError: error.message } });
    }
  }
}

export async function cancelBestiaryJob() {
  const { activity, busy } = state;
  if (!busy || !activity || activity.cancelling || (!activity.job && activity.operation !== "revision")) return;
  update({ activity: { ...activity, cancelling: true, cancelError: "" } });
  if (activity.job) await sendCancellation(activity);
}

function report(event) {
  const activity = state.activity;
  if (!activity || !event?.stage) return;
  const last = activity.events.at(-1);
  if (event.stage === "image_step" && last?.stage === event.stage && last.step === event.step
      && last.part === event.part && last.attempt === event.attempt) return;
  const entry = { ...event, elapsed: Date.now() - activity.started };
  const sameDraft = event.stage === "draft" && last?.stage === "draft"
    && last.attempt === event.attempt && last.first === event.first;
  const sameRevision = event.stage === "revising" && last?.stage === "revising";
  const events = sameDraft || sameRevision ? activity.events.slice(0, -1) : activity.events;
  const next = { ...activity, events: [...events, entry] };
  if (event.job) next.job = event.job;
  if (event.stage === "context") next.total = event.total;
  if (event.stage === "revising") next.operation = "revision";
  if (event.stage === "published") next.published = event.current;
  update({ activity: next, version: state.version + (event.stage === "published" ? 1 : 0) });
  if (event.job && !activity.job && next.cancelling) void sendCancellation(next);
}

export async function runBestiaryAction(action, { writes = true, activity = null } = {}) {
  if (state.busy) return;
  update({ busy: true, error: "", saved: false, activity: activity && { ...activity, started: Date.now(), events: [] } });
  try {
    await action(report);
    const stage = state.activity?.events.at(-1)?.stage;
    const completedWrite = writes && stage !== "revisionCancelled";
    update({ busy: false, saved: completedWrite && (stage !== "cancelled" || state.activity.published > 0),
      version: state.version + (completedWrite ? 1 : 0) });
  } catch (error) {
    const message = error.message || String(error);
    report({ stage: "failed", message, reason: error.detail, status: error.status });
    update({ busy: false, error: message, version: state.version + (activity && writes ? 1 : 0) });
  }
}
