// `Symbol` and its prototype.

//: new Symbol(0) SYMBOL Y
static Value symbol_make(Function* f, Value self, u32 argc, const Value* argv) {
  if (self == HOLE) js_type_error("Symbol is not a constructor");
  return new_symbol(is_undefined(argv[0]) ? UNDEFINED : string(js_string(argv[0])));
}
//= Symbol.iterator @iterator
//= Symbol.asyncIterator @asyncIterator
//= Symbol.hasInstance @hasInstance
//= Symbol.isConcatSpreadable @isConcatSpreadable
//= Symbol.match @match
//= Symbol.matchAll @matchAll
//= Symbol.replace @replace
//= Symbol.search @search
//= Symbol.species @species
//= Symbol.split @split
//= Symbol.toPrimitive @toPrimitive
//= Symbol.toStringTag @toStringTag
//= Symbol.unscopables @unscopables
//= Symbol.prototype.@toStringTag "Symbol"

// The compiler numbers the symbols that `Symbol.for` gives for the names it can read, after the well-known
// ones. The others are kept in a list of names and symbols.
#define FIRST_NAMED_SYMBOL (1 + STRING_COUNT + SYMBOL_COUNT - NAMED_SYMBOLS)

//: Symbol.for(1) Y
static Value symbol_for(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* name = js_string(argv[0]);
  for (Key key = FIRST_NAMED_SYMBOL; key < FIRST_NAMED_SYMBOL + NAMED_SYMBOLS; key++) if (str_equal(STR(ATOM_VALUE(key)), name)) return SYMBOL(key);
  for (Value at = S->symbols; is_object(at); at = ((Vector*)pointer(at))->items[2]) {
    const Vector* entry = pointer(at);
    if (str_equal(STR(entry->items[0]), name)) return entry->items[1];
  }
  Vector* entry = vector_new(3);
  entry->items[0] = string(name);
  entry->items[1] = new_symbol(string(name));
  entry->items[2] = S->symbols;
  S->symbols = object(entry);
  return entry->items[1];
}

// The name that `Symbol.for` gave a symbol for, or undefined.
static Value symbol_registered(Value symbol) {
  if ((Key)symbol - FIRST_NAMED_SYMBOL < NAMED_SYMBOLS) return ATOM_VALUE((Key)symbol);
  for (Value at = S->symbols; is_object(at); at = ((Vector*)pointer(at))->items[2]) {
    const Vector* entry = pointer(at);
    if (entry->items[1] == symbol) return entry->items[0];
  }
  return UNDEFINED;
}
//: Symbol.keyFor(1) SU
static Value symbol_key_for(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_symbol(argv[0])) js_type_error("Not a symbol");
  return symbol_registered(argv[0]);
}

static Value symbol_text(Value symbol) {
  const Value description = ATOM_VALUE((u32)symbol);
  Builder b = { 0 };
  build_text(&b, "Symbol(");
  if (!is_undefined(description)) build_str(&b, STR(description));
  build_text(&b, ")");
  return string(build_end(&b));
}

static Value symbol_this(Value self) {
  const Value v = unboxed(self);
  if (!is_symbol(v)) js_type_error("Not a symbol");
  return v;
}
//: Symbol.prototype.toString(0) S
static Value symbol_to_string(Function* f, Value self, u32 argc, const Value* argv) { return symbol_text(symbol_this(self)); }
//: Symbol.prototype.valueOf(0) Y
static Value symbol_value_of(Function* f, Value self, u32 argc, const Value* argv) { return symbol_this(self); }
//: get Symbol.prototype.description(0) SU
static Value symbol_description(Function* f, Value self, u32 argc, const Value* argv) { return ATOM_VALUE((u32)symbol_this(self)); }
//: Symbol.prototype[Symbol.toPrimitive](1) Y
static Value symbol_to_primitive(Function* f, Value self, u32 argc, const Value* argv) { return symbol_this(self); }
