function isLocation(item) {
  return item.type === "scene_update" && (item.title || item.scene_id);
}

export function tabletTimeline(messages, toolCalls) {
  const latest = messages.findLastIndex(isLocation);
  if (latest < 0) return messages;
  const rows = [];
  for (const [index, item] of messages.entries()) {
    if (index >= latest || !isLocation(item)) {
      rows.push(item);
      continue;
    }
    const before = rows.at(-1);
    const time = !toolCalls && before?.name === "advance_time" &&
      (before.type === "tool" ? before.result : before.type === "tool_result" && before.payload);
    const arrival = time?.current?.time_of_day && !time.error ? time : null;
    if (arrival) rows.pop();
    rows.push({ ...item, previousScene: true, arrival });
  }
  return rows;
}
