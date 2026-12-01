const listeners = new Set();
let state = { busy: false, error: "", saved: false, version: 0 };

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

export async function runBestiaryAction(action, { writes = true } = {}) {
  if (state.busy) return;
  update({ busy: true, error: "", saved: false });
  try {
    await action();
    update({ busy: false, saved: writes, version: state.version + (writes ? 1 : 0) });
  } catch (error) {
    update({ busy: false, error: error.message || String(error) });
  }
}
