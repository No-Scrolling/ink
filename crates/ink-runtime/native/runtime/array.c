// Arrays. Elements are in one vector, and a hole is an element nobody has set.

#define MOST_ELEMENTS (1u << 26)

static Array* array_new(u32 capacity) {
  Array* a = (Array*)object_alloc(sizeof(Array), K_ARRAY, PROTO_ARRAY);
  a->items = vector_new(capacity < 4 ? 4 : capacity);
  return a;
}

static Value js_array(u32 count, const Value* items) {
  Array* a = array_new(count);
  a->obj.cell.length = count;
  if (count) memcpy(a->items->items, items, count * 8);
  return object(a);
}

static void array_reserve(Array* a, u32 capacity) {
  if (capacity <= a->items->cell.length) return;
  if (capacity > MOST_ELEMENTS) js_error(PROTO_RANGE_ERROR, "Invalid array length");
  Vector* items = vector_replace(capacity + capacity / 2 + 4, a->items);
  memcpy(items->items, a->items->items, a->obj.cell.length * 8);
  a->items = items;
}

static void array_push(Array* a, Value v) {
  const u32 length = a->obj.cell.length;
  if (unlikely(length == a->items->cell.length)) array_reserve(a, length + 1);
  a->items->items[length] = v;
  a->obj.cell.length = length + 1;
}

static void array_resize(Array* a, u32 length) {
  const u32 old = a->obj.cell.length;
  if (length > old) {
    array_reserve(a, length);
    for (u32 i = old; i < length; i++) a->items->items[i] = HOLE;
  } else for (u32 i = length; i < old; i++) a->items->items[i] = UNDEFINED;
  a->obj.cell.length = length;
}

static void array_set(Array* a, u32 index, Value v) {
  if (index >= a->obj.cell.length) array_resize(a, index + 1);
  a->items->items[index] = v;
}

static void array_vacate(Array* a, u32 index) {
  if (index >= a->obj.cell.length) array_resize(a, index + 1);
  a->items->items[index] = HOLE;
}

static u32 array_like_length(Value v) {
  const double length = length_of(v);
  if (length > MOST_ELEMENTS) js_error(PROTO_RANGE_ERROR, "Invalid array length");
  return length;
}

// An array whose length is that of its elements, which a function's `arguments` can lose.
INLINE bool has_length(Value v) { return is_array(v) && !(OBJ(v)->cell.flags & ARRAY_ARGUMENTS); }

static Value js_length(Value v) {
  if (likely(has_length(v))) return integer(ARR(v)->obj.cell.length);
  if (is_string(v)) return integer(STR(v)->cell.length);
  return js_get(v, A_length);
}

// An array that is nothing but its elements: no properties, the usual prototype, and not frozen.
INLINE bool plain_array(Value v) { return is_array(v) && OBJ(v)->shape == S->plain[PROTO_ARRAY] && !(OBJ(v)->cell.flags & ~ARRAY_TRIMMED); }

// An array whose elements can be read where they are, with undefined for a hole: it has no other properties, and
// neither does what it inherits have an index for a name. It may be frozen.
static bool readable_array(Value v) {
  if (!has_length(v)) return false;
  const Shape* s = OBJ(v)->shape;
  return s == S->plain[PROTO_ARRAY] ? movable_array(v) : !s->cell.length && s->proto == S->protos[PROTO_ARRAY] && !S->indexed;
}
// Puts `count` elements of an array that is readable at the end of one that is plain.
static void array_copy(Array* a, const Array* from, u32 start, u32 count) {
  const u32 length = a->obj.cell.length;
  if (count > a->items->cell.length - length) {
    if (length + count > MOST_ELEMENTS) js_error(PROTO_RANGE_ERROR, "Invalid array length");
    Vector* items = vector_replace(length + count + 4, a->items);
    memcpy(items->items, a->items->items, length * 8);
    a->items = items;
  }
  memcpy(a->items->items + length, from->items->items + start, (size_t)count * 8);
  a->obj.cell.length = length + count;
}

// Where the items of an array of `count` items are. They stay there for as long as nothing adds any.
static Value* js_slots(Value v, u32 count) {
  if (!is_array(v) || ARR(v)->obj.cell.length < count) js_type_error("Not an array of memo slots");
  return ARR(v)->items->items;
}

// One whose elements can be moved about, and its holes too, because nothing it inherits has an index for a name.
static bool movable_array(Value v) {
  if (!plain_array(v)) return false;
  for (Value at = S->protos[PROTO_ARRAY]; is_object(at); at = OBJ(at)->shape->proto) {
    const Shape* s = OBJ(at)->shape;
    if (OBJ(at)->cell.kind != K_OBJECT) return false;
    if (S->indexed) for (u32 i = 0; i < s->cell.length; i++) if (ATOM(s->props->items[i].key).index != NOT_INDEX) return false;
  }
  return true;
}

// Taking elements off the start of a long array moves the start instead of the rest. The header of the vector
// goes where the last of them was, and until the array next grows the collector finds the whole through it.
#define FEWEST_LEFT 64
static void array_trim(Array* a, u32 count) {
  const Cell header = a->items->cell;
  Value* items = a->items->items;
  for (u32 i = 0; i < count; i++) items[i] = UNDEFINED;
  a->items = (Vector*)(items + count - 1);
  a->items->cell = header;
  a->items->cell.length -= count;
  a->obj.cell.length -= count;
  a->obj.cell.flags |= ARRAY_TRIMMED;
}

static double length_of(Value v) {
  if (likely(has_length(v))) return OBJ(v)->cell.length;
  const double length = to_integer(js_get(v, A_length));
  return length > 9007199254740991.0 ? 9007199254740991.0 : length > 0 ? length : 0;
}

// The key of an index, or 0 when no property anywhere has that name. An atom lasts as long as the
// program, so looking through `{ length: n }` must not make one for each index.
static Key index_key(Value o, double i) {
  if (OBJ(o)->cell.kind == K_OBJECT && OBJ(o)->shape->proto == S->protos[PROTO_OBJECT]) return S->indexed ? js_known_key(string(number_text(i))) : 0;
  return js_key(number(i));
}

// `Get`, for an object.
static Value get_at(Value o, double i) {
  if (is_kind(o, K_TYPED)) return i < typed_length(OBJ(o)) ? typed_get(OBJ(o), i) : UNDEFINED;  //? TYPED
  if (likely(is_array(o)) && i < OBJ(o)->cell.length) {
    const Value v = ARR(o)->items->items[(u32)i];
    if (likely(v != HOLE)) return v;
  }
  const Key key = index_key(o, i);
  return key ? js_get(o, key) : UNDEFINED;
}

// The element at an index, or HOLE when there is no such property.
static Value get_present(Value o, double i) {
  if (is_kind(o, K_TYPED)) return i < typed_length(OBJ(o)) ? typed_get(OBJ(o), i) : HOLE;  //? TYPED
  if (likely(is_array(o)) && i < OBJ(o)->cell.length) {
    const Value v = ARR(o)->items->items[(u32)i];
    if (likely(v != HOLE)) return v;
  }
  const Key key = index_key(o, i);
  return key && js_has(o, key) ? js_get(o, key) : HOLE;
}

static void set_at(Value o, double i, Value v) {
  if (is_kind(o, K_TYPED)) { typed_set(OBJ(o), i, v); return; }  //? TYPED
  if (likely(plain_array(o)) && i < OBJ(o)->cell.length && ARR(o)->items->items[(u32)i] != HOLE) ARR(o)->items->items[(u32)i] = v;
  else js_set(o, js_key(number(i)), v);
}

static void delete_at(Value o, double i) { js_remove(o, js_key(number(i))); }

// Sets an element as `set_at` does, or deletes it when `v` is HOLE.
static void put_at(Value o, double i, Value v) {
  if (v == HOLE) delete_at(o, i);
  else set_at(o, i, v);
}

// `CreateDataPropertyOrThrow`.
static void create_at(Value o, double i, Value v) {
  if (is_kind(o, K_TYPED)) { typed_set(OBJ(o), i, v); return; }  //? TYPED
  if (likely(plain_array(o))) {
    Array* a = ARR(o);
    if (i == a->obj.cell.length) { array_push(a, v); return; }
    if (i < a->obj.cell.length) { a->items->items[(u32)i] = v; return; }
  }
  const Key key = js_key(number(i));
  Found found;
  if (OBJ(o)->cell.kind != K_PROXY && (own_property(OBJ(o), key, &found) ? !(found.flags & P_CONFIGURABLE) : is_closed(OBJ(o)))) js_type_error("Cannot add property to this object");
  js_define(o, key, v, P_PLAIN);
}

static void set_length(Value o, double length) { js_set(o, A_length, number(length)); }

// A new array of `length` holes, for results that only ever are plain arrays.
static Value array_sized(double length) {
  if (length > MOST_ELEMENTS) js_error(PROTO_RANGE_ERROR, "Invalid array length");
  const Value a = js_array(0, NULL);
  array_resize(ARR(a), length);
  return a;
}

static bool js_is_array(Value v) {
  if (is_kind(v, K_PROXY)) {  //? PROXY
    if (((Proxy*)OBJ(v))->handler == JS_NULL) js_type_error("Cannot perform 'IsArray' on a proxy that has been revoked");  //? PROXY
    return js_is_array(((Proxy*)OBJ(v))->target);  //? PROXY
  }  //? PROXY
  return is_array(v) && !(OBJ(v)->cell.flags & ARRAY_ARGUMENTS);
}

// The constructor of what `map` and the like put their results in, or undefined for a plain array.
static Value array_species(Value o) {
  if (!js_is_array(o)) return UNDEFINED;
  Value made = js_get(o, A_constructor);
  if (is_object(made)) {
    made = js_get(made, SYM_species);
    if (made == JS_NULL) made = UNDEFINED;
  }
  return is_kind(made, K_FUNCTION) && FUNCTION(made)->info->code == array_construct ? UNDEFINED : made;
}
// `ArraySpeciesCreate`.
static Value species_create(Value o, double length) {
  const Value made = array_species(o);
  return is_undefined(made) ? array_sized(length) : js_construct(made, 1, ARGUMENTS(number(length)), made);
}

static void check_callable(Value f) { if (!is_callable(f)) not_callable(f, 0); }

// An index counted from either end, between 0 and `length`.
static double relative_index(Value v, double length, double otherwise) {
  if (is_undefined(v)) return otherwise;
  const double i = to_integer(v);
  return i < 0 ? (length + i > 0 ? length + i : 0) : i < length ? i : length;
}

// Array

//: new Array(1) ARRAY
static Value array_construct(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = js_take_new_target();
  Value a;
  if (argc == 1 && is_number(argv[0])) {
    const double length = to_double(argv[0]);
    if (length != (u32)length) js_error(PROTO_RANGE_ERROR, "Invalid array length");
    a = js_array(0, NULL);
    array_resize(ARR(a), length);
  } else a = js_array(argc, argv);
  if (self == HOLE && !is_undefined(target)) OBJ(a)->shape = shape_for(target, PROTO_ARRAY);
  return a;
}

//= Symbol.isConcatSpreadable @isConcatSpreadable

//: Array.isArray(1) B
static Value array_is_array(Function* f, Value self, u32 argc, const Value* argv) { return boolean(js_is_array(argv[0])); }

// What `from` and `of` fill: an object made by the constructor they were called on, or an array.
static Value made_by(Value constructor, double length, bool sized) {
  if (!is_constructor(constructor) || (is_kind(constructor, K_FUNCTION) && FUNCTION(constructor)->info->code == array_construct)) return array_sized(sized ? length : 0);
  return js_construct(constructor, sized, ARGUMENTS(number(length)), constructor);
}

//: Array.of(0) *
static Value array_of(Function* f, Value self, u32 argc, const Value* argv) {
  const Value a = made_by(self, argc, true);
  for (u32 i = 0; i < argc; i++) create_at(a, i, argv[i]);
  set_length(a, argc);
  return a;
}

static Value from_async_body(Function* f, Value self, u32 argc, const Value* argv) {
  const Value items = argv[0], map = argv[1];
  if (!is_undefined(map)) check_callable(map);
  if (is_nullish(items)) js_type_error("Array.fromAsync requires an array-like object");
  double k = 0;
  Value a;
  Value method = js_get(items, SYM_asyncIterator);
  const bool waits = !is_nullish(method);
  if (!waits) method = js_get(items, SYM_iterator);
  if (!is_nullish(method)) {
    (void)PROTO_ASYNC_ITERATOR; // So that closing the iterator waits for it.
    a = made_by(self, 0, false);
    Iterator it;
    open_async_with(&it, items, method, waits);
    open_iterator(&it);
    for (Value v; (v = js_step_async(&it)) != HOLE; k++) {
      if (!is_undefined(map)) v = js_await(call_short(map, argv[2], 2, ARGUMENTS(v, number(k), UNDEFINED, UNDEFINED)));
      create_at(a, k, v);
    }
  } else {
    const Value o = js_object_of(items);
    const double length = length_of(o);
    a = made_by(self, length, true);
    for (; k < length; k++) {
      Value v = js_await(get_at(o, k));
      if (!is_undefined(map)) v = js_await(call_short(map, argv[2], 2, ARGUMENTS(v, number(k), UNDEFINED, UNDEFINED)));
      create_at(a, k, v);
    }
  }
  set_length(a, k);
  return a;
}
static const BodyInfo from_async_info = { { start_async, 0, 3, 1, F_ASYNC }, from_async_body };
//: Array.fromAsync(1) O
static Value array_from_async(Function* f, Value self, u32 argc, const Value* argv) { return run_async(&from_async_info, self, argc, argv); }

//: Array.from(1) *
static Value array_from(Function* f, Value self, u32 argc, const Value* argv) {
  const Value items = argv[0], map = argv[1];
  if (!is_undefined(map)) check_callable(map);
  if (is_nullish(items)) js_type_error("Array.from requires an array-like object");
  Iterator it = { 0 };
  Value method = UNDEFINED;
  const bool direct = is_array(items) && plain_iterable(items);
  if (!direct) method = js_get(items, SYM_iterator);
  double k = 0;
  Value a;
  if (direct || !is_nullish(method)) {
    a = made_by(self, 0, false);
    if (direct && is_undefined(map) && plain_array(a)) { js_append_all(a, items); return a; }
    if (direct) js_iterate(&it, items);
    else {
      check_callable(method);
      it.source = js_call0(method, items);
      if (!is_object(it.source)) js_type_error("Result of the Symbol.iterator method is not an object");
      it.next = js_get(it.source, A_next);
      open_iterator(&it);
    }
    for (Value v; (v = js_step(&it)) != HOLE; k++) {
      if (!is_undefined(map)) v = call_short(map, argv[2], 2, ARGUMENTS(v, number(k), UNDEFINED, UNDEFINED));
      create_at(a, k, v);
    }
  } else {
    const Value o = js_object_of(items);
    const double length = length_of(o);
    a = made_by(self, length, true);
    for (; k < length; k++) {
      Value v = get_at(o, k);
      if (!is_undefined(map)) v = call_short(map, argv[2], 2, ARGUMENTS(v, number(k), UNDEFINED, UNDEFINED));
      create_at(a, k, v);
    }
  }
  set_length(a, k);
  return a;
}

// Array.prototype

//: Array.prototype.push(1) D
static Value array_push_all(Function* f, Value self, u32 argc, const Value* argv) {
  if (likely(plain_array(self))) {
    for (u32 i = 0; i < argc; i++) array_push(ARR(self), argv[i]);
    return integer(OBJ(self)->cell.length);
  }
  const Value o = js_object_of(self);
  double length = length_of(o);
  if (length + argc > 9007199254740991.0) js_type_error("Invalid array length");
  for (u32 i = 0; i < argc; i++) set_at(o, length++, argv[i]);
  set_length(o, length);
  return number(length);
}

//: Array.prototype.pop(0) *
static Value array_pop(Function* f, Value self, u32 argc, const Value* argv) {
  if (likely(plain_array(self))) {
    Array* a = ARR(self);
    const u32 length = a->obj.cell.length;
    if (!length) return UNDEFINED;
    const Value v = a->items->items[length - 1];
    if (likely(v != HOLE)) { array_resize(a, length - 1); return v; }
  }
  const Value o = js_object_of(self);
  const double length = length_of(o);
  if (!length) { set_length(o, 0); return UNDEFINED; }
  const Value v = get_at(o, length - 1);
  delete_at(o, length - 1);
  set_length(o, length - 1);
  return v;
}

// `splice`, on which `shift` and `unshift` are built: replaces `skip` elements at `start`.
static void splice_elements(Value o, double length, double start, double skip, u32 count, const Value* items) {
  const double end = length - skip + count;
  if (end > 9007199254740991.0) js_type_error("Invalid array length");
  if (likely(end <= MOST_ELEMENTS && movable_array(o) && OBJ(o)->cell.length == length)) {
    Array* a = ARR(o);
    if (!start && skip > count && length - skip > FEWEST_LEFT) {
      array_trim(a, skip - count);
      if (count) memcpy(a->items->items, items, count * 8);
      return;
    }
    if (end > length) array_resize(a, end);
    memmove(a->items->items + (u32)start + count, a->items->items + (u32)(start + skip), (size_t)(length - start - skip) * 8);
    if (count) memcpy(a->items->items + (u32)start, items, count * 8);
    if (end < length) array_resize(a, end);
    return;
  }
  if (count < skip) {
    for (double k = start; k < length - skip; k++) put_at(o, k + count, get_present(o, k + skip));
    for (double k = length; k > end; k--) delete_at(o, k - 1);
  } else if (count > skip) {
    for (double k = length - skip; k > start; k--) put_at(o, k + count - 1, get_present(o, k + skip - 1));
  }
  for (u32 i = 0; i < count; i++) set_at(o, start + i, items[i]);
  set_length(o, end);
}

//: Array.prototype.shift(0) *
static Value array_shift(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const double length = length_of(o);
  if (!length) { set_length(o, 0); return UNDEFINED; }
  const Value first = get_at(o, 0);
  splice_elements(o, length, 0, 1, 0, NULL);
  return first;
}

//: Array.prototype.unshift(1) D
static Value array_unshift(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const double length = length_of(o);
  if (argc) splice_elements(o, length, 0, 0, argc, argv);
  else set_length(o, length);
  return number(length + argc);
}

//: Array.prototype.splice(2) AO
static Value array_splice(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const double length = length_of(o), start = relative_index(argv[0], length, 0);
  double skip = argc == 0 ? 0 : length - start;
  if (argc > 1) {
    const double wanted = to_integer(argv[1]);
    skip = wanted < 0 ? 0 : wanted < skip ? wanted : skip;
  }
  const u32 count = argc > 2 ? argc - 2 : 0;
  if (length - skip + count > 9007199254740991.0) js_type_error("Invalid array length");
  const Value removed = species_create(o, skip);
  for (double k = 0; k < skip; k++) {
    const Value v = get_present(o, start + k);
    if (v != HOLE) create_at(removed, k, v);
  }
  set_length(removed, skip);
  splice_elements(o, length, start, skip, count, argv + 2);
  return removed;
}

//: Array.prototype.toSpliced(2) A
static Value array_to_spliced(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const double length = length_of(o), start = relative_index(argv[0], length, 0);
  double skip = argc == 0 ? 0 : length - start;
  if (argc > 1) {
    const double wanted = to_integer(argv[1]);
    skip = wanted < 0 ? 0 : wanted < skip ? wanted : skip;
  }
  const u32 count = argc > 2 ? argc - 2 : 0;
  const double end = length - skip + count;
  if (end > 9007199254740991.0) js_type_error("Invalid array length");
  const Value a = array_sized(end);
  double to = 0;
  for (; to < start; to++) create_at(a, to, get_at(o, to));
  for (u32 i = 0; i < count; i++) create_at(a, to++, argv[2 + i]);
  for (double from = start + skip; to < end; from++) create_at(a, to++, get_at(o, from));
  return a;
}

//: Array.prototype.slice(2) AO
static Value array_slice(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const double length = length_of(o), start = relative_index(argv[0], length, 0), end = relative_index(argv[1], length, length);
  const double count = end > start ? end - start : 0;
  const Value made = array_species(o);
  if (is_undefined(made) && readable_array(o) && start + count <= OBJ(o)->cell.length) {
    Array* const copy = array_new(count);
    array_copy(copy, ARR(o), start, count);
    return object(copy);
  }
  const Value a = is_undefined(made) ? array_sized(count) : js_construct(made, 1, ARGUMENTS(number(count)), made);
  for (double k = 0; k < count; k++) {
    const Value v = get_present(o, start + k);
    if (v != HOLE) create_at(a, k, v);
  }
  set_length(a, count);
  return a;
}

//: Array.prototype.concat(1) AO
static Value array_concat(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const Value a = species_create(o, 0);
  double to = 0;
  for (u32 i = 0; i <= argc; i++) {
    const Value item = i ? argv[i - 1] : o;
    // `Array.prototype.concat(...lists)` starts from the prototype, which the standard makes an empty array.
    if (item == S->protos[PROTO_ARRAY]) continue;
    bool spread = false;
    if (is_object(item)) {
      const Value wanted = js_get(item, SYM_isConcatSpreadable);
      spread = is_undefined(wanted) ? js_is_array(item) : js_truthy(wanted);
    }
    if (!spread) {
      if (to >= 9007199254740991.0) js_type_error("Invalid array length");
      create_at(a, to++, item);
      continue;
    }
    if (likely(readable_array(item) && plain_array(a) && a != item && to == OBJ(a)->cell.length)) {
      array_copy(ARR(a), ARR(item), 0, OBJ(item)->cell.length);
      to += OBJ(item)->cell.length;
      continue;
    }
    const double length = length_of(item);
    if (to + length > 9007199254740991.0) js_type_error("Invalid array length");
    for (double k = 0; k < length; k++, to++) {
      const Value v = get_present(item, k);
      if (v != HOLE) create_at(a, to, v);
    }
  }
  set_length(a, to);
  return a;
}

// The methods that call a function for each element.
enum { EACH_FOR, EACH_MAP, EACH_FILTER, EACH_SOME, EACH_EVERY, EACH_FIND, EACH_FIND_INDEX, EACH_FIND_LAST, EACH_FIND_LAST_INDEX };

static Value array_each(Value self, const Value* argv, u32 mode) {
  const Value o = js_object_of(self);
  const double length = length_of(o);
  check_callable(argv[0]);
  Value a = UNDEFINED;
  if (mode == EACH_MAP || mode == EACH_FILTER) a = species_create(o, mode == EACH_MAP ? length : 0);
  return each_element(o, length, argv, mode, a, mode >= EACH_FIND);
}

// `a` receives the results of `map` and `filter`. `all` visits indices with no element.
static Value each_element(Value o, double length, const Value* argv, u32 mode, Value a, bool all) {
  const Value call = argv[0];
  double kept = 0;
  for (double i = 0; i < length; i++) {
    const double k = mode >= EACH_FIND_LAST ? length - 1 - i : i;
    Value v;
    if (all) v = get_at(o, k);
    else if ((v = get_present(o, k)) == HOLE) continue;
    const Value result = call_short(call, argv[1], 3, ARGUMENTS(v, number(k), o, UNDEFINED));
    switch (mode) {
      case EACH_FOR: break;
      case EACH_MAP: create_at(a, k, result); break;
      case EACH_FILTER: if (js_truthy(result)) create_at(a, kept++, v); break;
      case EACH_SOME: if (js_truthy(result)) return JS_TRUE; break;
      case EACH_EVERY: if (!js_truthy(result)) return JS_FALSE; break;
      case EACH_FIND: case EACH_FIND_LAST: if (js_truthy(result)) return v; break;
      default: if (js_truthy(result)) return number(k);
    }
  }
  return mode == EACH_SOME ? JS_FALSE : mode == EACH_EVERY ? JS_TRUE : mode == EACH_FIND_INDEX || mode == EACH_FIND_LAST_INDEX ? integer(-1) : a;
}

//: Array.prototype.forEach(1) U
static Value array_for_each(Function* f, Value self, u32 argc, const Value* argv) { return array_each(self, argv, EACH_FOR); }
//: Array.prototype.map(1) AO
static Value array_map(Function* f, Value self, u32 argc, const Value* argv) { return array_each(self, argv, EACH_MAP); }
//: Array.prototype.filter(1) AO
static Value array_filter(Function* f, Value self, u32 argc, const Value* argv) { return array_each(self, argv, EACH_FILTER); }
//: Array.prototype.some(1) B
static Value array_some(Function* f, Value self, u32 argc, const Value* argv) { return array_each(self, argv, EACH_SOME); }
//: Array.prototype.every(1) B
static Value array_every(Function* f, Value self, u32 argc, const Value* argv) { return array_each(self, argv, EACH_EVERY); }
//: Array.prototype.find(1) *
static Value array_find(Function* f, Value self, u32 argc, const Value* argv) { return array_each(self, argv, EACH_FIND); }
//: Array.prototype.findIndex(1) D
static Value array_find_index(Function* f, Value self, u32 argc, const Value* argv) { return array_each(self, argv, EACH_FIND_INDEX); }
//: Array.prototype.findLast(1) *
static Value array_find_last(Function* f, Value self, u32 argc, const Value* argv) { return array_each(self, argv, EACH_FIND_LAST); }
//: Array.prototype.findLastIndex(1) D
static Value array_find_last_index(Function* f, Value self, u32 argc, const Value* argv) { return array_each(self, argv, EACH_FIND_LAST_INDEX); }

static Value reduce_elements(Value o, double length, u32 argc, const Value* argv, bool right, bool all) {
  const Value call = argv[0];
  check_callable(call);
  Value total = argc > 1 ? argv[1] : HOLE;
  for (double i = 0; i < length; i++) {
    const double k = right ? length - 1 - i : i;
    Value v = get_present(o, k);
    if (v == HOLE && !all) continue;
    if (v == HOLE) v = UNDEFINED;
    total = total == HOLE ? v : js_call(call, UNDEFINED, 4, ARGUMENTS(total, v, number(k), o));
  }
  if (total == HOLE) js_type_error("Reduce of empty array with no initial value");
  return total;
}
//: Array.prototype.reduce(1) *
static Value array_reduce(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  return reduce_elements(o, length_of(o), argc, argv, false, false);
}
//: Array.prototype.reduceRight(1) *
static Value array_reduce_right(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  return reduce_elements(o, length_of(o), argc, argv, true, false);
}

// `FlattenIntoArray`. Returns where the next element goes.
static double flatten(Value to, double at, Value from, double depth, Value map, Value map_this) {
  js_enter();
  const double length = length_of(from);
  for (double k = 0; k < length; k++) {
    Value v = get_present(from, k);
    if (v == HOLE) continue;
    if (!is_undefined(map)) v = call_short(map, map_this, 3, ARGUMENTS(v, number(k), from, UNDEFINED));
    if (depth > 0 && js_is_array(v)) at = flatten(to, at, v, depth - 1, UNDEFINED, UNDEFINED);
    else {
      if (at >= 9007199254740991.0) js_type_error("Invalid array length");
      create_at(to, at++, v);
    }
  }
  return at;
}
//: Array.prototype.flat(0) AO
static Value array_flat(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  length_of(o);
  const double depth = is_undefined(argv[0]) ? 1 : to_integer(argv[0]);
  const Value a = species_create(o, 0);
  flatten(a, 0, o, depth, UNDEFINED, UNDEFINED);
  return a;
}
//: Array.prototype.flatMap(1) AO
static Value array_flat_map(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  length_of(o);
  check_callable(argv[0]);
  const Value a = species_create(o, 0);
  flatten(a, 0, o, 1, argv[0], argv[1]);
  return a;
}

enum { SEARCH_FIRST, SEARCH_LAST, SEARCH_INCLUDES };

static Value search_elements(Value o, double length, u32 argc, const Value* argv, u32 mode) {
  const Value target = argv[0];
  double k = 0;
  if (length) {
    if (mode == SEARCH_LAST) {
      k = length - 1;
      if (argc > 1) {
        const double from = to_integer(argv[1]);
        k = from < 0 ? length + from : from < k ? from : k;
      }
    } else k = relative_index(argv[1], length, 0);
  } else k = mode == SEARCH_LAST ? -1 : 0;
  if (mode != SEARCH_LAST && readable_array(o) && !is_number(target) && !is_undefined(target)) {
    // Comparing runs nothing of the program. NaN and undefined, which the two modes treat apart, take the long way.
    const Array* a = ARR(o);
    const bool same = is_object(target) || !is_string(target) && !is_bigint(target);
    for (u32 i = k; i < a->obj.cell.length; i++) {
      const Value v = a->items->items[i];
      if (v == target || (!same && js_strict_equal(v, target))) return mode == SEARCH_INCLUDES ? JS_TRUE : integer(i);
    }
    return mode == SEARCH_INCLUDES ? JS_FALSE : integer(-1);
  }
  for (const double step = mode == SEARCH_LAST ? -1 : 1; k >= 0 && k < length; k += step) {
    if (mode == SEARCH_INCLUDES) { if (same_value(get_at(o, k), target, true)) return JS_TRUE; continue; }
    const Value v = get_present(o, k);
    if (v != HOLE && js_strict_equal(v, target)) return number(k);
  }
  return mode == SEARCH_INCLUDES ? JS_FALSE : integer(-1);
}
//: Array.prototype.indexOf(1) D
static Value array_index_of(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  return search_elements(o, length_of(o), argc, argv, SEARCH_FIRST);
}
//: Array.prototype.lastIndexOf(1) D
static Value array_last_index_of(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  return search_elements(o, length_of(o), argc, argv, SEARCH_LAST);
}
//: Array.prototype.includes(1) B
static Value array_includes(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  return search_elements(o, length_of(o), argc, argv, SEARCH_INCLUDES);
}

// `local` holds the locales and options of `toLocaleString`, or is NULL for `join`.
static Value join_elements(Value o, double length, Value given, const Value* local) {
  Str* separator = is_undefined(given) ? NULL : js_string(given);
  Builder b = { 0 };
  for (double i = 0; i < length; i++) {
    if (i) { if (separator) build_str(&b, separator); else build_unit(&b, ','); }
    Value v = get_at(o, i);
    if (is_nullish(v)) continue;
    if (local) v = js_call(find_method(v, A_toLocaleString), v, 2, local);  //? array_to_locale_string typed_to_locale_string
    build_str(&b, js_string(v));
  }
  return string(build_end(&b));
}
//: Array.prototype.join(1) S
static Value array_join(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  return join_elements(o, length_of(o), argv[0], NULL);
}
//: Array.prototype.toLocaleString(0) S
static Value array_to_locale_string(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  return join_elements(o, length_of(o), UNDEFINED, argv);
}
//: Array.prototype.toString(0) *
//: TypedArray.prototype.toString(0) *
static Value array_to_string(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self), join = js_get(o, A_join);
  return is_callable(join) ? js_call0(join, o) : object_to_string(NULL, o, 0, NULL);
}

//: Array.prototype.at(1) *
static Value array_at(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const double length = length_of(o);
  double k = to_integer(argv[0]);
  if (k < 0) k += length;
  return k >= 0 && k < length ? get_at(o, k) : UNDEFINED;
}

//: Array.prototype.with(2) A
static Value array_with(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const double length = length_of(o);
  double index = to_integer(argv[0]);
  if (index < 0) index += length;
  if (index < 0 || index >= length) js_error(PROTO_RANGE_ERROR, "Invalid index");
  const Value a = array_sized(length);
  for (double k = 0; k < length; k++) create_at(a, k, k == index ? argv[1] : get_at(o, k));
  return a;
}

//: Array.prototype.fill(1) *
static Value array_fill(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const double length = length_of(o), start = relative_index(argv[1], length, 0), end = relative_index(argv[2], length, length);
  if (plain_array(o) && OBJ(o)->cell.length == length) for (u32 k = start; k < end; k++) ARR(o)->items->items[k] = argv[0];
  else for (double k = start; k < end; k++) set_at(o, k, argv[0]);
  return o;
}

//: Array.prototype.copyWithin(2) *
static Value array_copy_within(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const double length = length_of(o);
  double to = relative_index(argv[0], length, 0), from = relative_index(argv[1], length, 0);
  const double end = relative_index(argv[2], length, length);
  double count = end - from < length - to ? end - from : length - to, step = 1;
  if (from < to && to < from + count) { step = -1; from += count - 1; to += count - 1; }
  for (; count > 0; count--, from += step, to += step) put_at(o, to, get_present(o, from));
  return o;
}

//: Array.prototype.reverse(0) *
static Value array_reverse(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const double length = length_of(o);
  if (movable_array(o)) {
    Value* items = ARR(o)->items->items;
    for (u32 i = 0, j = length; i + 1 < j; i++) { const Value v = items[i]; items[i] = items[--j]; items[j] = v; }
    return o;
  }
  for (double lower = 0; lower < floor(length / 2); lower++) {
    const double upper = length - 1 - lower;
    const Value low = get_present(o, lower), high = get_present(o, upper);
    if (high != HOLE) set_at(o, lower, high);
    else if (low != HOLE) delete_at(o, lower);
    if (low != HOLE) set_at(o, upper, low);
    else if (high != HOLE) delete_at(o, upper);
  }
  return o;
}

//: Array.prototype.toReversed(0) A
static Value array_to_reversed(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const double length = length_of(o);
  const Value a = array_sized(length);
  for (double k = 0; k < length; k++) create_at(a, k, get_at(o, length - 1 - k));
  return a;
}

// Sorting is a stable merge sort of its own: a comparison may throw, which must not leave the C
// library part of the way through.

// Entries are `stride` values. Without a comparison function the second is the text to order by.
static bool sorts_before(const Value* a, const Value* b, Value compare) {
  if (compare == HOLE) return typed_before(a[0], b[0]);  //? TYPED
  if (is_undefined(compare)) return str_compare(STR(a[1]), STR(b[1])) < 0;
  const Value result = call_short(compare, UNDEFINED, 2, ARGUMENTS(a[0], b[0], UNDEFINED, UNDEFINED));
  return (is_number(result) ? to_double(result) : js_number(result)) < 0;
}

static void merge_sort(Value* items, Value* spare, u32 count, u32 stride, Value compare) {
  if (count < 2) return;
  const u32 half = count / 2;
  Value* const middle = items + half * stride;
  merge_sort(items, spare, half, stride, compare);
  merge_sort(middle, spare, count - half, stride, compare);
  // Sorting what is already in order is common, and then takes one comparison a step.
  if (!sorts_before(middle, middle - stride, compare)) return;
  memcpy(spare, items, half * stride * 8);
  Value *left = spare, *right = middle, *to = items;
  Value* const left_end = spare + half * stride;
  Value* const right_end = items + count * stride;
  while (left < left_end && right < right_end) {
    Value** from = sorts_before(right, left, compare) ? &right : &left;
    memcpy(to, *from, stride * 8);
    *from += stride;
    to += stride;
  }
  memcpy(to, left, (left_end - left) * 8);
}

// Puts `count` values in order in place. Undefined ones go to the end without being compared.
static void sort_values(Value* values, u32 count, Value compare) {
  u32 defined = 0;
  for (u32 i = 0; i < count; i++) if (!is_undefined(values[i])) values[defined++] = values[i];
  for (u32 i = defined; i < count; i++) values[i] = UNDEFINED;
  if (defined < 2) return;
  const u32 stride = is_undefined(compare) ? 2 : 1;
  Vector* entries = vector_new(defined * stride);
  Vector* spare = vector_new(defined / 2 * stride);
  for (u32 i = 0; i < defined; i++) {
    entries->items[i * stride] = values[i];
    if (stride == 2) entries->items[i * 2 + 1] = string(js_string(values[i]));
  }
  merge_sort(entries->items, spare->items, defined, stride, compare);
  for (u32 i = 0; i < defined; i++) values[i] = entries->items[i * stride];
}

static void check_comparison(Value compare) { if (!is_undefined(compare)) check_callable(compare); }

//: Array.prototype.sort(1) *
static Value array_sort(Function* f, Value self, u32 argc, const Value* argv) {
  check_comparison(argv[0]);
  const Value o = js_object_of(self);
  const double length = length_of(o);
  // Sorted apart, so that a comparison that changes or throws finds the object as it was.
  const Value list = js_array(0, NULL);
  for (double k = 0; k < length; k++) {
    const Value v = get_present(o, k);
    if (v != HOLE) array_push(ARR(list), v);
  }
  const u32 count = ARR(list)->obj.cell.length;
  sort_values(ARR(list)->items->items, count, argv[0]);
  for (u32 k = 0; k < count; k++) set_at(o, k, ARR(list)->items->items[k]);
  for (double k = count; k < length; k++) delete_at(o, k);
  return o;
}

//: Array.prototype.toSorted(1) A
static Value array_to_sorted(Function* f, Value self, u32 argc, const Value* argv) {
  check_comparison(argv[0]);
  const Value o = js_object_of(self);
  const double length = length_of(o);
  const Value a = array_sized(length);
  for (double k = 0; k < length; k++) create_at(a, k, get_at(o, k));
  sort_values(ARR(a)->items->items, length, argv[0]);
  return a;
}

// Iterators over arrays. `values[0]` is what is being read, until the end of it.
enum { LIST_VALUES, LIST_KEYS, LIST_ENTRIES };

static Value array_iterator(Value self, u32 kind) {
  const Value source = js_object_of(self);
  Iter* it = iter_new(IT_ARRAY, 2, PROTO_ARRAY_ITERATOR);
  it->values[0] = source;
  it->values[1] = integer(kind);
  return object(it);
}
//: Array.prototype.values(0) O
//: Array.prototype[Symbol.iterator](0) O
static Value array_values(Function* f, Value self, u32 argc, const Value* argv) { return array_iterator(self, LIST_VALUES); }
//: Array.prototype.keys(0) O
static Value array_keys(Function* f, Value self, u32 argc, const Value* argv) { return array_iterator(self, LIST_KEYS); }
//: Array.prototype.entries(0) O
static Value array_entries(Function* f, Value self, u32 argc, const Value* argv) { return array_iterator(self, LIST_ENTRIES); }

// A typed array says how long it is without being asked for a property.
static double iterable_length(Value v) {
  if (is_kind(v, K_TYPED)) return typed_checked_length(v);  //? TYPED
  return length_of(v);
}

// The next value, or HOLE after the last.
static Value array_iterator_step(Iter* it) {
  const Value source = it->values[0];
  if (is_undefined(source)) return HOLE;
  const u32 index = it->at;
  if (index >= iterable_length(source)) { it->values[0] = UNDEFINED; return HOLE; }
  it->at++;
  const u32 kind = to_double(it->values[1]);
  if (kind == LIST_KEYS) return number(index);
  const Value v = js_elem(source, number(index));
  return kind == LIST_VALUES ? v : js_array(2, (Value[]){ number(index), v });
}

//: ARRAY_ITERATOR.next(0) O
static Value array_iterator_next(Function* f, Value self, u32 argc, const Value* argv) {
  const Value v = array_iterator_step(iter_of(self, IT_ARRAY));
  return iterator_result(v == HOLE ? UNDEFINED : v, v == HOLE);
}
//= ARRAY_ITERATOR[Symbol.toStringTag] "Array Iterator"

//: ITERATOR[Symbol.iterator](0) O
static Value iterator_self(Function* f, Value self, u32 argc, const Value* argv) { return self; }
