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

const emotions = [
  ["angry", /сердито|злобно|яростно|в ярости|angrily|furiously/u],
  ["afraid", /испуганно|со страхом|дрожащим голосом|fearfully|in fear|voice trembles/u],
  ["happy", /радостно|весело|с восторгом|happily|cheerfully/u],
  ["sad", /грустно|печально|со слезами|sadly|mournfully/u],
  ["calm", /спокойно|умиротворенно|calmly|serenely/u],
  ["surprised", /удивленно|с удивлением|in surprise|in astonishment/u],
].map(([cue, pattern]) => [cue, new RegExp(`(?:^|[^\\p{L}])(?:${pattern.source})(?!\\p{L})`, "u")]);

function directionAfter(action) {
  const text = action.toLowerCase().replaceAll("ё", "е");
  if (/(?:^|\s)(?:не|без|перестает|not|never|without|stops?)(?:\s|$)/u.test(text)) return {};
  const cues = directions.filter(([, pattern]) => pattern.test(text)).map(([cue]) => cue);
  const emotion = emotions.find(([, pattern]) => pattern.test(text))?.[0];
  return { cues, emotion };
}

export function omniVoiceParts(segments) {
  return segments.flatMap(({ text, body }, index) => {
    const previous = segments[index - 1];
    const { cues = [], emotion } = body.role === "npc" && previous?.body.role === "gm"
      ? directionAfter(previous.text) : {};
    const sustained = cues.find(cue => ["whisper", "hurried", "slow"].includes(cue));
    const reaction = cues.find(cue => !["whisper", "hurried", "slow"].includes(cue));
    let start = 0;
    const parts = [];
    for (const end of sentenceEnds(text)) {
      const sentence = text.slice(start, end).trim();
      start = end;
      if (!sentence) continue;
      const delivery = sustained || (!parts.length && reaction);
      const style = emotion ? { emotion } : {};
      if (sustained && reaction && !parts.length) {
        style.reaction = { surprise: "surprise-ah", grumble: "dissatisfaction-hnn" }[reaction] || reaction;
      }
      const directed = { ...body };
      if (delivery) directed.delivery = delivery;
      if (Object.keys(style).length) directed.style = style;
      parts.push({
        text: sentence, body: directed,
        segmentIndex: index, end,
      });
    }
    return parts;
  });
}
