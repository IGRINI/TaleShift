const segmenter = typeof Intl.Segmenter === "function"
  ? new Intl.Segmenter("ru", { granularity: "sentence" }) : null;

const protectedMarkup = /\[\[[^\]\n]+\]\]|!?\[[^\]\n]*\]\([^)\n]+\)|\*\*[^\n]+?\*\*|__[^\n]+?__|~~[^\n]+?~~|\*[^*\n]+\*|_[^_\n]+_|`[^`\n]+`/g;
const abbreviation = /(^|[^\p{L}])(?:(?!Я|I)\p{Lu}|Mr|Mrs|Ms|Dr|Prof|St|Sr|Jr|vs|e\.g|i\.e|ул|стр|рис|им|г|д|т|п|пр|пер|см|руб|тов)\.(?=\s)/gu;

function sentenceEnds(text) {
  const masked = text.replace(protectedMarkup, value => {
    const punctuation = /([.?!…])(?:\*+|_+|~~)$/.exec(value);
    return punctuation ? "X".repeat(value.length - 1) + punctuation[1] : "X".repeat(value.length);
  })
    .replace(abbreviation, value => value.slice(0, -1) + "·")
    .replaceAll("…", ".");
  if (segmenter) {
    return Array.from(segmenter.segment(masked), ({ index, segment }) => index + segment.length);
  }
  return [...masked.matchAll(/[.?!。？！]+[»”"')\]]*\s+|\n+/gu)]
    .map(match => match.index + match[0].length).concat(text.length);
}

const directions = [
  ["whisper", /шепчет|прошепта(?:л[аи]?|в)|шепотом|whispers|whispered|in a whisper/u],
  ["hurried", /тараторит|выпаливает|выпалил[аи]?|торопливо говорит|speaks quickly|blurts?/u],
  ["slow", /говорит медленно|медленно говорит|растягивает слова|speaks slowly|drawls?/u],
  ["sigh", /вздыхает|вздохну(?:л[аи]?|в)|sighs|sighed/u],
  ["laughter", /смеется|рассмеял(?:ся|ась|ись)|хохочет|хихикает|laughs|laughed|chuckles|chuckled/u],
  ["surprise", /ахает|ахнул[аи]?|удивленно восклицает|gasps? in surprise/u],
  ["grumble", /недовольно (?:хмыкает|ворчит)|grumbles?|grumbled/u],
].map(([cue, pattern]) => [cue, new RegExp(`(?:^|[^\\p{L}])(?:${pattern.source})(?!\\p{L})`, "u")]);

function deliveryAfter(action) {
  const text = action.toLowerCase().replaceAll("ё", "е");
  if (/(?:^|\s)(?:не|без|перестает|not|never|without|stops?)(?:\s|$)/u.test(text)) return null;
  return directions.find(([, pattern]) => pattern.test(text))?.[0];
}

export function omniVoiceParts(segments) {
  return segments.flatMap(({ text, body }, index) => {
    const previous = segments[index - 1];
    const cue = body.role === "npc" && previous?.body.role === "gm" && deliveryAfter(previous.text);
    const sustained = ["whisper", "hurried", "slow"].includes(cue);
    let start = 0;
    const parts = [];
    for (const end of sentenceEnds(text)) {
      const sentence = text.slice(start, end).trim();
      start = end;
      if (!sentence) continue;
      const delivery = cue && (!parts.length || sustained) ? cue : null;
      parts.push({
        text: sentence, body: delivery ? { ...body, delivery } : body,
        segmentIndex: index, end,
      });
    }
    return parts;
  });
}
