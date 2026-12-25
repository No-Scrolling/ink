// Map, Set and the collections that hold objects weakly. Entries are in a table in the order they
// were added, with a hash index beside them.

// `table` is a vector: what replaced it, its index, how many entries at the start are gone, then `stride`
// values for each entry, of which the first is the key. A key is HOLE when there is no entry. A table is
// never compacted in place: a new one replaces it, and whoever is part of the way through the old one follows.
typedef struct Collection { Obj obj; Vector* table; u32 used, live, stride; struct Collection* next_weak; } Collection;
#define TABLE_HEADER 3
#define TABLE_NEXT(t) ((t)->items[0])
#define TABLE_INDEX(t) ((u32*)((Bytes*)pointer((t)->items[1]))->bytes)
#define TABLE_GONE(t) ((t)->items[2])

INLINE u32 table_capacity(const Vector* t, u32 stride) { return (t->cell.length - TABLE_HEADER) / stride; }

INLINE u32 key_hash(Value key) {
  if (is_string(key)) return str_hash(STR(key));
  if (is_bigint(key)) return 0;  //? BIGINT
  // A whole number has nothing in its lower half.
  return ((key ^ key >> 32) * 0x9e3779b97f4a7c15ull) >> 32;
}

// The one form of a key that `SameValueZero` calls equal.
static Value map_key(Value key) {
  if (is_number(key)) {
    const double d = to_double(key);
    return d == 0 ? integer(0) : isnan(d) ? number(NAN) : key;
  }
  return key;
}

// The entry of a key, or NULL.
static Value* table_find(const Collection* c, Value key) {
  Vector* t = c->table;
  if (!t) return NULL;
  const u32* index = TABLE_INDEX(t);
  const u32 mask = table_capacity(t, c->stride) * 2 - 1;
  for (u32 at = key_hash(key) & mask; index[at]; at = (at + 1) & mask) {
    Value* entry = &t->items[TABLE_HEADER + (size_t)(index[at] - 1) * c->stride];
    if (entry[0] == key || (entry[0] != HOLE && js_strict_equal(entry[0], key))) return entry;
  }
  return NULL;
}

static void table_link(Collection* c, Value key, u32 entry) {
  u32* index = TABLE_INDEX(c->table);
  const u32 mask = table_capacity(c->table, c->stride) * 2 - 1;
  u32 at = key_hash(key) & mask;
  while (index[at]) at = (at + 1) & mask;
  index[at] = entry + 1;
}

// Moves to a new table with room for `capacity` entries, a power of two.
static void table_replace(Collection* c, u32 capacity) {
  if (capacity > MOST_ELEMENTS / 4) js_error(PROTO_RANGE_ERROR, "Collection maximum size exceeded");
  const u32 stride = c->stride;
  Vector* t = vector_replace(TABLE_HEADER + capacity * stride, c->table);
  Bytes* index = gc_alloc(sizeof(Bytes) + capacity * 8, K_BYTES);
  index->cell.length = capacity * 8;
  t->items[0] = UNDEFINED;
  t->items[1] = object(index);
  TABLE_GONE(t) = 0;
  for (u32 i = TABLE_HEADER; i < t->cell.length; i++) t->items[i] = HOLE;
  Vector* const old = c->table;
  c->table = t;
  u32 used = 0;
  if (old) {
    for (u32 i = 0; i < c->used; i++) {
      const Value* from = &old->items[TABLE_HEADER + (size_t)i * stride];
      if (from[0] == HOLE) continue;
      memcpy(&t->items[TABLE_HEADER + (size_t)used * stride], from, stride * 8);
      table_link(c, from[0], used++);
    }
    TABLE_NEXT(old) = object(t);
  }
  c->used = used;
}

static void table_set(Collection* c, Value key, Value value) {
  key = map_key(key);
  Value* entry = table_find(c, key);
  if (!entry) {
    const u32 capacity = c->table ? table_capacity(c->table, c->stride) : 0;
    if (c->used == capacity) table_replace(c, !capacity ? 4 : c->live >= capacity / 2 ? capacity * 2 : capacity);
    entry = &c->table->items[TABLE_HEADER + (size_t)c->used * c->stride];
    entry[0] = key;
    table_link(c, key, c->used++);
    c->live++;
  }
  if (c->stride == 2) entry[1] = value;
}

static bool table_delete(Collection* c, Value key) {
  Value* entry = table_find(c, map_key(key));
  if (!entry) return false;
  entry[0] = HOLE;
  if (c->stride == 2) entry[1] = UNDEFINED;
  c->live--;
  // So that taking the oldest entry again and again does not look at all that were taken before.
  Vector* t = c->table;
  while (TABLE_GONE(t) < c->used && t->items[TABLE_HEADER + TABLE_GONE(t) * c->stride] == HOLE) TABLE_GONE(t)++;
  return true;
}

// The next entry at or after `*at`, or NULL after the last.
static Value* table_next(Vector** table, u32* at, u32 stride) {
  Vector* t = *table;
  if (!t) return NULL;
  while (!is_undefined(TABLE_NEXT(t))) {
    u32 kept = 0;
    for (u32 i = 0; i < *at; i++) kept += t->items[TABLE_HEADER + (size_t)i * stride] != HOLE;
    *at = kept;
    *table = t = pointer(TABLE_NEXT(t));
  }
  if (*at < TABLE_GONE(t)) *at = TABLE_GONE(t);
  while (*at < table_capacity(t, stride)) {
    Value* entry = &t->items[TABLE_HEADER + (size_t)(*at)++ * stride];
    if (entry[0] != HOLE) return entry;
  }
  return NULL;
}

static Collection* collection_new(enum Kind kind, enum Proto proto, u32 stride) {
  Collection* c = (Collection*)object_alloc(sizeof(Collection), kind, proto);
  c->stride = stride;
  return c;
}

INLINE Collection* collection_of(Value v, enum Kind kind) {
  if (!is_kind(v, kind)) js_type_error("Method called on incompatible receiver");
  return (Collection*)OBJ(v);
}
#define MAP_OF(v) collection_of(v, K_MAP)
#define SET_OF(v) collection_of(v, K_SET)

static void mark_collection(Obj* o) {
  const Collection* c = (const Collection*)o;
  if (c->table) mark_cell(c->table);
}

// What `new Map(iterable)` and the like do with their argument. `add` is the built-in that the
// method usually is, which then need not be called.
static void collection_fill(Value target, Value iterable, Key method, Code add, bool pairs) {
  if (is_nullish(iterable)) return;
  const Value adder = js_get(target, method);
  if (!is_callable(adder)) js_type_error("The adder of a collection is not a function");
  const bool direct = is_kind(adder, K_FUNCTION) && FUNCTION(adder)->info->code == add;
  Iterator it;
  js_iterate(&it, iterable);
  for (Value v; (v = js_step(&it)) != HOLE;) {
    Value entry[2] = { v, UNDEFINED };
    if (pairs) {
      if (!is_object(v)) js_type_error("Iterator value is not an entry object");
      entry[0] = js_elem(v, integer(0));
      entry[1] = js_elem(v, integer(1));
    }
    if (direct) add(NULL, target, pairs ? 2 : 1, ARGUMENTS(entry[0], entry[1], UNDEFINED, UNDEFINED));
    else js_call(adder, target, pairs ? 2 : 1, ARGUMENTS(entry[0], entry[1], UNDEFINED, UNDEFINED));
  }
}

static Value construct_collection(Value self, Value iterable, enum Kind kind, enum Proto proto, Key method, Code add) {
  const Value target = js_take_new_target();
  if (self != HOLE) js_type_error("Constructor requires 'new'");
  Collection* c = collection_new(kind, proto, kind == K_MAP || kind == K_WEAKMAP ? 2 : 1);
  c->obj.shape = shape_for(target, proto);
  collection_fill(object(c), iterable, method, add, c->stride == 2);
  return object(c);
}

// Map

//: new Map(0) MAP
static Value map_construct(Function* f, Value self, u32 argc, const Value* argv) { return construct_collection(self, argv[0], K_MAP, PROTO_MAP, A_set, map_set); }
//= Map.prototype[Symbol.toStringTag] "Map"

//: Map.prototype.get(1) *
static Value map_get(Function* f, Value self, u32 argc, const Value* argv) {
  const Value* entry = table_find(MAP_OF(self), map_key(argv[0]));
  return entry ? entry[1] : UNDEFINED;
}
//: Map.prototype.has(1) B
static Value map_has(Function* f, Value self, u32 argc, const Value* argv) { return boolean(table_find(MAP_OF(self), map_key(argv[0])) != NULL); }
//: Map.prototype.set(2) *
static Value map_set(Function* f, Value self, u32 argc, const Value* argv) { table_set(MAP_OF(self), argv[0], argv[1]); return self; }
// `getOrInsert`, and with `computed` `getOrInsertComputed`.
static Value get_or_insert(Collection* c, Value key, Value given, bool computed) {
  if (computed && !is_callable(given)) not_callable(given, 0);
  key = map_key(key);
  Value* entry = table_find(c, key);
  if (entry) return entry[1];
  // The function may itself add the key, and then this replaces what it added.
  const Value value = computed ? js_call1(given, UNDEFINED, key) : given;
  table_set(c, key, value);
  return value;
}
//: Map.prototype.getOrInsert(2) *
static Value map_get_or_insert(Function* f, Value self, u32 argc, const Value* argv) { return get_or_insert(MAP_OF(self), argv[0], argv[1], false); }
//: Map.prototype.getOrInsertComputed(2) *
static Value map_get_or_compute(Function* f, Value self, u32 argc, const Value* argv) { return get_or_insert(MAP_OF(self), argv[0], argv[1], true); }
//: Map.prototype.delete(1) B
static Value map_delete(Function* f, Value self, u32 argc, const Value* argv) { return boolean(table_delete(MAP_OF(self), argv[0])); }
//: get Map.prototype.size(0) I
static Value map_size(Function* f, Value self, u32 argc, const Value* argv) { return integer(MAP_OF(self)->live); }

static Value collection_clear(Collection* c) {
  if (!c->table) return UNDEFINED;
  for (u32 i = 0; i < c->used; i++) {
    Value* entry = &c->table->items[TABLE_HEADER + (size_t)i * c->stride];
    entry[0] = HOLE;
    if (c->stride == 2) entry[1] = UNDEFINED;
  }
  c->live = 0;
  table_replace(c, 4);
  return UNDEFINED;
}
//: Map.prototype.clear(0) U
static Value map_clear(Function* f, Value self, u32 argc, const Value* argv) { return collection_clear(MAP_OF(self)); }

static Value collection_each(Collection* c, Value self, Value call, Value call_this) {
  if (!is_callable(call)) not_callable(call, 0);
  Vector* table = c->table;
  u32 at = 0;
  for (const Value* entry; (entry = table_next(&table, &at, c->stride));) {
    call_short(call, call_this, 3, ARGUMENTS(entry[c->stride - 1], entry[0], self, UNDEFINED));
  }
  return UNDEFINED;
}
//: Map.prototype.forEach(1) U
static Value map_for_each(Function* f, Value self, u32 argc, const Value* argv) { return collection_each(MAP_OF(self), self, argv[0], argv[1]); }

//: Map.groupBy(2) O
static Value map_group_by(Function* f, Value self, u32 argc, const Value* argv) {
  if (is_nullish(argv[0])) js_type_error("Map.groupBy requires an iterable");
  if (!is_callable(argv[1])) not_callable(argv[1], 0);
  Collection* map = collection_new(K_MAP, PROTO_MAP, 2);
  Iterator it;
  js_iterate(&it, argv[0]);
  double index = 0;
  for (Value v; (v = js_step(&it)) != HOLE; index++) {
    const Value key = map_key(call_short(argv[1], UNDEFINED, 2, ARGUMENTS(v, number(index), UNDEFINED, UNDEFINED)));
    const Value* entry = table_find(map, key);
    const Value group = entry ? entry[1] : js_array(0, NULL);
    if (!entry) table_set(map, key, group);
    array_push(ARR(group), v);
  }
  return object(map);
}

// Iterators. `values[0]` is the table, until the end of it.

static Value collection_iterator(const Collection* c, u32 type, enum Proto proto, u32 kind) {
  Iter* it = iter_new(type, 3, proto);
  if (c->table) it->values[0] = object(c->table);
  it->values[1] = integer(c->stride);
  it->values[2] = integer(kind);
  return object(it);
}

static Value table_iterator_step(Iter* it) {
  if (is_undefined(it->values[0])) return HOLE;
  Vector* table = pointer(it->values[0]);
  const u32 stride = to_double(it->values[1]), kind = to_double(it->values[2]);
  const Value* entry = table_next(&table, &it->at, stride);
  if (!entry) { it->values[0] = UNDEFINED; return HOLE; }
  it->values[0] = object(table);
  if (kind == LIST_ENTRIES) return js_array(2, (Value[]){ entry[0], entry[stride - 1] });
  return kind == LIST_KEYS ? entry[0] : entry[stride - 1];
}

static Value table_iterator_next(Value self, u32 type) {
  const Value v = table_iterator_step(iter_of(self, type));
  return iterator_result(v == HOLE ? UNDEFINED : v, v == HOLE);
}
//: MAP_ITERATOR.next(0) O
static Value map_iterator_next(Function* f, Value self, u32 argc, const Value* argv) { return table_iterator_next(self, IT_MAP); }
//= MAP_ITERATOR[Symbol.toStringTag] "Map Iterator"
//: SET_ITERATOR.next(0) O
static Value set_iterator_next(Function* f, Value self, u32 argc, const Value* argv) { return table_iterator_next(self, IT_SET); }
//= SET_ITERATOR[Symbol.toStringTag] "Set Iterator"

//: Map.prototype.entries(0) O
//: Map.prototype[Symbol.iterator](0) O
static Value map_entries(Function* f, Value self, u32 argc, const Value* argv) { return collection_iterator(MAP_OF(self), IT_MAP, PROTO_MAP_ITERATOR, LIST_ENTRIES); }
//: Map.prototype.keys(0) O
static Value map_keys(Function* f, Value self, u32 argc, const Value* argv) { return collection_iterator(MAP_OF(self), IT_MAP, PROTO_MAP_ITERATOR, LIST_KEYS); }
//: Map.prototype.values(0) O
static Value map_values(Function* f, Value self, u32 argc, const Value* argv) { return collection_iterator(MAP_OF(self), IT_MAP, PROTO_MAP_ITERATOR, LIST_VALUES); }

// Set

//: new Set(0) SET
static Value set_construct(Function* f, Value self, u32 argc, const Value* argv) { return construct_collection(self, argv[0], K_SET, PROTO_SET, A_add, set_add); }
//= Set.prototype[Symbol.toStringTag] "Set"

//: Set.prototype.add(1) *
static Value set_add(Function* f, Value self, u32 argc, const Value* argv) { table_set(SET_OF(self), argv[0], UNDEFINED); return self; }
//: Set.prototype.has(1) B
static Value set_has(Function* f, Value self, u32 argc, const Value* argv) { return boolean(table_find(SET_OF(self), map_key(argv[0])) != NULL); }
//: Set.prototype.delete(1) B
static Value set_delete(Function* f, Value self, u32 argc, const Value* argv) { return boolean(table_delete(SET_OF(self), argv[0])); }
//: get Set.prototype.size(0) I
static Value set_size(Function* f, Value self, u32 argc, const Value* argv) { return integer(SET_OF(self)->live); }
//: Set.prototype.clear(0) U
static Value set_clear(Function* f, Value self, u32 argc, const Value* argv) { return collection_clear(SET_OF(self)); }
//: Set.prototype.forEach(1) U
static Value set_for_each(Function* f, Value self, u32 argc, const Value* argv) { return collection_each(SET_OF(self), self, argv[0], argv[1]); }
//: Set.prototype.values(0) O
//: Set.prototype.keys(0) O
//: Set.prototype[Symbol.iterator](0) O
static Value set_values(Function* f, Value self, u32 argc, const Value* argv) { return collection_iterator(SET_OF(self), IT_SET, PROTO_SET_ITERATOR, LIST_VALUES); }
//: Set.prototype.entries(0) O
static Value set_entries(Function* f, Value self, u32 argc, const Value* argv) { return collection_iterator(SET_OF(self), IT_SET, PROTO_SET_ITERATOR, LIST_ENTRIES); }

// The methods that take another set, which need only look like one.

enum { SETS_UNION, SETS_INTERSECTION, SETS_DIFFERENCE, SETS_SYMMETRIC, SETS_SUBSET, SETS_SUPERSET, SETS_DISJOINT };

typedef struct SetLike { Value object, has, keys; double size; } SetLike;

static SetLike set_like(Value v) {
  if (!is_object(v)) js_type_error("Argument is not set-like");
  const double size = js_number(js_get(v, A_size));
  if (isnan(size)) js_type_error("The size of a set-like object is not a number");
  if (trunc(size) < 0) js_error(PROTO_RANGE_ERROR, "Invalid set size");
  SetLike other = { v, js_get(v, A_has), UNDEFINED, trunc(size) };
  if (!is_callable(other.has)) js_type_error("Argument is not set-like");
  other.keys = js_get(v, A_keys);
  if (!is_callable(other.keys)) js_type_error("Argument is not set-like");
  return other;
}

static bool set_like_has(const SetLike* other, Value v) { return js_truthy(js_call1(other->has, other->object, v)); }

static Value set_operation(Value self, Value argument, u32 mode) {
  Collection* const set = SET_OF(self);
  const SetLike other = set_like(argument);
  if (mode == SETS_SUBSET && set->live > other.size) return JS_FALSE;
  if (mode == SETS_SUPERSET && set->live < other.size) return JS_FALSE;
  const bool test = mode >= SETS_SUBSET;
  Collection* result = NULL;
  if (!test) {
    result = collection_new(K_SET, PROTO_SET, 1);
    if (mode != SETS_INTERSECTION) {
      Vector* table = set->table;
      u32 at = 0;
      for (const Value* entry; (entry = table_next(&table, &at, 1));) table_set(result, entry[0], UNDEFINED);
    }
  }
  const bool through_own = mode == SETS_SUBSET || ((mode == SETS_INTERSECTION || mode == SETS_DIFFERENCE || mode == SETS_DISJOINT) && set->live <= other.size);
  if (through_own) {
    // `difference` reads the copy, which the other's `has` cannot change.
    Collection* const read = mode == SETS_DIFFERENCE ? result : set;
    Vector* table = read->table;
    u32 at = 0;
    for (const Value* entry; (entry = table_next(&table, &at, 1));) {
      const Value v = entry[0];
      const bool found = set_like_has(&other, v);
      if (mode == SETS_SUBSET && !found) return JS_FALSE;
      if (mode == SETS_DISJOINT && found) return JS_FALSE;
      if (mode == SETS_INTERSECTION && found) table_set(result, v, UNDEFINED);
      if (mode == SETS_DIFFERENCE && found) table_delete(result, v);
    }
  } else {
    Iterator it = { 0 };
    it.source = js_call0(other.keys, other.object);
    if (!is_object(it.source)) js_type_error("The keys of a set-like object are not an iterator");
    it.next = js_get(it.source, A_next);
    if (!is_callable(it.next)) js_type_error("The keys of a set-like object are not an iterator");
    open_iterator(&it);
    for (Value v; (v = js_step(&it)) != HOLE;) {
      const bool own = table_find(set, map_key(v)) != NULL;
      if (mode == SETS_SUPERSET && !own) { js_close(&it); return JS_FALSE; }
      if (mode == SETS_DISJOINT && own) { js_close(&it); return JS_FALSE; }
      if (mode == SETS_UNION) table_set(result, v, UNDEFINED);
      if (mode == SETS_INTERSECTION && own) table_set(result, v, UNDEFINED);
      if (mode == SETS_DIFFERENCE) table_delete(result, v);
      if (mode == SETS_SYMMETRIC) {
        if (own) table_delete(result, v);
        else table_set(result, v, UNDEFINED);
      }
    }
  }
  return test ? JS_TRUE : object(result);
}
//: Set.prototype.union(1) O
static Value set_union(Function* f, Value self, u32 argc, const Value* argv) { return set_operation(self, argv[0], SETS_UNION); }
//: Set.prototype.intersection(1) O
static Value set_intersection(Function* f, Value self, u32 argc, const Value* argv) { return set_operation(self, argv[0], SETS_INTERSECTION); }
//: Set.prototype.difference(1) O
static Value set_difference(Function* f, Value self, u32 argc, const Value* argv) { return set_operation(self, argv[0], SETS_DIFFERENCE); }
//: Set.prototype.symmetricDifference(1) O
static Value set_symmetric_difference(Function* f, Value self, u32 argc, const Value* argv) { return set_operation(self, argv[0], SETS_SYMMETRIC); }
//: Set.prototype.isSubsetOf(1) B
static Value set_is_subset(Function* f, Value self, u32 argc, const Value* argv) { return set_operation(self, argv[0], SETS_SUBSET); }
//: Set.prototype.isSupersetOf(1) B
static Value set_is_superset(Function* f, Value self, u32 argc, const Value* argv) { return set_operation(self, argv[0], SETS_SUPERSET); }
//: Set.prototype.isDisjointFrom(1) B
static Value set_is_disjoint(Function* f, Value self, u32 argc, const Value* argv) { return set_operation(self, argv[0], SETS_DISJOINT); }
