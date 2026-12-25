// Reflect: the internal methods of objects as functions.

static Value reflect_target(Value v) {
  if (!is_object(v)) js_type_error("Reflect was called on a value that is not an object");
  return v;
}
static Value reflect_list(Value v) {
  reflect_target(v);
  return list_of(v);
}

//: Reflect.apply(3) *
static Value reflect_apply(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_callable(argv[0])) not_callable(argv[0], 0);
  return js_call_list(argv[0], argv[1], reflect_list(argv[2]));
}
//: Reflect.construct(2) AFO
static Value reflect_construct(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = argv[0], new_target = argc > 2 ? argv[2] : target;
  if (!is_constructor(target) || !is_constructor(new_target)) js_type_error("Not a constructor");
  const Value list = reflect_list(argv[1]);
  return js_construct(target, ARR(list)->obj.cell.length, ARR(list)->items->items, new_target);
}
//: Reflect.defineProperty(3) B
static Value reflect_define(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = reflect_target(argv[0]);
  const Key key = js_key(argv[1]);
  const Descriptor d = to_descriptor(argv[2]);
  return boolean(define_own_property(target, key, &d));
}
//: Reflect.deleteProperty(2) B
static Value reflect_delete(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = reflect_target(argv[0]);
  return boolean(js_delete(target, js_key(argv[1])));
}
//: Reflect.get(2) *
static Value reflect_get(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = reflect_target(argv[0]);
  return js_get_with(target, js_key(argv[1]), argc > 2 ? argv[2] : target);
}
//: Reflect.getOwnPropertyDescriptor(2) UO
static Value reflect_descriptor(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = reflect_target(argv[0]);
  Descriptor d;
  return get_own_property(target, js_key(argv[1]), &d) ? from_descriptor(&d) : UNDEFINED;
}
//: Reflect.getPrototypeOf(1) NAFO
static Value reflect_get_prototype(Function* f, Value self, u32 argc, const Value* argv) { return js_get_prototype(reflect_target(argv[0])); }
//: Reflect.has(2) B
static Value reflect_has(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = reflect_target(argv[0]);
  return boolean(js_has(target, js_key(argv[1])));
}
//: Reflect.isExtensible(1) B
static Value reflect_is_extensible(Function* f, Value self, u32 argc, const Value* argv) { return boolean(is_extensible(reflect_target(argv[0]))); }
//: Reflect.ownKeys(1) A
static Value reflect_own_keys(Function* f, Value self, u32 argc, const Value* argv) { return js_own_keys(reflect_target(argv[0]), KEYS_STRINGS | KEYS_SYMBOLS); }
//: Reflect.preventExtensions(1) B
static Value reflect_prevent(Function* f, Value self, u32 argc, const Value* argv) { return boolean(prevent_extensions(reflect_target(argv[0]))); }
//: Reflect.set(3) B
static Value reflect_set(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = reflect_target(argv[0]);
  return boolean(js_try_set(target, js_key(argv[1]), argv[2], argc > 3 ? argv[3] : target));
}
//: Reflect.setPrototypeOf(2) B
static Value reflect_set_prototype(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = reflect_target(argv[0]);
  if (!is_object(argv[1]) && argv[1] != JS_NULL) js_type_error("Object prototype may only be an Object or null");
  return boolean(set_prototype(target, argv[1]));
}

//= Reflect.@toStringTag "Reflect"
