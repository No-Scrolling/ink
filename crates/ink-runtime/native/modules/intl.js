// https://tc39.es/ecma402/#intl-object
/** `Intl`, with those of its members that a program may look for. */
function intlObject(members) {
  const object = {};
  for (const name of Object.keys(members)) {
    // The linker can give a function another name.
    Object.defineProperty(members[name], "name", { value: name, configurable: true });
    Object.defineProperty(object, name, { value: members[name], writable: true, configurable: true });
  }
  Object.defineProperty(object, Symbol.toStringTag, { value: "Intl", configurable: true });
  return object;
}

/** What the language says of a constructor's objects, and of the constructor. */
function intlClass(constructor, name) {
  Object.defineProperty(constructor.prototype, Symbol.toStringTag, { value: `Intl.${name}`, configurable: true });
  const { supportedLocalesOf } = { supportedLocalesOf(locales, options = undefined) { return supportedLocales(locales, options); } };
  Object.defineProperty(constructor, "supportedLocalesOf", { value: supportedLocalesOf, writable: true, configurable: true });
  return constructor;
}

/** A constructor which can also be called without `new`. */
function callable(Class, name) {
  const constructor = { [name]: function (locales = undefined, options = undefined) {
    return Reflect.construct(Class, [locales, options], new.target ?? constructor);
  } }[name];
  Object.defineProperty(constructor, "prototype", { value: Class.prototype, writable: false });
  Object.defineProperty(Class.prototype, "constructor", { value: constructor, writable: true, configurable: true });
  return intlClass(constructor, name);
}
