// https://tc39.es/ecma402/#sec-setnfdigitoptions
// How many digits a number has and how it is rounded, as a number skeleton of ICU's.
const roundingModes = { ceil: "ceiling", floor: "floor", expand: "up", trunc: "down", halfCeil: "half-up", halfFloor: "half-down", halfExpand: "half-up", halfTrunc: "half-down", halfEven: "half-even" };
const roundingIncrements = [1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000];

function readDigits(options, leastFraction, mostFraction, isCompact) {
  const minimumIntegerDigits = numberOption(options, "minimumIntegerDigits", 1, 21, 1);
  let minimumFractionDigits = options.minimumFractionDigits, maximumFractionDigits = options.maximumFractionDigits;
  let minimumSignificantDigits = options.minimumSignificantDigits, maximumSignificantDigits = options.maximumSignificantDigits;
  const roundingIncrement = numberOption(options, "roundingIncrement", 1, 5000, 1);
  if (!roundingIncrements.includes(roundingIncrement)) refuse("roundingIncrement", roundingIncrement);
  const roundingMode = choice(options, "roundingMode", Object.keys(roundingModes), "halfExpand");
  const priority = choice(options, "roundingPriority", ["auto", "morePrecision", "lessPrecision"], "auto");
  const trailingZeroDisplay = choice(options, "trailingZeroDisplay", ["auto", "stripIfInteger"], "auto");
  if (roundingIncrement !== 1) mostFraction = leastFraction;

  const hasSignificant = minimumSignificantDigits !== undefined || maximumSignificantDigits !== undefined;
  const hasFraction = minimumFractionDigits !== undefined || maximumFractionDigits !== undefined;
  const isAuto = priority === "auto", needsSignificant = !isAuto || hasSignificant, needsFraction = !isAuto || !hasSignificant && (hasFraction || !isCompact);
  if (needsSignificant) {
    minimumSignificantDigits = numberBetween(minimumSignificantDigits, "minimumSignificantDigits", 1, 21, 1);
    maximumSignificantDigits = numberBetween(maximumSignificantDigits, "maximumSignificantDigits", minimumSignificantDigits, 21, 21);
  }
  if (needsFraction) {
    minimumFractionDigits = numberBetween(minimumFractionDigits, "minimumFractionDigits", 0, 100);
    maximumFractionDigits = numberBetween(maximumFractionDigits, "maximumFractionDigits", 0, 100);
    if (minimumFractionDigits === undefined) minimumFractionDigits = Math.min(leastFraction, maximumFractionDigits ?? leastFraction);
    if (maximumFractionDigits === undefined) maximumFractionDigits = Math.max(mostFraction, minimumFractionDigits);
    if (minimumFractionDigits > maximumFractionDigits) refuse("maximumFractionDigits", maximumFractionDigits);
  }
  let roundingPriority = priority;
  if (!needsSignificant && !needsFraction) {
    minimumFractionDigits = maximumFractionDigits = 0;
    minimumSignificantDigits = 1;
    maximumSignificantDigits = 2;
    roundingPriority = "morePrecision";
  } else {
    if (!needsSignificant) minimumSignificantDigits = maximumSignificantDigits = undefined;
    if (!needsFraction) minimumFractionDigits = maximumFractionDigits = undefined;
  }
  if (roundingIncrement !== 1) {
    if (minimumSignificantDigits !== undefined) throw new TypeError("roundingIncrement needs fraction digits alone");
    if (maximumFractionDigits !== minimumFractionDigits) refuse("roundingIncrement", roundingIncrement);
  }
  return { minimumIntegerDigits, minimumFractionDigits, maximumFractionDigits, minimumSignificantDigits, maximumSignificantDigits, roundingIncrement, roundingMode, roundingPriority, trailingZeroDisplay };
}

/** The tokens for `digits`, but for the rounding mode. */
function digitTokens(digits) {
  const { minimumIntegerDigits, minimumFractionDigits, maximumFractionDigits, minimumSignificantDigits, maximumSignificantDigits, roundingIncrement, roundingPriority } = digits;
  let precision = "";
  if (roundingIncrement !== 1) {
    const text = String(roundingIncrement).padStart(maximumFractionDigits + 1, "0"), point = text.length - maximumFractionDigits;
    precision = `precision-increment/${text.slice(0, point)}${maximumFractionDigits ? `.${text.slice(point)}` : ""}`;
  } else {
    if (minimumFractionDigits !== undefined) precision = maximumFractionDigits ? `.${"0".repeat(minimumFractionDigits)}${"#".repeat(maximumFractionDigits - minimumFractionDigits)}` : "precision-integer";
    if (minimumSignificantDigits !== undefined) {
      const significant = "@".repeat(minimumSignificantDigits) + "#".repeat(maximumSignificantDigits - minimumSignificantDigits);
      precision = precision ? `${precision}/${significant}${roundingPriority === "morePrecision" ? "r" : "s"}` : significant;
    }
  }
  return `${precision}${digits.trailingZeroDisplay === "auto" ? "" : "/w"} integer-width/+${"0".repeat(minimumIntegerDigits)}`;
}

/** The whole skeleton for a number written as `value`. ICU on Android has no way to round halves towards one end. */
function roundedFor(value, request, { roundingMode }) {
  const isNegative = value[0] === "-";
  const mode = isNegative && roundingMode === "halfCeil" ? "half-down" : isNegative && roundingMode === "halfFloor" ? "half-up" : roundingModes[roundingMode];
  return `${request} rounding-mode-${mode}`;
}

/** The options that say how `digits` came to be. */
function showDigits(options, digits, names) {
  for (const name of names) if (digits[name] !== undefined) options[name] = digits[name];
}
const digitCounts = ["minimumIntegerDigits", "minimumFractionDigits", "maximumFractionDigits", "minimumSignificantDigits", "maximumSignificantDigits"];
const roundingOptions = ["roundingIncrement", "roundingMode", "roundingPriority", "trailingZeroDisplay"];

/** ToIntlMathematicalValue, as the text of a decimal number, so that none of its digits are lost. */
function decimalOf(value) {
  if (typeof value === "object" && value !== null || typeof value === "function") value = primitiveOf(value);
  if (typeof value === "bigint") return `${value}`;
  if (typeof value === "string") {
    const text = value.trim(), number = Number(text);
    const start = text[0] === "-" || text[0] === "+" ? 1 : 0, second = text[start + 1];
    // Not one with a base, such as `0x1F`.
    if (Number.isFinite(number) && text !== "" && (second === undefined || !isName(second, 1, 1) || second.toLowerCase() === "e")) {
      const exponent = text.toLowerCase().split("e")[1];
      // The rest have so many zeros that ICU would take a long time.
      if (!exponent || Number(exponent) > -10000) return text[0] === "+" ? text.slice(1) : text;
    }
    value = number;
  }
  const number = Number(value);
  return Object.is(number, -0) ? "-0" : String(number);
}

function primitiveOf(object) {
  const convert = object[Symbol.toPrimitive];
  if (convert !== undefined && convert !== null) {
    const value = convert.call(object, "number");
    if (typeof value !== "object" && typeof value !== "function" || value === null) return value;
  } else for (const name of ["valueOf", "toString"]) {
    const method = object[name], value = typeof method === "function" ? method.call(object) : object;
    if (typeof value !== "object" && typeof value !== "function" || value === null) return value;
  }
  throw new TypeError("Cannot convert object to primitive value");
}

const numberPartNames = { i: "integer", g: "group", d: "decimal", f: "fraction", "%": "percentSign", c: "currency", u: "unit", k: "compact", e: "exponentSeparator", n: "exponentMinusSign", x: "exponentInteger" };

/** Reads the parts of the number written as `value`. */
function readNumberParts(answer, value) {
  const isWhole = value === "NaN" ? "nan" : value.endsWith("Infinity") ? "infinity" : "integer";
  return readParts(answer, letter => letter === "i" ? isWhole : letter === "s" ? value[0] === "-" ? "minusSign" : "plusSign" : numberPartNames[letter] ?? "literal", false);
}
