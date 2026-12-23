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
  Vector* items = vector_new(capacity + capacity / 2 + 4);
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
  if (is_array(v)) return ARR(v)->obj.cell.length;
  const double length = to_integer(js_get(v, A_length));
  if (length > MOST_ELEMENTS) js_error(PROTO_RANGE_ERROR, "Invalid array length");
  return length > 0 ? length : 0;
}

static Value js_length(Value v) {
  if (likely(is_array(v))) return integer(ARR(v)->obj.cell.length);
  if (is_string(v)) return integer(STR(v)->cell.length);
  return js_get(v, A_length);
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

//: Array.prototype.push(1) I
static Value array_push_all(Function* f, Value self, u32 argc, const Value* argv) {
  if (likely(is_array(self) && !is_closed(OBJ(self)) && !(OBJ(self)->cell.flags & ARRAY_ARGUMENTS))) {
    for (u32 i = 0; i < argc; i++) array_push(ARR(self), argv[i]);
    return integer(OBJ(self)->cell.length);
  }
  const Value o = js_object_of(self);
  double length = to_integer(js_get(o, A_length));
  for (u32 i = 0; i < argc; i++) js_set(o, js_key(number(length++)), argv[i]);
  js_set(o, A_length, number(length));
  return number(length);
}

//: Array.prototype.join(1) S
static Value array_join(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const u32 length = array_like_length(o);
  Str* separator = is_undefined(argv[0]) ? NULL : js_string(argv[0]);
  Builder b = { 0 };
  for (u32 i = 0; i < length; i++) {
    if (i) { if (separator) build_str(&b, separator); else build_unit(&b, ','); }
    const Value v = js_elem(o, integer(i));
    if (!is_nullish(v)) build_str(&b, js_string(v));
  }
  return string(build_end(&b));
}

//: Array.prototype.map(1) A
static Value array_map(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const u32 length = array_like_length(o);
  if (!is_callable(argv[0])) not_callable(argv[0], 0);
  Array* a = array_new(length);
  array_resize(a, length);
  for (u32 i = 0; i < length; i++) {
    Value v = is_array(o) && i < ARR(o)->obj.cell.length ? ARR(o)->items->items[i] : HOLE;
    if (v == HOLE) { if (!js_has(o, js_key(integer(i)))) continue; v = js_elem(o, integer(i)); }
    v = js_call(argv[0], argv[1], 3, (Value[]){ v, integer(i), o });
    array_set(a, i, v);
  }
  return object(a);
}

typedef struct ArrayIterator { Obj obj; Value source; } ArrayIterator;
enum { LIST_VALUES, LIST_KEYS, LIST_ENTRIES };

static Value array_iterator(Value self, u32 kind) {
  ArrayIterator* it = (ArrayIterator*)object_alloc(sizeof(ArrayIterator), K_ITERATOR, PROTO_ARRAY_ITERATOR);
  it->source = js_object_of(self);
  it->obj.cell.aux = kind;
  return object(it);
}
//: Array.prototype.values(0) O
//: Array.prototype[Symbol.iterator](0) O
static Value array_values(Function* f, Value self, u32 argc, const Value* argv) { return array_iterator(self, LIST_VALUES); }

//: ARRAY_ITERATOR.next(0) O
static Value array_iterator_next(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_kind(self, K_ITERATOR)) js_type_error("next method called on incompatible receiver");
  ArrayIterator* it = (ArrayIterator*)OBJ(self);
  if (is_undefined(it->source)) return iterator_result(UNDEFINED, true);
  const u32 index = it->obj.cell.length;
  if (index >= array_like_length(it->source)) { it->source = UNDEFINED; return iterator_result(UNDEFINED, true); }
  it->obj.cell.length++;
  if (it->obj.cell.aux == LIST_KEYS) return iterator_result(integer(index), false);
  const Value v = js_elem(it->source, integer(index));
  return iterator_result(it->obj.cell.aux == LIST_VALUES ? v : js_array(2, (Value[]){ integer(index), v }), false);
}

//: ITERATOR[Symbol.iterator](0) O
static Value iterator_self(Function* f, Value self, u32 argc, const Value* argv) { return self; }
