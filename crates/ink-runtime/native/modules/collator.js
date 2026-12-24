// https://tc39.es/ecma402/#collator-objects
const Collator = callable(class {
  #collator;
  #compare;

  constructor(locales, options) { this.#collator = resolveCollator(locales, options); }

  get compare() {
    const { number } = this.#collator;
    return this.#compare ??= (x, y) => __inkCompare(number, x, y);
  }

  resolvedOptions() {
    const { locale, usage, sensitivity, ignorePunctuation, collation, numeric, caseFirst } = this.#collator;
    return { locale, usage, sensitivity, ignorePunctuation, collation, numeric, caseFirst };
  }
}, "Collator");
