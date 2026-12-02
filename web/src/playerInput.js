const quotes = { '"': '"', "«": "»", "“": "”", "„": "“" };
const closers = new Set(["]", ...Object.values(quotes)]);

function scan(text, end, emit) {
  let start = 0;
  let quote = "";
  let brackets = 0;

  function finish(at) {
    if (emit && at > start) {
      const kind = brackets ? "aside" : quote ? "speech" : "action";
      emit({ kind, start, text: text.slice(start, at) });
    }
    start = at;
  }

  for (let i = 0; i < end; i++) {
    const ch = text[i];
    if (ch === "[") {
      if (!brackets) finish(i);
      brackets++;
    } else if (brackets) {
      if (ch === "]") {
        if (brackets === 1) finish(i + 1);
        brackets--;
      }
    } else if (quote) {
      if (ch === quote) {
        finish(i + 1);
        quote = "";
      }
    } else if (quotes[ch]) {
      finish(i);
      quote = quotes[ch];
    }
  }
  finish(end);
  return { quote, brackets };
}

export function playerInputSpans(text) {
  const spans = [];
  scan(text, text.length, (span) => spans.push(span));
  return spans;
}

function closingFor(ch) {
  return ch === "[" ? "]" : quotes[ch];
}

export function playerInputEdit(text, start, end, inputType, data) {
  if (inputType === "deleteContentBackward") {
    if (start !== end || !start || !text[start] || closingFor(text[start - 1]) !== text[start]) return null;
    const { quote, brackets } = scan(text, start - 1);
    if (!brackets && quote === text[start - 1]) return null;
    return { from: start - 1, to: start + 1, insert: "", anchor: start - 1, focus: start - 1 };
  }
  if (inputType !== "insertText" || !data || data.length !== 1) return null;
  const close = closingFor(data);
  if (!close && !closers.has(data)) return null;

  if (start === end) {
    const { quote, brackets } = scan(text, start);
    const closesSpeech = !brackets && data === quote;
    if (text[start] === data && (closesSpeech || !close || (brackets && closers.has(data)))) {
      return { from: start, to: start, insert: "", anchor: start + 1, focus: start + 1 };
    }
    if (closesSpeech) return null;
  }
  if (!close) return null;
  return { from: start, to: end, insert: data + text.slice(start, end) + close, anchor: start + 1, focus: end + 1 };
}
