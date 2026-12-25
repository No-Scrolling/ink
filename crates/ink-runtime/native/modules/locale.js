// https://tc39.es/ecma402/#locales-currencies-tz
// Locales and options, as sorting and formatting both take them.

function keep(cache, key, value) {
  if (cache.size >= 256) cache.clear();
  cache.set(key, value);
  return value;
}

const tagForms = new Map(), knownTags = new Map();

/** The canonical form of a language tag. */
function canonicalTag(tag) {
  const known = tagForms.get(tag) ?? (isLanguageTag(tag.split("-")) ? __inkLocale(0, tag) : null);
  if (known === null) throw new RangeError(`Incorrect locale information provided: ${tag}`);
  return keep(tagForms, tag, known);
}

/** Whether text has from `least` to `most` characters, each an ASCII letter or digit as `letters` and `digits` allow. */
function consists(text, least, most, letters, digits) {
  if (text === undefined || text.length < least || text.length > most) return false;
  for (let at = 0; at < text.length; at++) {
    const code = text.charCodeAt(at);
    if (code >= 48 && code <= 57 ? !digits : !letters || (code | 32) < 97 || (code | 32) > 122) return false;
  }
  return true;
}
const isWord = (text, least, most) => consists(text, least, most, true, true);
const isName = (text, least, most) => consists(text, least, most, true, false);
const isDigit = text => consists(text, 1, 1, false, true);

/** https://unicode.org/reports/tr35/#Unicode_locale_identifier, without the same variant or extension twice. */
function isLanguageTag(parts) {
  let at = 0;
  const once = seen => {
    const part = parts[at++].toLowerCase();
    return !seen.includes(part) && seen.push(part) > 0;
  };
  const words = least => {
    const start = at;
    while (isWord(parts[at], least, 8)) at++;
    return at > start;
  };
  const language = () => {
    if (!isName(parts[at], 2, 3) && !isName(parts[at], 5, 8)) return false;
    if (isName(parts[++at], 4, 4)) at++;
    if (isName(parts[at], 2, 2) || consists(parts[at], 3, 3, false, true)) at++;
    const variants = [];
    while (isWord(parts[at], 5, 8) || isWord(parts[at], 4, 4) && isDigit(parts[at][0])) if (!once(variants)) return false;
    return true;
  };
  if (!language()) return false;
  const extensions = [];
  while (isWord(parts[at], 1, 1) && parts[at].toLowerCase() !== "x") {
    const kind = parts[at].toLowerCase();
    if (!once(extensions)) return false;
    const start = at;
    if (kind === "u") {
      words(3);
      while (isWord(parts[at], 2, 2) && !isDigit(parts[at][1])) { at++; words(3); }
    } else if (kind === "t") {
      if (isName(parts[at], 2, 8) && !language()) return false;
      while (isWord(parts[at], 2, 2) && !isDigit(parts[at][0]) && isDigit(parts[at][1])) { at++; if (!words(3)) return false; }
    } else words(2);
    if (at === start) return false;
  }
  if (parts[at]?.toLowerCase() === "x") { at++; if (!words(1)) return false; }
  return at === parts.length;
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

/** Whether the host has data for exactly this tag. */
const isKnown = tag => knownTags.get(tag) ?? keep(knownTags, tag, __inkLocale(1, tag) !== null);

/** The longest beginning of a tag that the host has data for. */
function available(tag) {
  while (!isKnown(tag)) {
    let end = tag.lastIndexOf("-");
    if (end < 0) return undefined;
    if (tag[end - 2] === "-") end -= 2;
    tag = tag.slice(0, end);
  }
  return tag;
}

/** A tag without its Unicode extension, and the keywords of that. */
function splitTag(tag) {
  const parts = tag.split("-"), start = parts.indexOf("u"), own = parts.indexOf("x"), keywords = { __proto__: null };
  if (start < 0 || own >= 0 && own < start) return [tag, keywords];
  let end = start + 1, key;
  for (; end < parts.length && parts[end].length > 1; end++) {
    const part = parts[end];
    if (part.length === 2) keywords[key = part] = "";
    else if (key !== undefined) keywords[key] += keywords[key] ? `-${part}` : part;
  }
  return [[...parts.slice(0, start), ...parts.slice(end)].join("-"), keywords];
}

function supportedLocales(locales, options) {
  const tags = getCanonicalLocales(locales);
  matcher(objectOf(options));
  return tags.filter(tag => available(splitTag(tag)[0]) !== undefined);
}

/** CoerceOptionsToObject */
function objectOf(options) {
  if (options === undefined) return Object.create(null);
  if (options === null) throw new TypeError("The options are null");
  return Object(options);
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
