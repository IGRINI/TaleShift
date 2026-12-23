export function contextThresholds(selected, modelWindow) {
  const limits = [selected, modelWindow].map(Number).filter(n => n > 0);
  const limit = limits.length ? Math.min(...limits) : 0;
  return { limit, check: Math.ceil(limit * 0.75), compact: Math.ceil(limit * 0.9) };
}

export function chapterBudget(context, modelWindow) {
  const gm = context?.gm || {};
  const { limit, check, compact } = contextThresholds(gm.limit, modelWindow);
  const active = gm.request ?? gm.active ?? context?.current ?? 0;
  const untilCheck = gm.chapter_pending ? 0 : Math.max(0, check - active);
  return { active, limit, check, compact, untilCheck };
}
