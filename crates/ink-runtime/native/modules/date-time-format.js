// https://tc39.es/ecma402/#datetimeformat-objects
const HOST_DATE_PARTS = 11, HOST_DATE_RANGE = 12;

const datePartNames = {
  G: "era", y: "year", Y: "year", u: "year", r: "relatedYear", U: "yearName", M: "month", L: "month", d: "day", E: "weekday", e: "weekday", c: "weekday",
  a: "dayPeriod", b: "dayPeriod", B: "dayPeriod", h: "hour", H: "hour", k: "hour", K: "hour", m: "minute", s: "second", S: "fractionalSecond",
  z: "timeZoneName", Z: "timeZoneName", O: "timeZoneName", v: "timeZoneName", V: "timeZoneName", X: "timeZoneName", x: "timeZoneName", l: "literal",
};
const datePartName = letter => datePartNames[letter] ?? "unknown";

const DateTimeFormat = callable(class {
  #format;
  #bound;

  constructor(locales, options) {
    defaults(true);
    this.#format = resolveDates(locales, options, DATE | TIME, DATE);
  }

  get format() {
    const format = this.#format;
    return this.#bound ??= date => checked(__inkIntl(HOST_DATE, format.fixed, timeOf(date)));
  }

  formatToParts(date) {
    const { fixed } = this.#format;
    return readParts(__inkIntl(HOST_DATE_PARTS, fixed, timeOf(date)), datePartName, false);
  }

  formatRange(start, end) {
    const format = this.#format, range = dateRange(format, start, end);
    return range === null ? this.format(start) : textOf(range);
  }

  formatRangeToParts(start, end) {
    const format = this.#format, range = dateRange(format, start, end);
    if (range !== null) return readParts(range, datePartName, true);
    return this.formatToParts(start).map(part => ({ ...part, source: "shared" }));
  }

  resolvedOptions() {
    const { locale, calendar, digits, zone, cycle, pattern, era, dateStyle, timeStyle } = this.#format;
    // Without a prototype, whose setters the app may have added.
    const options = Object.assign(Object.create(null), { locale, calendar, numberingSystem: digits, timeZone: zone });
    if (cycle) { options.hourCycle = cycle; options.hour12 = isShort(cycle); }
    if (dateStyle === undefined && timeStyle === undefined) {
      const all = pieces(pattern);
      for (const [name, , styles] of dateFields) {
        const piece = all.find(({ letter }) => letter !== "" && letter !== "a" && datePartName(letter) === (styles ? name : "fractionalSecond"));
        if (!piece) continue;
        const { letter, text } = piece, length = text.length;
        options[name] = !styles ? length : Object.keys(styles).find(style => styles[style] === (name === "timeZoneName" ? text : letter === "E" && length < 3 ? 3 : length)) ?? "numeric";
      }
      // Dates in numbers have a narrow era, which is not what was asked for.
      if (era !== undefined) options.era = era;
    }
    if (dateStyle !== undefined) options.dateStyle = dateStyle;
    if (timeStyle !== undefined) options.timeStyle = timeStyle;
    return { ...options };
  }
}, "DateTimeFormat");

function timeOf(date) {
  const time = date === undefined ? Date.now() : Number(date);
  if (!(Math.abs(time) <= 8.64e15)) throw new RangeError("Invalid time value");
  return String(Math.trunc(time) + 0);
}

/** A range from the host, or `null` where both ends look the same. */
function dateRange({ fixed, pattern }, start, end) {
  if (start === undefined || end === undefined) throw new TypeError("A range needs a start and an end");
  const from = timeOf(start), to = timeOf(end);
  const range = __inkIntl(HOST_DATE_RANGE, fixed.slice(0, fixed.length - pattern.length) + skeletonOf(pattern), `${from} ${to}`);
  return range === null ? null : usualSpaces(range);
}
