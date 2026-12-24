// https://tc39.es/ecma402/#sec-createdatetimeformat
// What the options of a date's format ask for, as a pattern of ICU's.
const HOST_CALENDAR = 4, HOST_ZONE = 5, HOST_PATTERN = 6, HOST_DATE = 10;

/** Which parts a method needs one of, and adds where there are none. */
const DATE = 1, TIME = 2;

/** The parts, in the order that they are read, with a pattern's letter for each and how many of it a style is. */
const dateFields = [
  ["weekday", "E", { narrow: 5, short: 3, long: 4 }, DATE],
  ["era", "G", { narrow: 5, short: 1, long: 4 }, 0],
  ["year", "y", { "2-digit": 2, numeric: 1 }, DATE],
  ["month", "M", { "2-digit": 2, numeric: 1, narrow: 5, short: 3, long: 4 }, DATE],
  ["day", "d", { "2-digit": 2, numeric: 1 }, DATE],
  ["dayPeriod", "B", { narrow: 5, short: 1, long: 4 }, TIME],
  ["hour", "h", { "2-digit": 2, numeric: 1 }, TIME],
  ["minute", "m", { "2-digit": 2, numeric: 1 }, TIME],
  ["second", "s", { "2-digit": 2, numeric: 1 }, TIME],
  ["fractionalSecondDigits", "S", undefined, TIME],
  ["timeZoneName", "z", { short: "z", long: "zzzz", shortOffset: "O", longOffset: "OOOO", shortGeneric: "v", longGeneric: "vvvv" }, 0],
];
const dateStyles = ["full", "long", "medium", "short"];
const hourLetters = { h11: "K", h12: "h", h23: "H", h24: "k" };
const calendars = ["buddhist", "chinese", "coptic", "dangi", "ethioaa", "ethiopic", "gregory", "hebrew", "indian", "islamic-civil", "islamic-tbla", "islamic-umalqura", "iso8601", "japanese", "persian", "roc"];
const calendarNames = { gregorian: "gregory", "ethiopic-amete-alem": "ethioaa", islamicc: "islamic-civil", islamic: "islamic-tbla" };

function supportsDates(base, key, value) {
  if (key === "nu") return supportsNumbering(base, key, value);
  if (key === "hc") return Object.hasOwn(hourLetters, value) ? value : undefined;
  const name = Object.hasOwn(calendarNames, value) ? calendarNames[value] : value;
  return calendars.includes(name) ? name : undefined;
}

/** A pattern as runs of one letter, and the characters between them. */
function pieces(pattern) {
  const all = [];
  let isQuoted = false;
  for (let at = 0; at < pattern.length;) {
    const letter = pattern[at], isLetter = !isQuoted && isName(letter, 1, 1);
    let end = at + 1;
    if (letter === "'") isQuoted = !isQuoted;
    else if (isLetter) while (pattern[end] === letter) end++;
    all.push({ letter: isLetter ? letter : "", text: pattern.slice(at, end) });
    at = end;
  }
  return all;
}

const isHour = letter => letter !== "" && "hHkK".includes(letter);
const cycleOf = pattern => { const hour = pieces(pattern).find(({ letter }) => isHour(letter)); return hour && Object.keys(hourLetters).find(cycle => hourLetters[cycle] === hour.letter); };
const withHours = (pattern, cycle) => pieces(pattern).map(({ letter, text }) => isHour(letter) ? hourLetters[cycle].repeat(text.length) : text).join("");
const isShort = cycle => cycle === "h11" || cycle === "h12";

/** What a pattern shows, for ICU to choose another by. */
function skeletonOf(pattern) {
  return pieces(pattern).map(({ letter, text }) => letter === "a" ? "" : letter === "L" ? "M".repeat(text.length) : letter === "c" ? "E".repeat(text.length) : letter ? text : "").join("");
}

const isTwo = (text, most) => consists(text, 2, 2, false, true) && Number(text) < most;

/** A time zone as an app sees it, and what ICU calls it. */
function resolveZone(zone) {
  const sign = zone[0];
  if (sign === "+" || sign === "-") {
    const hours = zone.slice(1, 3), rest = zone.slice(3), minutes = rest[0] === ":" ? rest.slice(1) : rest;
    if (isTwo(hours, 24) && (rest === "" || isTwo(minutes, 60))) {
      const shown = `${hours}:${minutes || "00"}`, id = (shown === "00:00" ? "+" : sign) + shown;
      return { id, host: `GMT${id}` };
    }
  } else {
    const id = ask(HOST_ZONE, zone);
    // ICU also has short names which are not those of zones, such as `PST`.
    if (id && (id.length !== 3 || " CET EET EST GMT HST MET MST PRC ROC ROK UCT UTC WET ".includes(` ${id} `)) && !id.startsWith("SystemV/")) {
      return { id, host: id };
    }
  }
  return undefined;
}

/** Newer locale data has a narrow space before `PM`. Programs read such text back, so every browser gives them the usual one. */
const usualSpaces = text => text.split("\u202f").join(" ");

const dateFormats = new Map();

/** CreateDateTimeFormat. A method needs one of the parts `required`, and adds `added` where there are none. */
function resolveDates(locales, given, required, added) {
  const tags = getCanonicalLocales(locales), first = `${required}${added} ${tags.join()} ${tags.length ? "" : defaults().text}`;
  // Most calls have no options to read.
  const plain = given === undefined ? dateFormats.get(first) : undefined;
  if (plain && plain.device === (plain.device && defaults())) return plain;
  const options = objectOf(given);
  matcher(options);
  const calendar = typeOption(options, "calendar"), system = typeOption(options, "numberingSystem");
  let hour12 = options.hour12;
  if (hour12 !== undefined) hour12 = !!hour12;
  const hourCycle = choice(options, "hourCycle", Object.keys(hourLetters));
  let zone = options.timeZone;
  const usesDevice = !tags.length || zone === undefined;
  if (zone === undefined) zone = resolveZone(defaults().zone) ?? { id: "UTC", host: "UTC" };
  else {
    const name = `${zone}`;
    zone = resolveZone(name);
    if (!zone) throw new RangeError(`Invalid time zone specified: ${name}`);
  }
  const chosen = Object.create(null);
  let shown = 0, isExplicit = false;
  for (const [name, , styles, part] of dateFields) {
    const value = styles ? choice(options, name, Object.keys(styles)) : numberOption(options, name, 1, 3);
    chosen[name] = value;
    if (value !== undefined) { shown |= part; isExplicit = true; }
  }
  choice(options, "formatMatcher", ["basic", "best fit"]);
  const dateStyle = choice(options, "dateStyle", dateStyles), timeStyle = choice(options, "timeStyle", dateStyles);
  const isStyled = dateStyle !== undefined || timeStyle !== undefined;
  if (isStyled) {
    if (isExplicit) throw new TypeError(`Can't set option ${dateFields.find(([name]) => chosen[name] !== undefined)[0]} when ${dateStyle === undefined ? "timeStyle" : "dateStyle"} is used`);
    if (required === DATE && timeStyle !== undefined) throw new TypeError("Invalid option : timeStyle");
    if (required === TIME && dateStyle !== undefined) throw new TypeError("Invalid option : dateStyle");
  } else if (!(shown & required)) {
    if (added & DATE) chosen.year = chosen.month = chosen.day = "numeric";
    if (added & TIME) chosen.hour = chosen.minute = chosen.second = "numeric";
  }

  const key = given === undefined ? first : [first, calendar, system, hour12, hourCycle, zone.id, dateStyle, timeStyle, ...dateFields.map(([name]) => chosen[name])].join("|");
  const found = dateFormats.get(key);
  if (found && !found.device === !usesDevice && (!usesDevice || found.device === defaults())) return found;

  if (!tags.length && hour12 === undefined && hourCycle === undefined) {
    const clock = splitTag(defaults().text.split("\n")[0])[1].hc;
    if (clock) hour12 = isShort(clock);
  }
  const { base, locale, values } = resolveLocale(tags, ["ca", "hc", "nu"], [calendar, hour12 === undefined ? hourCycle : null, system], supportsDates);
  const own = values[0] ?? supportsDates(base, "ca", ask(HOST_CALENDAR, base) ?? "") ?? "gregory", digits = values[2] ?? defaultNumbering(base);
  const host = `${base}-u-ca-${own}-nu-${digits}`, patternOf = wanted => usualSpaces(checked(ask(HOST_PATTERN, host, wanted)));
  const asked = () => hour12 === undefined ? values[1] : hour12 ? cycleOf(patternOf("h")) : "h23";
  let pattern, cycle;
  if (isStyled) {
    const style = name => name === undefined ? "-" : String(dateStyles.indexOf(name));
    pattern = patternOf(style(dateStyle) + style(timeStyle));
    if (timeStyle !== undefined) {
      const usual = cycleOf(pattern);
      cycle = asked() ?? usual;
      if (isShort(cycle) !== isShort(usual)) {
        const time = patternOf(`-${style(timeStyle)}`);
        const other = patternOf(pieces(skeletonOf(time)).map(({ letter, text }) => isHour(letter) ? isShort(cycle) ? "h" : "H" : text).join(""));
        pattern = pattern.split(time).join(other);
      }
      pattern = withHours(pattern, cycle);
    }
  } else {
    if (chosen.hour !== undefined) cycle = asked() ?? cycleOf(patternOf("j"));
    pattern = patternOf(dateFields.map(([name, letter, styles]) => {
      const value = chosen[name];
      if (value === undefined || name === "dayPeriod" && cycle && !isShort(cycle)) return "";
      if (name === "timeZoneName") return styles[value];
      return (name === "hour" && !isShort(cycle) ? "H" : letter).repeat(styles ? styles[value] : value);
    }).join(""));
    if (cycle) pattern = withHours(pattern, cycle);
  }
  return keep(dateFormats, key, {
    locale, calendar: own, digits, zone: zone.id, cycle, pattern, era: chosen.era, dateStyle, timeStyle,
    device: usesDevice ? defaults() : undefined,
    ...requests(usesDevice, `${host}\n${zone.host}\n${pattern}`),
  });
}

/** `Date.prototype.toLocaleString` and its like, which show the parts `shown`. */
function dateToLocale(shown, time, locales, options) {
  return formatNow(HOST_DATE, () => resolveDates(locales, options, shown, shown).current, String(time));
}

__inkSetLocale(0, dateToLocale);
