// What `collator.js` gives to `localeCompare`, which `runtime/collate.c` has in a release.
let compareWith;
const __inkSetCompare = compare => { compareWith = compare; };
Object.defineProperty(String.prototype, "localeCompare", {
  value: {
    localeCompare(that, locales = undefined, options = undefined) {
      if (this === undefined || this === null) throw new TypeError("String.prototype.localeCompare called on null or undefined");
      const a = `${this}`, b = `${that}`;
      return locales === undefined && options === undefined ? __inkCompare(0, a, b) : compareWith(a, b, locales, options);
    },
  }.localeCompare,
});
