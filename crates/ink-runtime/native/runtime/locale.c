// The methods that follow a locale. `modules/dates.js` and `modules/numbers.js` have what is behind them.

//: __inkSetLocale(2) U
static Value locale_set(Function* f, Value self, u32 argc, const Value* argv) {
  S->locale[(u32)js_number(argv[0])] = argv[1];
  return UNDEFINED;
}
static Value locale_call(u32 kind, u32 argc, const Value* argv) { return js_call(S->locale[kind], UNDEFINED, argc, argv); }
