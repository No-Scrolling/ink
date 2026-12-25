// What the formatters share. The host has the data (see `../../program/README.md`).
const HOST_DEFAULTS = 0, HOST_NUMBERING = 3;

const answers = new Map();

/** What the host answers to a question about its data, which never changes. */
function ask(operation, request, value = "") {
  const key = `${operation} ${request} ${value}`;
  let answer = answers.get(key);
  if (answer === undefined) keep(answers, key, answer = __inkIntl(operation, request, value));
  return answer;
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

/**
 * ResolveLocale. `keys` are those of the extension that matter, in order, `options` what the options say for each,
 * and `supported` gives the form of a value that the locale can have, if it can. An option of `null` leaves out what
 * the tag says.
 */
function resolveLocale(tags, keys, options, supported) {
  let base, asked = { __proto__: null };
  for (const each of tags) {
    const [tag, keywords] = splitTag(each);
    base = available(tag);
    if (base !== undefined) { asked = keywords; break; }
  }
  base ??= defaults().locale;
  let shown = "";
  const values = keys.map((key, index) => {
    const option = options[index];
    const value = key in asked ? supported(base, key, asked[key]) : undefined;
    if (option === null) return undefined;
    const chosen = option === undefined ? undefined : supported(base, key, option.toLowerCase());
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

/** GetOptionsObject */
function strictObjectOf(options) {
  if (options !== undefined && (typeof options !== "object" && typeof options !== "function" || options === null)) throw new TypeError("The options must be an object");
  return options ?? Object.create(null);
}

/** An option such as `calendar`, whose value has the form of one in a tag. */
function typeOption(options, name) {
  const value = options[name];
  if (value === undefined) return undefined;
  const text = `${value}`;
  return text.split("-").every(word => isWord(word, 3, 8)) ? text : refuse(name, text);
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
    while (at < end && isDigit(answer[at])) length = length * 10 + Number(answer[at++]);
    const part = { type: nameOf(letter), value: answer.slice(from, from += length) };
    if (isRange) part.source = source === "<" ? "startRange" : source === ">" ? "endRange" : "shared";
    parts.push(part);
  }
  return parts;
}

const textOf = answer => checked(answer).slice(answer.indexOf("\n") + 1);
