// https://tc39.es/ecma402/#pluralrules-objects
const HOST_PLURALS = 8, HOST_PLURAL = 17;

class PluralRules {
  #format;

  constructor(locales = undefined, options = undefined) {
    defaults(true);
    const tags = getCanonicalLocales(locales);
    options = objectOf(options);
    matcher(options);
    const type = choice(options, "type", ["cardinal", "ordinal"], "cardinal");
    const notation = choice(options, "notation", ["standard", "scientific", "engineering", "compact"], "standard");
    const compactDisplay = choice(options, "compactDisplay", ["short", "long"], "short");
    const digits = readDigits(options, 0, 3, notation === "compact");
    const { base, locale } = resolveLocale(tags, [], []);
    const skeleton = `${notation === "standard" ? "" : `${notation === "compact" ? `compact-${compactDisplay}` : notation} `}${digitTokens(digits)}`;
    this.#format = { locale, base, type, notation, compactDisplay, digits, request: requests(false, `${base}\n${type}\n${skeleton}`).fixed };
  }

  select(value) {
    const { request, digits } = this.#format, text = decimalOf(value);
    if (text === "NaN" || text.endsWith("Infinity")) return "other";
    return checked(__inkIntl(HOST_PLURAL, roundedFor(text, request, digits), text));
  }

  resolvedOptions() {
    const { locale, base, type, notation, compactDisplay, digits } = this.#format;
    const options = Object.assign(Object.create(null), { locale, type, notation });
    if (notation === "compact") options.compactDisplay = compactDisplay;
    showDigits(options, digits, digitCounts);
    const own = ask(HOST_PLURALS, base, type).split(" ");
    options.pluralCategories = ["zero", "one", "two", "few", "many", "other"].filter(name => own.includes(name));
    showDigits(options, digits, roundingOptions);
    return { ...options };
  }
}
intlClass(PluralRules, "PluralRules");
