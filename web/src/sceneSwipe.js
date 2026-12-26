const excluded = "input, textarea, select, [contenteditable], [role=slider], [role=dialog], dialog, [popover], .dbg-backdrop, .game-context-dropdown, pre, table";

export function trackSceneSwipe(area, open, toggle) {
  let start;

  function cancel() {
    start = null;
  }

  function begin(event) {
    cancel();
    const target = event.target;
    if (event.touches.length !== 1 || !target.closest(".mini-rail, .scene-panel, .chat") || target.closest(excluded)) return;
    const touch = event.touches[0];
    const bounds = area.getBoundingClientRect();
    start = {
      id: touch.identifier,
      x: touch.clientX,
      y: touch.clientY,
      time: event.timeStamp,
      left: touch.clientX < bounds.left + bounds.width / 2,
      panel: !!target.closest(".scene-panel"),
    };
  }

  function move(event) {
    if (!start || event.timeStamp < start.time) return;
    const touch = event.touches[0];
    if (event.touches.length !== 1 || touch.identifier !== start.id) return cancel();
    const dy = Math.abs(touch.clientY - start.y);
    if (dy > 10 && dy >= Math.abs(touch.clientX - start.x)) cancel();
  }

  function end(event) {
    const from = start;
    cancel();
    if (!from || event.touches.length || event.timeStamp - from.time > 650) return;
    const touch = event.changedTouches[0];
    if (touch?.identifier !== from.id) return;
    const dx = touch.clientX - from.x;
    const dy = touch.clientY - from.y;
    if (Math.abs(dx) < 44 || Math.abs(dx) < 2 * Math.abs(dy)) return;
    const swipeRight = dx > 0 && !open;
    const swipeLeft = dx < 0 && (from.left || (open && from.panel));
    if (swipeRight || swipeLeft) toggle();
  }

  const listeners = { touchstart: begin, touchmove: move, touchend: end, touchcancel: cancel };
  for (const [type, handler] of Object.entries(listeners)) area.addEventListener(type, handler, { passive: true });
  return () => {
    for (const [type, handler] of Object.entries(listeners)) area.removeEventListener(type, handler);
  };
}
