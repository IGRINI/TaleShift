export function trackComposerViewport(input) {
  const viewport = window.visualViewport;
  const app = input.closest(".app");
  if (!viewport || !app) return;

  let frame = 0;
  function reset() {
    app.classList.remove("composer-viewport");
    app.style.removeProperty("--visible-top");
    app.style.removeProperty("--visible-height");
  }

  function sync() {
    frame = 0;
    const height = viewport.height;
    const hidden = document.documentElement.clientHeight - height;
    if (document.activeElement !== input || viewport.scale !== 1 || height <= 0 || hidden < 1) {
      reset();
      return;
    }
    const top = Math.min(hidden, Math.max(0, viewport.offsetTop));
    app.style.setProperty("--visible-top", top + "px");
    app.style.setProperty("--visible-height", height + "px");
    app.classList.add("composer-viewport");
  }

  function schedule() {
    if (!frame) frame = requestAnimationFrame(sync);
  }

  const events = [
    [input, "focus"], [input, "blur"], [viewport, "resize"], [viewport, "scroll"], [window, "resize"],
  ];
  for (const [target, event] of events) target.addEventListener(event, schedule);
  sync();
  return () => {
    for (const [target, event] of events) target.removeEventListener(event, schedule);
    cancelAnimationFrame(frame);
    reset();
  };
}
