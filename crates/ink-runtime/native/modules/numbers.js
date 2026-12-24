// https://tc39.es/ecma402/#sec-intl.numberformat
// What the options of a number's format ask for, as a number skeleton of ICU's.
const HOST_CURRENCY = 7, HOST_NUMBER = 13;

const units = "acre bit byte celsius centimeter day degree fahrenheit fluid-ounce foot gallon gigabit gigabyte gram hectare hour inch kilobit kilobyte kilogram kilometer liter megabit megabyte meter microsecond mile mile-scandinavian milliliter millimeter millisecond minute month nanosecond ounce percent petabyte pound second stone terabit terabyte week yard year".split(" ");
const widths = { code: "iso-code", symbol: "short", narrowSymbol: "narrow", name: "full-name", short: "short", narrow: "narrow", long: "full-name" };

function isUnit(unit) {
  const [first, second, more] = unit.split("-per-");
  return more === undefined && units.includes(first) && (second === undefined || units.includes(second));
}

const numberFormats = new Map();

function resolveNumbers(locales, given) {
  const tags = getCanonicalLocales(locales), first = tags.length ? tags.join() : ` ${defaults().text}`;
  const plain = given === undefined ? numberFormats.get(first) : undefined;
  if (plain) return plain;
  const options = objectOf(given);
  matcher(options);
  const system = typeOption(options, "numberingSystem");
  const style = choice(options, "style", ["decimal", "percent", "currency", "unit"], "decimal");
  let currency = options.currency;
  if (currency !== undefined) {
    currency = `${currency}`;
    if (currency.length !== 3 || !isLetters(lower(currency))) throw new RangeError(`Invalid currency code : ${currency}`);
    currency = currency.toUpperCase();
  } else if (style === "currency") throw new TypeError("Currency code is required with currency style.");
  const currencyDisplay = choice(options, "currencyDisplay", ["code", "symbol", "narrowSymbol", "name"], "symbol");
  const currencySign = choice(options, "currencySign", ["standard", "accounting"], "standard");
  let unit = options.unit;
  if (unit !== undefined) {
    unit = `${unit}`;
    if (!isUnit(unit)) throw new RangeError(`Invalid unit argument for Intl.NumberFormat() '${unit}'`);
  } else if (style === "unit") throw new TypeError("Unit is required with unit style.");
  const unitDisplay = choice(options, "unitDisplay", ["short", "narrow", "long"], "short");
  const notation = choice(options, "notation", ["standard", "scientific", "engineering", "compact"], "standard");
  const isCompact = notation === "compact", isMoney = style === "currency";
  const cents = isMoney && notation === "standard" ? Number(ask(HOST_CURRENCY, currency) ?? 2) : undefined;
  const digits = readDigits(options, cents ?? 0, cents ?? (style === "percent" ? 0 : 3), isCompact);
  const compactDisplay = choice(options, "compactDisplay", ["short", "long"], "short");
  let useGrouping = options.useGrouping;
  const usual = isCompact ? "min2" : "auto";
  if (useGrouping === undefined) useGrouping = usual;
  else if (useGrouping === true) useGrouping = "always";
  else if (!useGrouping) useGrouping = false;
  else {
    const text = `${useGrouping}`;
    useGrouping = text === "true" || text === "false" ? usual : ["min2", "auto", "always"].includes(text) ? text : refuse("useGrouping", text);
  }
  const signDisplay = choice(options, "signDisplay", ["auto", "never", "always", "exceptZero", "negative"], "auto");

  const tokens = [];
  if (style === "percent") tokens.push("percent scale/100");
  else if (isMoney) tokens.push(`currency/${currency} unit-width-${widths[currencyDisplay]}`);
  else if (style === "unit") tokens.push(`unit/${unit} unit-width-${widths[unitDisplay]}`);
  if (notation !== "standard") tokens.push(isCompact ? `compact-${compactDisplay}` : notation);
  if (useGrouping !== "auto") tokens.push(useGrouping === false ? "group-off" : useGrouping === "min2" ? "group-min2" : "group-on-aligned");
  const isAccounting = isMoney && currencySign === "accounting";
  if (signDisplay === "never") tokens.push("sign-never");
  else {
    const sign = signDisplay === "auto" ? "" : signDisplay === "exceptZero" ? "-except-zero" : `-${signDisplay}`;
    if (isAccounting || sign) tokens.push(`sign${isAccounting ? "-accounting" : ""}${sign}`);
  }
  tokens.push(digitTokens(digits));

  const skeleton = tokens.join(" "), key = given === undefined ? first : `${first} ${system} ${style} ${skeleton} ${digits.roundingMode}`;
  const found = numberFormats.get(key);
  if (found) return found;
  const { base, locale, values: [own] } = resolveLocale(tags, ["nu"], [system], supportsNumbering);
  const numberingSystem = own ?? defaultNumbering(base);
  return keep(numberFormats, key, {
    locale, numberingSystem, style, digits, useGrouping, notation, compactDisplay, signDisplay,
    currency, currencyDisplay, currencySign, unit, unitDisplay,
    ...requests(!tags.length, `${base}-u-nu-${numberingSystem}\n${skeleton}`),
  });
}

/** `Number.prototype.toLocaleString`, and that of BigInt. */
function numberToLocale(value, locales, options) {
  const text = decimalOf(value);
  return formatNow(HOST_NUMBER, () => { const format = resolveNumbers(locales, options); return roundedFor(text, format.current, format.digits); }, text);
}

__inkSetLocale(1, numberToLocale);
