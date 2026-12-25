// Gives QuickJS the methods that follow a locale. In compiled apps `runtime/locale.c` does.
const localeText = [];
const __inkSetLocale = (kind, text) => { localeText[kind] = text; };

{
  const define = (prototype, methods) => {
    for (const name of Object.keys(methods)) Object.defineProperty(prototype, name, { value: methods[name], writable: true, configurable: true });
  };
  const { getTime } = Date.prototype;
  const dateText = (date, shown, locales, options) => {
    const time = getTime.call(date);
    return Number.isNaN(time) ? "Invalid Date" : localeText[0](shown, time, locales, options);
  };
  define(Date.prototype, {
    toLocaleString(locales = undefined, options = undefined) { return dateText(this, 3, locales, options); },
    toLocaleDateString(locales = undefined, options = undefined) { return dateText(this, 1, locales, options); },
    toLocaleTimeString(locales = undefined, options = undefined) { return dateText(this, 2, locales, options); },
  });
  for (const { prototype } of [Number, BigInt]) {
    const { valueOf } = prototype;
    define(prototype, { toLocaleString(locales = undefined, options = undefined) { return localeText[1](valueOf.call(this), locales, options); } });
  }
  define(String.prototype, { localeCompare(that, locales = undefined, options = undefined) {
    if (this === undefined || this === null) throw new TypeError("String.prototype.localeCompare called on null or undefined");
    const a = `${this}`, b = `${that}`;
    return locales === undefined && options === undefined ? __inkCompare(0, a, b) : localeText[2](a, b, locales, options);
  } });
  const join = (list, length, locales, options) => {
    let text = "";
    for (let index = 0; index < length; index++) {
      const item = list[index];
      if (index) text += ",";
      if (item !== undefined && item !== null) text += `${item.toLocaleString(locales, options)}`;
    }
    return text;
  };
  define(Array.prototype, { toLocaleString(locales = undefined, options = undefined) {
    if (this === undefined || this === null) throw new TypeError("Cannot convert undefined or null to object");
    const list = Object(this);
    return join(list, Math.min(Math.trunc(Number(list.length)) || 0, Number.MAX_SAFE_INTEGER), locales, options);
  } });
  const typed = Object.getPrototypeOf(Int8Array.prototype), { values } = typed, { get: lengthOf } = Object.getOwnPropertyDescriptor(typed, "length");
  define(typed, { toLocaleString(locales = undefined, options = undefined) {
    // Throws for what is not a typed array.
    values.call(this);
    return join(this, lengthOf.call(this), locales, options);
  } });
}
