// https://tc39.es/ecma402/#locales-currencies-tz
// Locales, options and what the formatters share. The host has the data (see `../../program/README.md`).
const HOST_DEFAULTS = 0, HOST_CANONICAL = 1, HOST_AVAILABLE = 2, HOST_NUMBERING = 3;

const answers = new Map();

/** What the host answers to a question about its data, which never changes. */
function ask(operation, request, value = "") {
  const key = `${operation} ${request} ${value}`;
  let answer = answers.get(key);
  if (answer === undefined) keep(answers, key, answer = __inkIntl(operation, request, value));
  return answer;
}

function keep(cache, key, value) {
  if (cache.size >= 256) cache.clear();
  cache.set(key, value);
  return value;
}

let device;

/** The device's locale and time zone, which its owner can change while the app runs. */
function defaults(fresh) {
  if (!device || fresh) {
    const text = __inkIntl(HOST_DEFAULTS, "", "");
    if (text !== device?.text) {
      const [locale, zone] = text.split("\n");
      device = { text, locale: available(locale) ?? "en-US", zone };
    }
  }
  return device;
}

/** What asks for a format: `fixed` always, and `current` only while the device's settings are the ones it was made for. */
const requests = (usesDevice, request) => ({ fixed: `\n\n${request}`, current: `${usesDevice ? defaults().text : "\n"}\n${request}` });

/** Formats a value the way a method such as `toLocaleString` does, which follows the device as it changes. */
function formatNow(operation, resolve, value) {
  const text = __inkIntl(operation, resolve(), value) ?? (defaults(true), __inkIntl(operation, resolve(), value));
  return checked(text);
}

function checked(text) {
  if (text === null) throw new Error("This device cannot format the value");
  return text;
}

const isDigits = text => every(text, code => code >= 48 && code < 58);
const isLetters = text => every(text, code => code >= 97 && code < 123);
const isWord = text => every(text, code => code >= 48 && code < 58 || code >= 97 && code < 123);

function every(text, test) {
  for (let at = 0; at < text.length; at++) if (!test(text.charCodeAt(at))) return false;
  return text.length > 0;
}

/** ASCII in lower case. `toLowerCase` also makes ASCII of other letters. */
function lower(text) {
  return every(text, code => code < 128) ? text.toLowerCase() : text;
}

// https://unicode.org/reports/tr35/#Unicode_locale_identifier
function isTag(words) {
  let at = 0;
  const has = (test, least, most = least) => at < words.length && words[at].length >= least && words[at].length <= most && test(words[at]);
  const language = () => {
    if (!has(isLetters, 2, 3) && !has(isLetters, 5, 8)) return false;
    at++;
    if (has(isLetters, 4)) at++;
    if (has(isLetters, 2) || has(isDigits, 3)) at++;
    const from = at;
    while (has(isWord, 5, 8) || has(isWord, 4) && isDigits(words[at][0])) if (words.indexOf(words[at], from) < at++) return false;
    return true;
  };
  const values = () => { const from = at; while (has(isWord, 3, 8)) at++; return at > from; };
  if (!language()) return false;
  const singletons = [];
  while (at < words.length) {
    const singleton = words[at];
    if (!has(isWord, 1) || singletons.includes(singleton)) return false;
    singletons.push(singleton);
    const from = ++at;
    if (singleton === "x") { while (has(isWord, 1, 8)) at++; return at > from && at === words.length; }
    if (singleton === "u") {
      values();
      while (has(isWord, 2) && isLetters(words[at][1])) { at++; values(); }
    } else if (singleton === "t") {
      if (has(isLetters, 2, 8) && !language()) return false;
      while (has(isWord, 2) && isLetters(words[at][0]) && isDigits(words[at][1])) { at++; if (!values()) return false; }
    } else while (has(isWord, 2, 8)) at++;
    if (at === from) return false;
  }
  return true;
}

function canonicalTag(tag) {
  const plain = lower(tag), canonical = isTag(plain.split("-")) ? ask(HOST_CANONICAL, plain) : null;
  if (canonical === null) throw new RangeError(`Incorrect locale information provided: ${tag}`);
  return canonical;
}

/** CanonicalizeLocaleList, which is also `Intl.getCanonicalLocales`. */
function getCanonicalLocales(locales) {
  if (locales === undefined) return [];
  if (typeof locales === "string") return [canonicalTag(locales)];
  if (locales === null) throw new TypeError("The list of locales is null");
  const list = Object(locales), length = Math.min(Math.trunc(Number(list.length)) || 0, Number.MAX_SAFE_INTEGER), tags = [];
  for (let index = 0; index < length; index++) {
    if (!(index in list)) continue;
    const locale = list[index];
    if (typeof locale !== "string" && (typeof locale !== "object" && typeof locale !== "function" || locale === null)) throw new TypeError("A locale must be a string");
    const tag = canonicalTag(`${locale}`);
    if (!tags.includes(tag)) tags[tags.length] = tag;
  }
  return tags;
}

/** The longest beginning of a tag that the host has data for. */
function available(tag) {
  while (ask(HOST_AVAILABLE, tag) === null) {
    let end = tag.lastIndexOf("-");
    if (end < 0) return undefined;
    if (tag[end - 2] === "-") end -= 2;
    tag = tag.slice(0, end);
  }
  return tag;
}

/** A tag without its `-u-` extension, and the words of that. */
function withoutExtension(tag) {
  const words = tag.split("-"), start = words.indexOf("u"), own = words.indexOf("x");
  if (start < 0 || own >= 0 && own < start) return { tag, extension: [] };
  let end = start + 1;
  while (end < words.length && words[end].length > 1) end++;
  return { tag: [...words.slice(0, start), ...words.slice(end)].join("-"), extension: words.slice(start + 1, end) };
}

/**
 * ResolveLocale. `keys` are those of the extension that matter, in order, `options` what the options say for each,
 * and `supported` gives the form of a value that the locale can have, if it can. An option of `null` leaves out what
 * the tag says.
 */
function resolveLocale(tags, keys, options, supported) {
  let base, extension = [];
  for (const each of tags) {
    const asked = withoutExtension(each);
    base = available(asked.tag);
    if (base !== undefined) { extension = asked.extension; break; }
  }
  base ??= defaults().locale;
  let shown = "";
  const values = keys.map((key, index) => {
    const at = extension.indexOf(key), option = options[index];
    let value;
    if (at >= 0) {
      let end = at + 1;
      while (end < extension.length && extension[end].length > 2) end++;
      value = supported(base, key, extension.slice(at + 1, end).join("-"));
    }
    if (option === null) return undefined;
    const chosen = option === undefined ? undefined : supported(base, key, lower(option));
    if (chosen !== undefined && chosen !== value) return chosen;
    if (value !== undefined) shown += `-${key}-${value}`;
    return value;
  });
  return { base, locale: shown ? `${base}-u${shown}` : base, values };
}

const numbering = (base, name) => ask(HOST_NUMBERING, base, name) ?? undefined;

/** How `resolveLocale` looks at a numbering system. */
const supportsNumbering = (base, key, name) => name ? numbering(base, name) : undefined;

/** The numbering system that a locale has unless another is asked for. */
const defaultNumbering = base => numbering(base, "") ?? "latn";

function supportedLocales(locales, options) {
  const tags = getCanonicalLocales(locales);
  matcher(objectOf(options));
  return tags.filter(tag => available(withoutExtension(tag).tag) !== undefined);
}

/** CoerceOptionsToObject */
function objectOf(options) {
  if (options === undefined) return Object.create(null);
  if (options === null) throw new TypeError("The options are null");
  return Object(options);
}

/** GetOptionsObject */
function strictObjectOf(options) {
  if (options !== undefined && (typeof options !== "object" && typeof options !== "function" || options === null)) throw new TypeError("The options must be an object");
  return options ?? Object.create(null);
}

const refuse = (name, value) => { throw new RangeError(`Value ${value} out of range for options property ${name}`); };

function choice(options, name, values, fallback) {
  const value = options[name];
  if (value === undefined) return fallback;
  const text = `${value}`;
  return values.includes(text) ? text : refuse(name, text);
}

function matcher(options) {
  choice(options, "localeMatcher", ["lookup", "best fit"], "best fit");
}

/** An option such as `calendar`, whose value has the form of one in a tag. */
function typeOption(options, name) {
  const value = options[name];
  if (value === undefined) return undefined;
  const text = `${value}`;
  return lower(text).split("-").every(word => word.length >= 3 && word.length <= 8 && isWord(word)) ? text : refuse(name, text);
}

function numberOption(options, name, least, most, fallback) {
  return numberBetween(options[name], name, least, most, fallback);
}

function numberBetween(value, name, least, most, fallback) {
  if (value === undefined) return fallback;
  const number = Number(value);
  return number >= least && number <= most ? Math.floor(number) : refuse(name, number);
}

/**
 * The parts of an answer: runs of a letter that `names` knows and a length, a line's end, and the text. The runs of
 * a range begin with which end they are from.
 */
function readParts(answer, nameOf, isRange) {
  const parts = [], end = checked(answer).indexOf("\n");
  for (let at = 0, from = end + 1; at < end;) {
    const source = isRange ? answer[at++] : "", letter = answer[at++];
    let length = 0;
    while (at < end && isDigits(answer[at])) length = length * 10 + Number(answer[at++]);
    const part = { type: nameOf(letter), value: answer.slice(from, from += length) };
    if (isRange) part.source = source === "<" ? "startRange" : source === ">" ? "endRange" : "shared";
    parts.push(part);
  }
  return parts;
}

const textOf = answer => checked(answer).slice(answer.indexOf("\n") + 1);
