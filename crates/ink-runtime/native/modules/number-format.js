// https://tc39.es/ecma402/#numberformat-objects
const HOST_NUMBER_PARTS = 14;

const NumberFormat = callable(class {
  #format;
  #bound;

  constructor(locales, options) {
    defaults(true);
    this.#format = resolveNumbers(locales, options);
  }

  get format() {
    const { fixed, digits } = this.#format;
    return this.#bound ??= value => {
      const text = decimalOf(value);
      return checked(__inkIntl(HOST_NUMBER, roundedFor(text, fixed, digits), text));
    };
  }

  formatToParts(value) {
    const { fixed, digits, style } = this.#format, text = decimalOf(value);
    const parts = readNumberParts(__inkIntl(HOST_NUMBER_PARTS, roundedFor(text, fixed, digits), text), text);
    if (style === "unit") for (const part of parts) if (part.type === "percentSign") part.type = "unit";
    return parts;
  }

  resolvedOptions() {
    const { locale, numberingSystem, style, digits, useGrouping, notation, compactDisplay, signDisplay, currency, currencyDisplay, currencySign, unit, unitDisplay } = this.#format;
    // Without a prototype, whose setters the app may have added.
    const options = Object.assign(Object.create(null), { locale, numberingSystem, style });
    if (style === "currency") Object.assign(options, { currency, currencyDisplay, currencySign });
    if (style === "unit") Object.assign(options, { unit, unitDisplay });
    showDigits(options, digits, digitCounts);
    options.useGrouping = useGrouping;
    options.notation = notation;
    if (notation === "compact") options.compactDisplay = compactDisplay;
    options.signDisplay = signDisplay;
    showDigits(options, digits, roundingOptions);
    return { ...options };
  }
}, "NumberFormat");
