// Object, Function, Symbol and the other objects at the root of the language.

//: new Object(1) OBJECT AFO
static Value object_construct(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = js_take_new_target();
  if (self == HOLE && !is_undefined(target)) return js_create_this(target);
  return is_nullish(argv[0]) ? js_plain() : js_object_of(argv[0]);
}

//: Object.keys(1) A
static Value object_keys(Function* f, Value self, u32 argc, const Value* argv) { return js_own_keys(js_object_of(argv[0]), KEYS_STRINGS | KEYS_ENUMERABLE); }

//: Object.prototype.toString(0) S
static Value object_to_string(Function* f, Value self, u32 argc, const Value* argv) {
  if (is_nullish(self)) return string(str_latin(self == JS_NULL ? "[object Null]" : "[object Undefined]", self == JS_NULL ? 13 : 18));
  const Value o = js_object_of(self), tag = js_get(o, SYM_toStringTag);
  const char* name = "Object";
  if (is_array(o)) name = "Array";
  else if (is_callable(o)) name = "Function";
  else if (is_kind(o, K_ERROR)) name = "Error";
  else if (is_kind(o, K_DATE)) name = "Date";
  else if (is_kind(o, K_REGEXP)) name = "RegExp";
  else if (is_kind(o, K_BOXED)) { const Value v = ((Boxed*)OBJ(o))->value; name = is_string(v) ? "String" : is_bool(v) ? "Boolean" : is_number(v) ? "Number" : "Object"; }
  Builder b = { 0 };
  build_text(&b, "[object ");
  if (is_string(tag)) build_str(&b, STR(tag)); else build_text(&b, name);
  build_text(&b, "]");
  return string(build_end(&b));
}
//: Object.prototype.valueOf(0) *
static Value object_value_of(Function* f, Value self, u32 argc, const Value* argv) { return js_object_of(self); }

//: new Symbol(0) SYMBOL Y
static Value symbol_make(Function* f, Value self, u32 argc, const Value* argv) {
  if (self == HOLE) js_type_error("Symbol is not a constructor");
  return new_symbol(is_undefined(argv[0]) ? UNDEFINED : string(js_string(argv[0])));
}
//= Symbol.iterator @iterator
//= Symbol.asyncIterator @asyncIterator
//= Symbol.hasInstance @hasInstance
//= Symbol.toPrimitive @toPrimitive
//= Symbol.toStringTag @toStringTag
//= Symbol.species @species
