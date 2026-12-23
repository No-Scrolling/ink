// Object, Function and the other objects at the root of the language.

//: new Object(1) OBJECT AFO
static Value object_construct(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = js_take_new_target();
  if (self == HOLE && !is_undefined(target)) return js_create_this(target);
  return is_nullish(argv[0]) ? js_plain() : js_object_of(argv[0]);
}

//= undefined undefined
//= NaN NaN
//= Infinity Infinity

//: Object.keys(1) A
static Value object_keys(Function* f, Value self, u32 argc, const Value* argv) { return js_own_keys(js_object_of(argv[0]), KEYS_STRINGS | KEYS_ENUMERABLE); }
//: Object.getOwnPropertyNames(1) A
static Value object_names(Function* f, Value self, u32 argc, const Value* argv) { return js_own_keys(js_object_of(argv[0]), KEYS_STRINGS); }
//: Object.getOwnPropertySymbols(1) A
static Value object_symbols(Function* f, Value self, u32 argc, const Value* argv) { return js_own_keys(js_object_of(argv[0]), KEYS_SYMBOLS); }

static void list_value(Value list, Key key, Value value) { array_push(ARR(list), value); }
static void list_entry(Value list, Key key, Value value) { array_push(ARR(list), js_array(2, (Value[]){ key_value(key), value })); }
static Value object_list(Value from, Visit visit) {
  const Value source = js_object_of(from), list = js_array(0, NULL);
  each_own(source, KEYS_STRINGS, NULL, list, visit);
  return list;
}
//: Object.values(1) A
static Value object_values(Function* f, Value self, u32 argc, const Value* argv) { return object_list(argv[0], list_value); }
//: Object.entries(1) A
static Value object_entries(Function* f, Value self, u32 argc, const Value* argv) { return object_list(argv[0], list_entry); }

static void assign_one(Value to, Key key, Value value) { js_set(to, key, value); }
//: Object.assign(2) AFO
static Value object_assign(Function* f, Value self, u32 argc, const Value* argv) {
  const Value to = js_object_of(argv[0]);
  for (u32 i = 1; i < argc; i++) if (!is_nullish(argv[i])) each_own(js_object_of(argv[i]), KEYS_STRINGS | KEYS_SYMBOLS, NULL, to, assign_one);
  return to;
}

static void check_object(Value v) { if (!is_object(v)) js_type_error("Called on a value that is not an object"); }

static void define_all(Value target, Value properties) {
  const Value source = js_object_of(properties), keys = js_own_keys(source, KEYS_STRINGS | KEYS_SYMBOLS), found = js_array(0, NULL);
  // Every description is read before any property is made.
  for (u32 i = 0; i < ARR(keys)->obj.cell.length; i++) {
    const Value name = ARR(keys)->items->items[i];
    Descriptor own;
    if (!get_own_property(source, js_atom(name), &own) || !(own.flags & P_ENUMERABLE)) continue;
    const Descriptor d = to_descriptor(js_get(source, js_atom(name)));
    array_push(ARR(found), name);
    array_push(ARR(found), number(d.has | d.flags << 8));
    array_push(ARR(found), d.value);
    array_push(ARR(found), d.get);
    array_push(ARR(found), d.set);
  }
  for (u32 i = 0; i < ARR(found)->obj.cell.length; i += 5) {
    const Value* at = ARR(found)->items->items + i;
    const u32 parts = to_double(at[1]);
    const Descriptor d = { parts & 0xff, parts >> 8, at[2], at[3], at[4] };
    define_or_throw(target, js_atom(at[0]), &d);
  }
}

//: Object.defineProperty(3) AFO
static Value object_define_property(Function* f, Value self, u32 argc, const Value* argv) {
  check_object(argv[0]);
  const Key key = js_key(argv[1]);
  const Descriptor d = to_descriptor(argv[2]);
  define_or_throw(argv[0], key, &d);
  return argv[0];
}
//: Object.defineProperties(2) AFO
static Value object_define_properties(Function* f, Value self, u32 argc, const Value* argv) {
  check_object(argv[0]);
  define_all(argv[0], argv[1]);
  return argv[0];
}

static Value own_descriptor(Value target, Key key) {
  Descriptor d;
  return get_own_property(target, key, &d) ? from_descriptor(&d) : UNDEFINED;
}
//: Object.getOwnPropertyDescriptor(2) UO
static Value object_descriptor(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(argv[0]);
  return own_descriptor(o, js_key(argv[1]));
}
//: Object.getOwnPropertyDescriptors(1) O
static Value object_descriptors(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(argv[0]), keys = js_own_keys(o, KEYS_STRINGS | KEYS_SYMBOLS), result = js_plain();
  for (u32 i = 0; i < ARR(keys)->obj.cell.length; i++) {
    const Key key = js_atom(ARR(keys)->items->items[i]);
    const Value d = own_descriptor(o, key);
    if (!is_undefined(d)) js_define(result, key, d, P_PLAIN);
  }
  return result;
}

//: Object.create(2) AFO
static Value object_create(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_object(argv[0]) && argv[0] != JS_NULL) js_type_error("Object prototype may only be an Object or null");
  const Value made = object(object_new(shape_of_proto(argv[0]), 4));
  if (!is_undefined(argv[1])) define_all(made, argv[1]);
  return made;
}

//: Object.getPrototypeOf(1) NAFO
static Value object_get_prototype(Function* f, Value self, u32 argc, const Value* argv) { return js_get_prototype(argv[0]); }
//: Object.setPrototypeOf(2) *
static Value object_set_prototype(Function* f, Value self, u32 argc, const Value* argv) {
  if (is_nullish(argv[0])) js_type_error("Object.setPrototypeOf called on null or undefined");
  if (!is_object(argv[1]) && argv[1] != JS_NULL) js_type_error("Object prototype may only be an Object or null");
  if (is_object(argv[0]) && !set_prototype(argv[0], argv[1])) js_type_error("Cannot set the prototype of this object");
  return argv[0];
}
//: get Object.prototype.__proto__(0) NAFO
static Value object_get_proto(Function* f, Value self, u32 argc, const Value* argv) { return js_get_prototype(js_object_of(self)); }
//: set Object.prototype.__proto__(1) U
static Value object_set_proto(Function* f, Value self, u32 argc, const Value* argv) {
  if (is_nullish(self)) js_type_error("Object.prototype.__proto__ called on null or undefined");
  if ((is_object(argv[0]) || argv[0] == JS_NULL) && is_object(self) && !set_prototype(self, argv[0])) js_type_error("Cannot set the prototype of this object");
  return UNDEFINED;
}

//: Object.preventExtensions(1) *
static Value object_prevent(Function* f, Value self, u32 argc, const Value* argv) {
  if (is_object(argv[0]) && !prevent_extensions(argv[0])) js_type_error("Cannot prevent extensions");
  return argv[0];
}
//: Object.isExtensible(1) B
static Value object_is_extensible(Function* f, Value self, u32 argc, const Value* argv) { return boolean(is_object(argv[0]) && is_extensible(argv[0])); }
static Value object_seal_as(Value v, bool frozen) {
  if (is_object(v) && !seal_object(v, frozen)) js_type_error("Cannot prevent extensions");
  return v;
}
//: Object.freeze(1) *
static Value object_freeze(Function* f, Value self, u32 argc, const Value* argv) { return object_seal_as(argv[0], true); }
//: Object.seal(1) *
static Value object_seal(Function* f, Value self, u32 argc, const Value* argv) { return object_seal_as(argv[0], false); }
//: Object.isFrozen(1) B
static Value object_is_frozen(Function* f, Value self, u32 argc, const Value* argv) { return boolean(is_sealed(argv[0], true)); }
//: Object.isSealed(1) B
static Value object_is_sealed(Function* f, Value self, u32 argc, const Value* argv) { return boolean(is_sealed(argv[0], false)); }

//: Object.is(2) B
static Value object_is(Function* f, Value self, u32 argc, const Value* argv) { return boolean(js_same(argv[0], argv[1])); }

//: Object.hasOwn(2) B
static Value object_has_own(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(argv[0]);
  return boolean(js_has_own(o, js_key(argv[1])));
}
//: Object.prototype.hasOwnProperty(1) B
static Value object_has_own_property(Function* f, Value self, u32 argc, const Value* argv) {
  const Key key = js_key(argv[0]);
  return boolean(js_has_own(js_object_of(self), key));
}
//: Object.prototype.propertyIsEnumerable(1) B
static Value object_is_enumerable(Function* f, Value self, u32 argc, const Value* argv) {
  const Key key = js_key(argv[0]);
  Descriptor d;
  return boolean(get_own_property(js_object_of(self), key, &d) && d.flags & P_ENUMERABLE);
}
//: Object.prototype.isPrototypeOf(1) B
static Value object_is_prototype(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_object(argv[0])) return JS_FALSE;
  const Value o = js_object_of(self);
  for (Value at = js_get_prototype(argv[0]); is_object(at); at = js_get_prototype(at)) if (at == o) return JS_TRUE;
  return JS_FALSE;
}
//: Object.prototype.toLocaleString(0) *
static Value object_to_locale_string(Function* f, Value self, u32 argc, const Value* argv) { return js_call0(js_get(self, A_toString), self); }

static Value define_getter_or_setter(Value self, const Value* argv, bool is_setter) {
  const Value o = js_object_of(self);
  if (!is_callable(argv[1])) js_type_error("Getter and setter must be functions");
  Descriptor d = { P_ENUMERABLE | P_CONFIGURABLE | (is_setter ? D_SET : D_GET), P_ENUMERABLE | P_CONFIGURABLE, UNDEFINED, argv[1], argv[1] };
  define_or_throw(o, js_key(argv[0]), &d);
  return UNDEFINED;
}
//: Object.prototype.__defineGetter__(2) U
static Value object_define_getter(Function* f, Value self, u32 argc, const Value* argv) { return define_getter_or_setter(self, argv, false); }
//: Object.prototype.__defineSetter__(2) U
static Value object_define_setter(Function* f, Value self, u32 argc, const Value* argv) { return define_getter_or_setter(self, argv, true); }

static Value look_up_accessor(Value self, Value name, bool is_setter) {
  Value o = js_object_of(self);
  const Key key = js_key(name);
  for (; is_object(o); o = js_get_prototype(o)) {
    Descriptor d;
    if (get_own_property(o, key, &d)) return is_setter ? d.set : d.get;
  }
  return UNDEFINED;
}
//: Object.prototype.__lookupGetter__(1) UF
static Value object_lookup_getter(Function* f, Value self, u32 argc, const Value* argv) { return look_up_accessor(self, argv[0], false); }
//: Object.prototype.__lookupSetter__(1) UF
static Value object_lookup_setter(Function* f, Value self, u32 argc, const Value* argv) { return look_up_accessor(self, argv[0], true); }

//: Object.fromEntries(1) O
static Value object_from_entries(Function* f, Value self, u32 argc, const Value* argv) {
  if (is_nullish(argv[0])) js_type_error("Object.fromEntries requires an iterable");
  const Value result = js_plain();
  Iterator it;
  js_iterate(&it, argv[0]);
  for (Value entry; (entry = js_step(&it)) != HOLE;) {
    if (!is_object(entry)) js_type_error("Iterator value is not an entry object");
    const Value name = js_elem(entry, integer(0)), value = js_elem(entry, integer(1));
    js_define(result, js_key(name), value, P_PLAIN);
  }
  return result;
}

//: Object.groupBy(2) O
static Value object_group_by(Function* f, Value self, u32 argc, const Value* argv) {
  if (is_nullish(argv[0])) js_type_error("Object.groupBy requires an iterable");
  if (!is_callable(argv[1])) not_callable(argv[1], 0);
  const Value result = object(object_new(shape_of_proto(JS_NULL), 4));
  Iterator it;
  js_iterate(&it, argv[0]);
  double index = 0;
  for (Value item; (item = js_step(&it)) != HOLE;) {
    const Key key = js_key(js_call(argv[1], UNDEFINED, 2, (Value[]){ item, number(index++) }));
    Descriptor d;
    Value group;
    if (get_own_property(result, key, &d)) group = d.value;
    else js_define(result, key, group = js_array(0, NULL), P_PLAIN);
    array_push(ARR(group), item);
  }
  return result;
}

// Whether IsArray is true, which looks through proxies.
static bool is_array_value(Value v) {
  while (is_kind(v, K_PROXY)) v = proxy_target(v);  //? PROXY
  return is_array(v) && !(OBJ(v)->cell.flags & ARRAY_ARGUMENTS);
}

//: Object.prototype.toString(0) S
static Value object_to_string(Function* f, Value self, u32 argc, const Value* argv) {
  if (is_nullish(self)) return string(str_latin(self == JS_NULL ? "[object Null]" : "[object Undefined]", self == JS_NULL ? 13 : 18));
  const Value o = js_object_of(self);
  const char* name = "Object";
  if (is_array_value(o)) name = "Array";
  else if (is_array(o)) name = "Arguments";
  else if (is_callable(o)) name = "Function";
  else if (is_kind(o, K_ERROR)) name = "Error";
  else if (is_kind(o, K_DATE)) name = "Date";
  else if (is_kind(o, K_REGEXP)) name = "RegExp";
  else if (is_kind(o, K_BOXED)) { const Value v = ((Boxed*)OBJ(o))->value; name = is_string(v) ? "String" : is_bool(v) ? "Boolean" : is_number(v) ? "Number" : "Object"; }
  const Value tag = js_get(o, SYM_toStringTag);
  Builder b = { 0 };
  build_text(&b, "[object ");
  if (is_string(tag)) build_str(&b, STR(tag)); else build_text(&b, name);
  build_text(&b, "]");
  return string(build_end(&b));
}
//: Object.prototype.valueOf(0) *
static Value object_value_of(Function* f, Value self, u32 argc, const Value* argv) { return js_object_of(self); }

// What the host compares lists with, which must look without running any of the program.

//: __inkIsProxy(1) B
static Value host_is_proxy(Function* f, Value self, u32 argc, const Value* argv) { return boolean(is_kind(argv[0], K_PROXY)); }

// The element at an index, if the array itself holds one as data.
static bool own_element(Value array, u32 index, Value* out) {
  const Array* a = ARR(array);
  if (likely(index < a->obj.cell.length && a->items->items[index] != HOLE)) { *out = a->items->items[index]; return true; }
  Descriptor d;
  if (!get_own_property(array, js_key(number(index)), &d) || !(d.has & D_VALUE)) return false;
  *out = d.value;
  return true;
}
//: __inkIsDenseArray(1) B
static Value host_is_dense(Function* f, Value self, u32 argc, const Value* argv) {
  if (!has_length(argv[0])) return JS_FALSE;
  Value item;
  for (u32 i = 0; i < ARR(argv[0])->obj.cell.length; i++) if (!own_element(argv[0], i, &item)) return JS_FALSE;
  return JS_TRUE;
}
// Whether reading anything in this value, at any depth, only gives data. Gives up on what is too deep or too large,
// and so on cycles, and on functions that something has looked into.
static bool plain_data(Value v, u32 depth, u32* left) {
  if (!is_object(v)) return true;
  Obj* o = OBJ(v);
  if (depth == 64 || !(*left)--) return false;
  const Value proto = o->shape->proto;
  if (o->cell.kind == K_FUNCTION) return proto == S->protos[PROTO_FUNCTION] && !o->shape->cell.length && !(o->cell.flags & FUNCTION_REVEALED);
  if (o->cell.kind != K_OBJECT && o->cell.kind != K_ARRAY) return false;
  if (proto != JS_NULL && proto != S->protos[PROTO_OBJECT] && proto != S->protos[PROTO_ARRAY]) return false;
  for (u32 i = 0; i < o->shape->cell.length; i++) {
    const Prop p = o->shape->props->items[i];
    const Value value = *slot(o, i);
    if (p.flags & P_ACCESSOR || ((p.key == A_toString || p.key == A_valueOf || p.key == SYM_toPrimitive) && is_function(value))) return false;
    if (!plain_data(value, depth + 1, left)) return false;
  }
  if (o->cell.kind == K_ARRAY) for (u32 i = 0; i < o->cell.length; i++) if (!plain_data(((Array*)o)->items->items[i], depth + 1, left)) return false;
  return true;
}
//: __inkIsPlainData(1) B
static Value host_is_plain(Function* f, Value self, u32 argc, const Value* argv) {
  u32 left = 4096;
  return boolean(plain_data(argv[0], 0, &left));
}
// Whether two elements' properties look the same to native code, which gets no functions, children or refs.
// Only says so of objects made alike, as those that one place in a component makes are.
//: __inkSameProps(2) B
static Value host_same_props(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_kind(argv[0], K_OBJECT) || !is_kind(argv[1], K_OBJECT)) return JS_FALSE;
  Obj *const before = OBJ(argv[0]), *const after = OBJ(argv[1]);
  const Shape* s = before->shape;
  if (after->shape != s) return JS_FALSE;
  for (u32 i = 0; i < s->cell.length; i++) {
    const Prop p = s->props->items[i];
    if (p.key == A_children || p.key == A_ref) continue;
    const Value a = *slot(before, i), b = *slot(after, i);
    if (p.flags & P_ACCESSOR || (a != b && !(is_function(a) && is_function(b)) && !js_same(a, b))) return JS_FALSE;
  }
  return JS_TRUE;
}
//: __inkSameArrayRange(5) B
static Value host_same_range(Function* f, Value self, u32 argc, const Value* argv) {
  const u32 earlier = to_int32(js_number(argv[1])), later = to_int32(js_number(argv[3])), count = to_int32(js_number(argv[4]));
  const Value before = argv[0], after = argv[2];
  if ((u64)earlier + count > 0xffffffffu || (u64)later + count > 0xffffffffu || !has_length(before) || !has_length(after)) return JS_FALSE;
  for (u32 i = 0; i < count; i++) {
    Value a, b;
    if (!own_element(before, earlier + i, &a) || !own_element(after, later + i, &b) || (a != b && !js_same(a, b))) return JS_FALSE;
  }
  return JS_TRUE;
}
