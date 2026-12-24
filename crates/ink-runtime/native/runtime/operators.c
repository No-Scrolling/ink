// What compiled code calls for the parts of the language that are not one instruction.

// Runs in every turn of a loop, so that the host can stop a program that never returns.
INLINE void js_poll(void) { js_enter(); }

// For tests: stops a program at a value of a kind that the compiler did not expect. The bits are those of `T` in ../lower.ts.
__attribute__((noinline)) static void js_expect(Value v, u32 kinds) {
  u32 kind = 0;
  if (is_number(v)) {
    const double d = to_double(v);
    // An int can be held as one, which has no -0.
    kind = d == (i32)d && !(d == 0 && signbit(d)) ? 8 | 16 : 16;
  } else switch (tag(v)) {
    case T_UNDEFINED: kind = v == UNDEFINED ? 1 : 0; break;
    case T_NULL: kind = 2; break;
    case T_BOOL: kind = 4; break;
    case T_STRING: kind = 32; break;
    case T_SYMBOL: kind = 64; break;
    case T_BIGINT: kind = 128; break;
    default: kind = is_kind(v, K_ARRAY) ? OBJ(v)->cell.flags & ARRAY_ARGUMENTS ? 1024 : 256 : is_kind(v, K_FUNCTION) ? 512 : 1024;
  }
  if (kind & kinds) return;
  fprintf(stderr, "js_expect: a value of kind %u where the compiler expected %u\n", kind, kinds);
#if __has_feature(address_sanitizer)
  void __sanitizer_print_stack_trace(void);
  __sanitizer_print_stack_trace();
#endif
  __builtin_trap();
}

static Value js_cell(Value v) {
  Box* box = gc_alloc(sizeof(Box), K_CELL);
  box->value = v;
  return object(box);
}

// Numbers

INLINE bool js_true_number(double d) { return d < 0 || d > 0; }
// Rounds halves up, and keeps the sign of zero.
static double js_round(double d) {
  const double down = floor(d);
  return copysign(d - down >= 0.5 ? down + 1 : down, d);
}
static double js_min(double a, double b) { return isnan(a) || isnan(b) ? NAN : a < b || (a == b && signbit(a)) ? a : b; }
static double js_max(double a, double b) { return isnan(a) || isnan(b) ? NAN : a > b || (a == b && !signbit(a)) ? a : b; }

static bool js_lt(Value a, Value b) { return is_number(a) && is_number(b) ? to_double(a) < to_double(b) : js_less(a, b, false, false); }
static bool js_gt(Value a, Value b) { return is_number(a) && is_number(b) ? to_double(a) > to_double(b) : js_less(b, a, true, false); }
static bool js_le(Value a, Value b) { return is_number(a) && is_number(b) ? to_double(a) <= to_double(b) : js_less(a, b, false, true); }
static bool js_ge(Value a, Value b) { return is_number(a) && is_number(b) ? to_double(a) >= to_double(b) : js_less(b, a, true, true); }

// The same with a number on the left.
static bool js_below(double a, Value b) { return is_number(b) ? a < to_double(b) : js_less(number(a), b, false, false); }
static bool js_above(double a, Value b) { return is_number(b) ? a > to_double(b) : js_less(b, number(a), true, false); }
static bool js_at_most(double a, Value b) { return is_number(b) ? a <= to_double(b) : js_less(number(a), b, false, true); }
static bool js_at_least(double a, Value b) { return is_number(b) ? a >= to_double(b) : js_less(b, number(a), true, true); }
static bool js_below_length(double a, Value v) { return likely(has_length(v)) ? a < ARR(v)->obj.cell.length : js_below(a, js_length(v)); }
static bool js_is_plain(Value v) { return v == JS_NULL || (is_object(v) && !is_callable(v)); }

// Strings

static Value js_join(Value a, Value b) { return string(str_concat(STR(a), STR(b))); }

static Value js_concat(u32 count, Value* parts) {
  if (count == 2) { Str* first = js_string(parts[0]); return string(str_concat(first, js_string(parts[1]))); }
  u64 length = 0;
  bool wide = false;
  for (u32 i = 0; i < count; i++) {
    Str* s = js_string(parts[i]);
    parts[i] = string(s);
    length += s->cell.length;
    wide |= s->cell.flags & STR_WIDE;
  }
  // Text that a template adds to again and again grows in place, as it does with `+=`.
  Str* const first = STR(parts[0]);
  if (first->cell.length >= 256 && first->cell.length >= length / 2) return string(str_concat(first, STR(js_concat(count - 1, parts + 1))));
  Str* s = str_alloc(length < UINT32_MAX ? (u32)length : UINT32_MAX, wide);
  for (u32 i = 0, at = 0; i < count; at += STR(parts[i++])->cell.length) copy_units(s, at, STR(parts[i]), 0, STR(parts[i])->cell.length);
  return string(s);
}

static Value js_template(u32 site, u32 count, const Key* cooked, const Key* raw) {
  if (S->sites[site]) return S->sites[site];
  Array *strings = array_new(count), *raws = array_new(count);
  for (u32 i = 0; i < count; i++) {
    array_push(strings, cooked[i] ? ATOM_VALUE(cooked[i]) : UNDEFINED);
    array_push(raws, ATOM_VALUE(raw[i]));
  }
  js_define(object(strings), A_raw, object_seal_as(object(raws), true), 0);
  object_seal_as(object(strings), true);
  return S->sites[site] = object(strings);
}

// For a `switch` over strings: the number of a string that is some property's name, or 0.
static Key js_known_key(Value v) {
  if (!is_string(v)) return 0;
  Str* s = STR(v);
  if (s->atom) return s->atom;
  for (Key key = S->atom_table[str_hash(s) & S->atom_mask]; key; key = ATOM(key).next) if (str_equal(STR(ATOM(key).value), s)) return s->atom = key;
  return 0;
}

// Calls

#define ARGUMENTS(...) (Value[FEWEST_ARGUMENTS]){ __VA_ARGS__ }
// Calls with a few arguments leave room for the fewest a function may read.
INLINE Value call_short(Value callee, Value self, u32 argc, const Value* argv) {
  js_enter();
  const FunctionInfo* info;
  Function* f = NULL;
  if (likely(is_kind(callee, K_FUNCTION))) { f = FUNCTION(callee); info = f->info; }
  else if (is_builtin(callee)) info = &builtins[(u32)callee];
  else return js_call(callee, self, argc, argv);
  return likely(info->parameters <= FEWEST_ARGUMENTS) ? info->code(f, self, argc, argv) : call_padded(info, f, self, argc, argv);
}
static Value js_run0(Value f) { return call_short(f, UNDEFINED, 0, ARGUMENTS(UNDEFINED, UNDEFINED, UNDEFINED, UNDEFINED)); }
static Value js_run1(Value f, Value a) { return call_short(f, UNDEFINED, 1, ARGUMENTS(a, UNDEFINED, UNDEFINED, UNDEFINED)); }
static Value js_run2(Value f, Value a, Value b) { return call_short(f, UNDEFINED, 2, ARGUMENTS(a, b, UNDEFINED, UNDEFINED)); }
static Value js_run3(Value f, Value a, Value b, Value c) { return call_short(f, UNDEFINED, 3, ARGUMENTS(a, b, c, UNDEFINED)); }

static Value js_call_list(Value f, Value self, Value list) { return js_call(f, self, ARR(list)->obj.cell.length, ARR(list)->items->items); }

INLINE Value read_method(Value target, Key key) {
  const Value at = is_string(target) ? S->protos[PROTO_STRING] : target;
  if (likely(is_object(at))) {
    Obj* o = OBJ(at);
    const CacheEntry* c = CACHE_AT(o->shape, key);
    if (unlikely(c->shape != o->shape || (c->key & ~BUILTIN_KEY) != key)) c = look_up(o, key);
    if (likely(c && !(c->key & ACCESSOR_KEY) && !c->absent)) return *cached_slot(o, c);
  }
  return get_slow(target, key, target, true);
}
INLINE Value find_method(Value target, Key key) {
  const Value method = read_method(target, key);
  if (unlikely(!is_callable(method))) not_callable(method, key);
  return method;
}
static Value js_invoke0(Value o, Key key) { return call_short(find_method(o, key), o, 0, ARGUMENTS(UNDEFINED, UNDEFINED, UNDEFINED, UNDEFINED)); }
static Value js_invoke1(Value o, Key key, Value a) { return call_short(find_method(o, key), o, 1, ARGUMENTS(a, UNDEFINED, UNDEFINED, UNDEFINED)); }
static Value js_invoke2(Value o, Key key, Value a, Value b) { return call_short(find_method(o, key), o, 2, ARGUMENTS(a, b, UNDEFINED, UNDEFINED)); }
static Value js_invoke3(Value o, Key key, Value a, Value b, Value c) { return call_short(find_method(o, key), o, 3, ARGUMENTS(a, b, c, UNDEFINED)); }
static Value js_invoke(Value o, Key key, u32 argc, const Value* argv) { return js_call(find_method(o, key), o, argc, argv); }

// A method that is read before its arguments, which could replace it. If there is none, this is a symbol that
// names it for the error, which comes after the arguments.
static Value js_method(Value o, Key key) {
  const Value method = read_method(o, key);
  return is_callable(method) ? method : SYMBOL(key);
}
static Value js_apply1(Value f, Value self, Value a) { return call_short(f, self, 1, ARGUMENTS(a, UNDEFINED, UNDEFINED, UNDEFINED)); }
static Value js_apply2(Value f, Value self, Value a, Value b) { return call_short(f, self, 2, ARGUMENTS(a, b, UNDEFINED, UNDEFINED)); }
static Value js_apply3(Value f, Value self, Value a, Value b, Value c) { return call_short(f, self, 3, ARGUMENTS(a, b, c, UNDEFINED)); }

// Built-in functions that the compiler knows are being called.
static Value js_builtin0(Code code) { return code(NULL, UNDEFINED, 0, ARGUMENTS(UNDEFINED, UNDEFINED, UNDEFINED, UNDEFINED)); }
static Value js_builtin1(Code code, Value a) { return code(NULL, UNDEFINED, 1, ARGUMENTS(a, UNDEFINED, UNDEFINED, UNDEFINED)); }
static Value js_builtin2(Code code, Value a, Value b) { return code(NULL, UNDEFINED, 2, ARGUMENTS(a, b, UNDEFINED, UNDEFINED)); }
static Value js_builtin3(Code code, Value a, Value b, Value c) { return code(NULL, UNDEFINED, 3, ARGUMENTS(a, b, c, UNDEFINED)); }

static Value js_new(Value callee, u32 argc, const Value* argv) { return js_construct(callee, argc, argv, callee); }
static Value js_new0(Value f) { return js_new(f, 0, NULL); }
static Value js_new1(Value f, Value a) { return js_new(f, 1, ARGUMENTS(a)); }
static Value js_new2(Value f, Value a, Value b) { return js_new(f, 2, ARGUMENTS(a, b)); }

static Value js_rest(u32 argc, const Value* argv, u32 from) { return argc > from ? js_array(argc - from, argv + from) : js_array(0, NULL); }

static Value js_arguments(u32 argc, const Value* argv) {
  const Value list = js_array(argc, argv);
  OBJ(list)->shape = S->plain[PROTO_OBJECT];
  js_define(list, SYM_iterator, js_get(S->protos[PROTO_ARRAY], SYM_iterator), P_WRITABLE | P_CONFIGURABLE);
  js_define(list, A_length, integer(argc), P_WRITABLE | P_CONFIGURABLE);
  OBJ(list)->cell.flags |= ARRAY_ARGUMENTS;
  return list;
}

// Constructors

static Value js_this(Value self) {
  if (unlikely(self == HOLE)) js_error(PROTO_REFERENCE_ERROR, "Must call super constructor before accessing 'this' or returning from derived constructor");
  return self;
}
static Value js_constructed(Value result, Value self) {
  if (is_object(result)) return result;
  if (!is_undefined(result)) js_type_error("Derived constructors may only return object or undefined");
  return js_this(self);
}
static void js_super_once(Value self) { if (self != HOLE) js_error(PROTO_REFERENCE_ERROR, "Super constructor may only be called once"); }

// Members

static Value js_plain(void) { return object(object_new(S->plain[PROTO_OBJECT], 4)); }

static Value js_get_private(Value o, Key key) {
  Found found;
  if (!is_object(o) || !own_property(OBJ(o), key, &found)) js_type_error("Cannot read private member from an object whose class did not declare it");
  if (!(found.flags & P_ACCESSOR)) return found.value;
  if (is_undefined(GETTER(found.value))) js_type_error("Private accessor was defined without a getter");
  return js_call0(GETTER(found.value), o);
}
static void js_set_private(Value o, Key key, Value value) {
  Found found;
  if (!is_object(o) || !own_property(OBJ(o), key, &found)) js_type_error("Cannot write private member to an object whose class did not declare it");
  if (found.flags & P_ACCESSOR && !is_undefined(SETTER(found.value))) { js_call1(SETTER(found.value), o, value); return; }
  if (!(found.flags & P_WRITABLE)) js_type_error("Private member is not writable");
  *slot(OBJ(o), shape_find(OBJ(o)->shape, key)) = value;
}

static bool js_has_private(Value o, Key key) {
  Found found;
  if (!is_object(o)) js_type_error("Cannot use 'in' operator to search for a private member in a primitive");
  return own_property(OBJ(o), key, &found);
}
// Gives an object made by a class one of its fields.
static void js_add_field(Value target, Key key, Value value) {
  Obj* o = OBJ(target);
  CacheEntry* c = cached(o, key);
  if (likely(c && c->absent)) { add_absent(o, c, value); return; }
  if (is_private(key)) { add_private(target, key, value, P_WRITABLE); return; }
  if (is_closed(o) && !js_has_own(target, key)) js_type_error("Cannot define property, object is not extensible");
  js_define(target, key, value, P_PLAIN);
}
static void add_private(Value target, Key key, Value value, u32 flags) {
  Found found;
  if (own_property(OBJ(target), key, &found)) js_type_error("Cannot initialize a private member twice on the same object");
  if (is_closed(OBJ(target))) js_type_error("Cannot define private member, object is not extensible");
  add_property(OBJ(target), key, value, flags);
}
static void js_add_method(Value target, Key key, Value method) { add_private(target, key, method, 0); }
static void js_add_accessor(Value target, Key key, Value getter, Value setter) { add_private(target, key, object(accessor_pair(getter, setter)), P_ACCESSOR); }
static void js_check_static(Key key) { if (key == A_prototype) js_type_error("Classes may not have a static member named 'prototype'"); }

// The key of a property that is read and then written, which turns into a name only once.
static Value js_name_once(Value target, Value key) {
  if (likely(!is_object(key))) return key;
  if (is_nullish(target)) nullish_error(target, 0, "Cannot read properties of");
  return key_value(js_key(key));
}

static bool js_remove(Value o, Key key) {
  if (!js_delete(o, key)) js_type_error("Cannot delete property");
  return true;
}

static void js_check_object(Value v) { if (is_nullish(v)) js_type_error("Cannot destructure a value that is undefined or null"); }

// Copies own enumerable properties, leaving out those that `without` lists.
static void copy_one(Value to, Key key, Value value) { js_define(to, key, value, P_PLAIN); }
static void copy_properties(Value to, Value from, const Without* without) {
  if (is_string(from)) from = js_object_of(from);
  if (is_object(from)) each_own(from, KEYS_STRINGS | KEYS_SYMBOLS, without, to, copy_one);
}
// Spreading into an empty literal can take the whole shape, which then stays shared.
static bool clone_into(Value to, Value from) {
  Obj* o = OBJ(to);
  if (o->shape != S->plain[PROTO_OBJECT] || o->cell.kind != K_OBJECT || !is_steady(from)) return false;
  Obj* source = OBJ(from);
  Shape* s = source->shape;
  const u32 count = s->cell.length;
  if (s->proto != S->protos[PROTO_OBJECT]) return false;
  for (u32 i = 0; i < count; i++) if (s->props->items[i].flags != P_PLAIN || is_private(s->props->items[i].key)) return false;
  object_reserve(o, count);
  for (u32 i = 0; i < count; i++) *slot(o, i) = *slot(source, i);
  o->shape = s;
  return true;
}
static void js_spread(Value to, Value from) { if (!clone_into(to, from)) copy_properties(to, from, NULL); }
static Value js_rest_of(Value from, u32 count, const Key* without) {
  js_check_object(from);
  const Value rest = js_plain();
  copy_properties(rest, from, &(Without){ count, without });
  return rest;
}

static Value function_name(Key key) {
  if (!is_symbol_key(key)) return ATOM_VALUE(key);
  if (is_private(key) || is_undefined(ATOM_VALUE(key))) return EMPTY_STRING;
  Builder b = { 0 };
  build_text(&b, "[");
  build_str(&b, STR(ATOM_VALUE(key)));
  build_text(&b, "]");
  return string(build_end(&b));
}
// Names a function after a computed key.
static void js_name(Value f, Key key, int accessor) {
  if (!is_kind(f, K_FUNCTION)) return;
  // A class can have a member called `name`.
  const i32 own = shape_find(OBJ(f)->shape, A_name);
  if (own >= 0 && *slot(OBJ(f), own) != EMPTY_STRING) return;
  Value name = function_name(key);
  if (accessor) name = string(str_concat(str_latin(accessor == 1 ? "get " : "set ", 4), STR(name)));
  js_define(f, A_name, name, P_CONFIGURABLE);
}

// `for (key in object)`: the names first, each checked again before its turn.
static Value js_enumerate(Value v) {
  Array* all = array_new(8);
  if (is_nullish(v)) return object(all);
  if (!is_object(v) && !is_string(v)) return object(all);
  if (is_string(v)) return js_own_keys(v, KEYS_STRINGS | KEYS_ENUMERABLE);
  bool first = true;
  for (Value at = v; is_object(at); at = js_get_prototype(at), first = false) {
    // Most objects inherit nothing that this would list.
    const Value keys = js_own_keys(at, KEYS_STRINGS | KEYS_ENUMERABLE);
    if (first) { all = ARR(keys); continue; }
    for (u32 i = 0; i < ARR(keys)->obj.cell.length; i++) {
      const Value key = ARR(keys)->items->items[i];
      bool seen = false;
      for (Value before = v; before != at && !seen; before = js_get_prototype(before)) seen = js_has_own(before, js_atom(key));
      if (!seen) array_push(all, key);
    }
  }
  return object(all);
}
static Value js_next_key(Value keys, u32* at, Value object) {
  while (*at < ARR(keys)->obj.cell.length) {
    const Value key = ARR(keys)->items->items[(*at)++];
    if (!is_object(object) || js_has(object, js_atom(key))) return key;
  }
  return HOLE;
}

// Globals

static Value js_global_or_undefined(Key key) { return js_get(S->global, key); }
static Value js_global(Key key) {
  const Value v = js_get(S->global, key);
  if (is_undefined(v) && !js_has(S->global, key)) js_undeclared(key);
  return v;
}
static void js_set_global(Key key, Value v) {
  if (!js_has(S->global, key)) js_undeclared(key);
  js_set(S->global, key, v);
}
