// SPELLCHECK-01. Pure local engine; all offsets are native UTF-16 offsets.
const TOR_SPELL_MAX_TEXT = 50000;
const TOR_SPELL_MAX_MARKS = 1500;
const TOR_SPELL_MAX_PERSONAL = 512;
const TOR_SPELL_WORD = /^[А-Яа-яЁё]+(?:[-‑][А-Яа-яЁё]+)*$/u;

function torSpellWordKey(word) {
  return word.normalize("NFC").replace(/‑/g, "-").toLowerCase();
}

function torSpellPersonal(words) {
  const result = new Set();
  if (!Array.isArray(words)) return result;
  for (const word of words.slice(0, TOR_SPELL_MAX_PERSONAL)) {
    if (typeof word === "string" && word.length >= 2 && word.length <= 64 &&
        TOR_SPELL_WORD.test(word)) result.add(torSpellWordKey(word));
  }
  return result;
}

// Skip Markdown code, link destinations and raw URLs. Match whole Unicode
// letter runs so Latin/Greek words cannot be split into Russian ones.
function torSpellTokens(text) {
  const skip = /\x60\x60\x60[\s\S]*?(?:\x60\x60\x60|$)|~~~[\s\S]*?(?:~~~|$)|\x60[^\x60\n]*(?:\x60|$)|\]\([^\n)]*\)|(?:https?:\/\/|www\.)[^\s<>]+/giu;
  const excluded = Array.from(text.matchAll(skip), match =>
    [match.index, match.index + match[0].length]);
  const result = [];
  let range = 0;
  for (const match of text.matchAll(/[\p{L}\p{M}]+(?:[-‑][\p{L}\p{M}]+)*/gu)) {
    const start = match.index;
    const end = start + match[0].length;
    while (range < excluded.length && excluded[range][1] <= start) range++;
    if (range < excluded.length && excluded[range][0] < end) continue;
    if (match[0].length < 3 || match[0].length > 64 ||
        !TOR_SPELL_WORD.test(match[0])) continue;
    if (/[\d_]/u.test(text[start - 1] || "") ||
        /[\d_]/u.test(text[end] || "")) continue;
    result.push({ start, end, word: match[0] });
  }
  return result;
}

function createRussianSpellcheck(aff, dic) {
  const spell = torSpellRequire("lib/index.js")(aff, dic);
  const known = new Map();
  function correct(word) {
    const normalized = word.normalize("NFC").replace(/‑/g, "-");
    if (known.has(normalized)) return known.get(normalized);
    const valid = spell.correct(normalized) ||
      (normalized.includes("-") && normalized.split("-").every(part => spell.correct(part)));
    if (known.size >= 8192) known.clear();
    known.set(normalized, valid);
    return valid;
  }
  function check(text, personalWords = []) {
    if (typeof text !== "string" || text.length > TOR_SPELL_MAX_TEXT) {
      throw new RangeError("Invalid chapter length");
    }
    const personal = torSpellPersonal(personalWords);
    const errors = [];
    let total = 0;
    for (const token of torSpellTokens(text)) {
      if (personal.has(torSpellWordKey(token.word)) || correct(token.word)) continue;
      total++;
      if (errors.length < TOR_SPELL_MAX_MARKS) errors.push(token);
    }
    return { errors, total, truncated: total > errors.length };
  }
  function suggest(word) {
    if (typeof word !== "string" || word.length < 3 || word.length > 32 ||
        !TOR_SPELL_WORD.test(word) || correct(word)) return [];
    const result = [];
    for (const option of spell.suggest(word.replace(/‑/g, "-"))) {
      if (option !== word && option.length <= 64 && TOR_SPELL_WORD.test(option) &&
          correct(option) && !result.includes(option)) result.push(option);
      if (result.length === 5) break;
    }
    return result;
  }
  return { check, suggest };
}

// One worker per open chapter editor. No requests, persistence or prose logs.
// The UI must validate revision and exact offsets again before editing.
function attachRussianSpellcheckWorker(scope, engine) {
  scope.addEventListener("message", event => {
    const data = event.data;
    if (!data || !Number.isSafeInteger(data.revision) || data.revision < 0) return;
    try {
      if (data.kind === "check") {
        scope.postMessage({ kind: "checked", revision: data.revision,
          ...engine.check(data.text, data.personal) });
      } else if (data.kind === "suggest" && Number.isSafeInteger(data.request) &&
                 data.request >= 0) {
        scope.postMessage({ kind: "suggested", revision: data.revision,
          request: data.request, word: data.word, suggestions: engine.suggest(data.word) });
      }
    } catch {
      scope.postMessage({ kind: "rejected", revision: data.revision });
    }
  });
  scope.postMessage({ kind: "ready" });
}

function startRussianSpellcheckWorker(scope, aff, dic) {
  try {
    attachRussianSpellcheckWorker(scope, createRussianSpellcheck(aff, dic));
  } catch {
    scope.postMessage({ kind: "unavailable" });
  }
}
