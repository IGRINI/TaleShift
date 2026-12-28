export function applyArchitectDelta(segments, delta) {
  const sid = (typeof delta?.sid === "string" && delta.sid.trim()) || "arch";
  if (delta?.reset) {
    return segments.filter(segment => segment.sid !== sid || segment.role === "tool");
  }
  const text = String(delta?.text || "");
  if (!text) return segments;
  const role = delta.channel === "thinking" ? "think" : "assistant";
  const index = segments.findIndex(segment => segment.sid === sid && segment.role === role);
  if (index < 0) return [...segments, { role, sid, content: text }];
  const next = segments.slice();
  next[index] = { ...segments[index], content: segments[index].content + text };
  return next;
}
