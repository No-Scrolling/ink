// What `localeCompare` and `Intl.Collator` ask of the host. https://tc39.es/ecma402/#collator-objects

/** How each locale orders text. */
const orders = { __proto__: null };
const orderOf = locale => orders[locale] ??= __inkOrders(locale)?.split(" ") ?? ["false", "false"];

// Written out, `search` would link the method of strings, and with it regular expressions.
const words = "sort,search", usages = words.split(","), [, search] = usages;
const cases = ["upper", "lower", "false"], flags = ["true", "false"];
const levels = { base: "level1", accent: "level2", case: "level1-kc", variant: "level3" };

function flag(options, name) {
  const value = options[name];
  return value === undefined ? undefined : Boolean(value);
}

// A sort asks for the same collator each time that it compares.
let last;

/** The number of a collator for the host, and what `resolvedOptions` says of it. */
function resolveCollator(locales, options) {
  const same = last !== undefined && typeof locales !== "object" && locales === last.locales;
  const requested = same ? last.requested : getCanonicalLocales(locales);
  options = objectOf(options);
  const usage = choice(options, "usage", usages, "sort");
  matcher(options);
  let collation = options.collation;
  if (collation !== undefined) {
    collation = `${collation}`;
    if (!collation.split("-").every(part => isWord(part, 3, 8))) throw new RangeError(`Invalid collation: ${collation}`);
  }
  const numeric = flag(options, "numeric"), caseFirst = choice(options, "caseFirst", cases);
  const sensitivity = choice(options, "sensitivity", Object.keys(levels), "variant"), ignorePunctuation = flag(options, "ignorePunctuation");
  if (same && usage === last.usage && collation === last.collation && numeric === last.numeric && caseFirst === last.caseFirst && sensitivity === last.sensitivity && ignorePunctuation === last.ignorePunctuation) return last.collator;
  const collator = openCollator(requested, usage, collation, numeric, caseFirst, sensitivity, ignorePunctuation);
  last = { locales, requested, usage, collation, numeric, caseFirst, sensitivity, ignorePunctuation, collator };
  return collator;
}

function openCollator(requested, usage, collation, numeric, caseFirst, sensitivity, ignorePunctuation) {
  let locale, asked = { __proto__: null };
  for (const tag of requested) {
    const [base, keywords] = splitTag(tag);
    locale = available(base);
    if (locale !== undefined) { asked = keywords; break; }
  }
  locale ??= available(__inkLocale(0, "")) ?? "en-US";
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

__inkSetLocale(2, (a, b, locales, options) => __inkCompare(resolveCollator(locales, options).number, a, b));
