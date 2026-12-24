// `Intl.Collator`, and `localeCompare` with a locale or options. https://tc39.es/ecma402/#collator-objects

/** The canonical form of a language tag. */
function canonicalTag(tag) {
  const known = isLanguageTag(tag.split("-")) ? __inkLocale(0, tag) : null;
  if (known === null) throw new RangeError(`Invalid language tag: ${tag}`);
  return known;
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

/** https://tc39.es/ecma402/#sec-canonicalizelocalelist */
function canonicalTags(locales) {
  if (locales === undefined) return [];
  if (typeof locales === "string") return [canonicalTag(locales)];
  if (locales === null) throw new TypeError("Locales cannot be null");
  const list = Object(locales), tags = [], length = Math.min(Math.max(Math.trunc(Number(list.length)) || 0, 0), Number.MAX_SAFE_INTEGER);
  for (let index = 0; index < length; index++) if (index in list) {
    const locale = list[index];
    if (typeof locale !== "string" && (typeof locale !== "object" && typeof locale !== "function" || locale === null)) throw new TypeError("A locale must be a string or an object");
    const tag = canonicalTag(`${locale}`);
    if (!tags.includes(tag)) tags.push(tag);
  }
  return tags;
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

/** How each locale orders text, or null for one that ICU does not have. */
const orders = { __proto__: null };
const orderOf = locale => orders[locale] ??= __inkLocale(1, locale)?.split(" ") ?? null;

/** The longest beginning of a tag that names a locale which ICU has. */
function bestAvailable(tag) {
  for (;;) {
    if (orderOf(tag)) return tag;
    const end = tag.lastIndexOf("-");
    if (end < 0) return;
    tag = tag.slice(0, end > 2 && tag[end - 2] === "-" ? end - 2 : end);
  }
}

// Written out, `search` would link the method of strings, and with it regular expressions.
const words = "sort,search", usages = words.split(","), [, search] = usages;
const matchers = ["lookup", "best fit"], cases = ["upper", "lower", "false"], flags = ["true", "false"];
const levels = { base: "level1", accent: "level2", case: "level1-kc", variant: "level3" };

function optionsOf(options) {
  if (options === undefined) return { __proto__: null };
  if (options === null) throw new TypeError("Options cannot be null");
  return Object(options);
}
function choice(options, name, allowed, missing) {
  const value = options[name];
  if (value === undefined) return missing;
  const text = `${value}`;
  if (!allowed.includes(text)) throw new RangeError(`Invalid ${name}: ${text}`);
  return text;
}
function flag(options, name) {
  const value = options[name];
  return value === undefined ? undefined : Boolean(value);
}

// A sort asks for the same collator each time that it compares.
let last;

/** The number of a collator for the host, and what `resolvedOptions` says of it. */
function resolve(locales, options) {
  const same = last !== undefined && typeof locales !== "object" && locales === last.locales;
  const requested = same ? last.requested : canonicalTags(locales);
  options = optionsOf(options);
  const usage = choice(options, "usage", usages, "sort");
  choice(options, "localeMatcher", matchers);
  let collation = options.collation;
  if (collation !== undefined) {
    collation = `${collation}`;
    if (!collation.split("-").every(part => isWord(part, 3, 8))) throw new RangeError(`Invalid collation: ${collation}`);
  }
  const numeric = flag(options, "numeric"), caseFirst = choice(options, "caseFirst", cases);
  const sensitivity = choice(options, "sensitivity", Object.keys(levels), "variant"), ignorePunctuation = flag(options, "ignorePunctuation");
  if (same && usage === last.usage && collation === last.collation && numeric === last.numeric && caseFirst === last.caseFirst && sensitivity === last.sensitivity && ignorePunctuation === last.ignorePunctuation) return last.collator;
  const collator = open(requested, usage, collation, numeric, caseFirst, sensitivity, ignorePunctuation);
  last = { locales, requested, usage, collation, numeric, caseFirst, sensitivity, ignorePunctuation, collator };
  return collator;
}

function open(requested, usage, collation, numeric, caseFirst, sensitivity, ignorePunctuation) {
  let locale, asked = {};
  for (const tag of requested) {
    const [base, keywords] = splitTag(tag);
    locale = bestAvailable(base);
    if (locale !== undefined) { asked = keywords; break; }
  }
  locale ??= bestAvailable(__inkLocale(0, "")) ?? "en-US";
  const [firstCase, punctuation, ...others] = orderOf(locale);
  let extension = "";
  /** What the option says or else the tag, if the locale can do it. */
  const settle = (key, option, allowed, initial) => {
    let value = initial;
    const wanted = asked[key] === "" ? "true" : asked[key], shown = allowed.includes(wanted);
    if (shown) value = wanted;
    if (option !== undefined && option !== value && allowed.includes(option)) return option;
    if (shown) extension += value === "true" ? `-${key}` : `-${key}-${value}`;
    return value;
  };
  const order = settle("co", collation?.toLowerCase(), usage === search ? [] : others.filter(name => name !== "standard" && name !== search), "default");
  const first = settle("kf", caseFirst, cases, firstCase), digits = settle("kn", numeric?.toString(), flags, "false");
  ignorePunctuation ??= punctuation === "true";
  const kind = usage === search ? "-co-search" : order === "default" ? "" : `-co-${order}`;
  return {
    number: __inkCollator(`${locale}-u${kind}-ka-${ignorePunctuation ? "shifted" : "noignore"}-kf-${first}-kk-kn-${digits}-ks-${levels[sensitivity]}`),
    locale: extension ? `${locale}-u${extension}` : locale,
    usage, sensitivity, ignorePunctuation, collation: order, numeric: digits === "true", caseFirst: first,
  };
}

class Resolved {
  #collator;
  #compare;
  constructor(locales, options) { this.#collator = resolve(locales, options); }
  static compareOf(object) {
    const { number } = object.#collator;
    return object.#compare ??= (x, y) => __inkCompare(number, x, y);
  }
  static optionsOf(object) {
    const { locale, usage, sensitivity, ignorePunctuation, collation, numeric, caseFirst } = object.#collator;
    return { locale, usage, sensitivity, ignorePunctuation, collation, numeric, caseFirst };
  }
}

// A class cannot be called without `new`, as this can.
function Collator(locales = undefined, options = undefined) {
  return Reflect.construct(Resolved, [locales, options], new.target ?? Collator);
}
const members = {
  get compare() { return Resolved.compareOf(this); },
  resolvedOptions() { return Resolved.optionsOf(this); },
  supportedLocalesOf(locales, options = undefined) {
    const requested = canonicalTags(locales);
    choice(optionsOf(options), "localeMatcher", matchers);
    return requested.filter(tag => bestAvailable(splitTag(tag)[0]) !== undefined);
  },
};
const define = (object, name, descriptor) => Object.defineProperty(object, name, { ...descriptor, configurable: true, enumerable: false });
define(Collator.prototype, "compare", Object.getOwnPropertyDescriptor(members, "compare"));
define(Collator.prototype, "resolvedOptions", { value: members.resolvedOptions, writable: true });
define(Collator.prototype, Symbol.toStringTag, { value: "Intl.Collator" });
define(Collator, "supportedLocalesOf", { value: members.supportedLocalesOf, writable: true });
// `link.ts` can give the function another name.
define(Collator, "name", { value: "Collator" });
Object.defineProperty(Collator, "prototype", { writable: false });

__inkSetCompare((a, b, locales, options) => __inkCompare(resolve(locales, options).number, a, b));
