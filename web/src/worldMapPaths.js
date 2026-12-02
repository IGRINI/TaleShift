import { hexCenter } from "./worldMapGeometry.js";

const cellKey = ({ x, y }) => x + "," + y;

function curve({ from, to }, bend, offset) {
  const a = hexCenter(from.x, from.y), b = hexCenter(to.x, to.y);
  a.y += offset;
  b.y += offset;
  const cx = (a.x + b.x) / 2 - (b.y - a.y) * bend;
  const cy = (a.y + b.y) / 2 + (b.x - a.x) * bend;
  return { from, to, a, b, cx, cy };
}

export function riverCurve(edge) {
  const { from, to } = edge;
  const side = (from.x + from.y + to.x * 2 + to.y * 3) % 2 ? 1 : -1;
  const bend = side * (0.18 + (from.x * 3 + from.y * 7 + to.x + to.y) % 4 * 0.035);
  return curve(edge, bend, 0);
}

export function roadCurve(edge) {
  const { from, to } = edge;
  const side = (from.x + 3 * from.y + to.x + to.y) % 2 ? 1 : -1;
  const bend = side * (0.075 + 0.02 * ((from.x + from.y + 3 * to.x + to.y) % 3));
  return curve(edge, bend, 3.2);
}

function pointAt({ a, b, cx, cy }, t) {
  const s = 1 - t;
  return { x: s * s * a.x + 2 * s * t * cx + t * t * b.x, y: s * s * a.y + 2 * s * t * cy + t * t * b.y };
}

function tangentAt({ a, b, cx, cy }, t) {
  return { x: (1 - t) * (cx - a.x) + t * (b.x - cx), y: (1 - t) * (cy - a.y) + t * (b.y - cy) };
}

export function crossingMark(curve, hex, t) {
  const direction = tangentAt(curve, t);
  return { ...pointAt(curve, t), hex, angle: Math.atan2(direction.y, direction.x) * 180 / Math.PI };
}

export function segmentPath(curve, bends) {
  const start = bends.has(cellKey(curve.from)) ? .26 : 0;
  const end = bends.has(cellKey(curve.to)) ? .74 : 1;
  const a = pointAt(curve, start), b = pointAt(curve, end), direction = tangentAt(curve, start);
  const cx = a.x + (end - start) * direction.x, cy = a.y + (end - start) * direction.y;
  return `M${a.x.toFixed(2)},${Number(a.y.toFixed(2))}Q${cx.toFixed(2)},${cy.toFixed(2)} ${b.x.toFixed(2)},${Number(b.y.toFixed(2))}`;
}

export function visibleBends(rows, segments) {
  const bends = new Map();
  if (!rows?.length) return bends;
  const pair = (a, b) => [cellKey(a), cellKey(b)].sort().join(":");
  const visible = new Set(Array.from(segments, ({ from, to }) => pair(from, to)));
  for (const { hex, from, to, controls } of rows) {
    if (!visible.has(pair(hex, from)) || !visible.has(pair(hex, to))) continue;
    const center = hexCenter(hex.x, hex.y);
    const [a, b, c, d] = controls.map(([x, y]) =>
      (center.x + x * .001).toFixed(3) + "," + (center.y + y * .001).toFixed(3));
    bends.set(cellKey(hex), `M${a}C${b} ${c} ${d}`);
  }
  return bends;
}
