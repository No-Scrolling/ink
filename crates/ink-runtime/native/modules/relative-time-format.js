// https://tc39.es/ecma402/#relativetimeformat-objects
const HOST_RELATIVE = 15, HOST_RELATIVE_PARTS = 16;

const relativeUnits = ["year", "quarter", "month", "week", "day", "hour", "minute", "second"];
const relativeStyles = ["long", "short", "narrow"];

class RelativeTimeFormat {
  #options;
  #request;

  constructor(locales = undefined, options = undefined) {
    defaults(true);
    const tags = getCanonicalLocales(locales);
    options = objectOf(options);
    matcher(options);
    const system = typeOption(options, "numberingSystem"), { base, locale, values: [own] } = resolveLocale(tags, ["nu"], [system], supportsNumbering);
    const style = choice(options, "style", relativeStyles, "long"), numeric = choice(options, "numeric", ["always", "auto"], "always");
    const numberingSystem = own ?? defaultNumbering(base);
    this.#options = { locale, style, numeric, numberingSystem };
    this.#request = requests(false, `${base}-u-nu-${numberingSystem}\n${relativeStyles.indexOf(style)}\n${numeric}`).fixed;
  }

  format(value, unit) {
    const request = this.#request;
    return checked(__inkIntl(HOST_RELATIVE, request, relativeValue(value, unit)));
  }

  formatToParts(value, unit) {
    const request = this.#request, asked = relativeValue(value, unit);
    const name = relativeUnits[Number(asked[0])];
    return readNumberParts(__inkIntl(HOST_RELATIVE_PARTS, request, asked), "").map(part => part.type === "literal" ? part : { ...part, unit: name });
  }

  resolvedOptions() {
    return { ...this.#options };
  }
}
intlClass(RelativeTimeFormat, "RelativeTimeFormat");

/** The number of a unit, and how many of it. */
function relativeValue(value, unit) {
  const number = Number(value), name = `${unit}`, index = relativeUnits.indexOf(name.endsWith("s") ? name.slice(0, -1) : name);
  if (index < 0) throw new RangeError(`Invalid unit argument for format() '${name}'`);
  if (!Number.isFinite(number)) throw new RangeError("Invalid time value");
  return `${index} ${Object.is(number, -0) ? "-0" : number}`;
}
