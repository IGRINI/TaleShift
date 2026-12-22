export function chapterBudget(context, modelWindow) {
  const gm = context?.gm || {};
  const limits = [gm.limit, modelWindow].map(Number).filter(n => n > 0);
  const limit = limits.length ? Math.min(...limits) : 0;
  const active = gm.request ?? gm.active ?? context?.current ?? 0;
  const untilCheck = gm.chapter_pending ? 0 : Math.max(0, Math.ceil(limit * 0.75) - active);
  return { active, limit, untilCheck };
}
