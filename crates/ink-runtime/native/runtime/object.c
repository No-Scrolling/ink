// Atoms, shapes and properties.

#define ATOM(key) (S->atoms[key])
enum { KEYS_STRINGS = 1, KEYS_SYMBOLS = 2, KEYS_ENUMERABLE = 4 };

// Atoms

// The index a string names as a property key, or NOT_INDEX.
static u32 str_index(const Str* s) {
  const u32 length = s->cell.length;
  if (!length || length > 10) return NOT_INDEX;
  u64 index = 0;
  for (u32 i = 0; i < length; i++) {
    const u32 digit = str_at(s, i) - '0';
    if (digit > 9 || (digit == 0 && i == 0 && length > 1)) return NOT_INDEX;
    index = index * 10 + digit;
  }
  return index < NOT_INDEX ? (u32)index : NOT_INDEX;
}

static Key add_atom(Value v, u32 hash) {
  Key key = S->free_atom;
  if (key) S->free_atom = S->atoms[key].next;
  else if (S->atom_count >= S->atom_capacity) {
    S->atom_capacity = S->atom_capacity ? S->atom_capacity * 2 : 1024;
    S->atoms = realloc(S->atoms, S->atom_capacity * sizeof *S->atoms);
    if (!S->atoms) out_of_memory();
  }
  if (!key) key = S->atom_count++;
  S->atoms[key] = (Atom){ v, is_string(v) ? str_index(STR(v)) : NOT_INDEX, 0 };
  if (is_string(v)) {
    S->atoms[key].next = S->atom_table[hash & S->atom_mask];
    S->atom_table[hash & S->atom_mask] = key;
  }
  return key;
}

// Frees the names that no shape, string or stack has any more. Symbols stay.
static void forget_names(void) {
  for (u32 i = 0; i <= S->atom_mask; i++) {
    for (u32* link = &S->atom_table[i]; *link;) {
      const Key key = *link;
      Atom* atom = &S->atoms[key];
      if (is_marked(STR(atom->value))) { link = &atom->next; continue; }
      *link = atom->next;
      *atom = (Atom){ UNDEFINED, NOT_INDEX, S->free_atom };
      S->free_atom = key;
    }
  }
}

static void rehash_atoms(u32 size) {
  free(S->atom_table);
  S->atom_mask = size - 1;
  S->atom_table = calloc(size, sizeof *S->atom_table);
  if (!S->atom_table) out_of_memory();
  for (Key key = 1; key < S->atom_count; key++) {
    // A symbol's description can be a string too.
    if (S->atoms[key].next == NOT_INDEX || !is_string(S->atoms[key].value)) continue;
    u32* bucket = &S->atom_table[str_hash(STR(S->atoms[key].value)) & S->atom_mask];
    S->atoms[key].next = *bucket;
    *bucket = key;
  }
}

static Key js_atom(Value v) {
  if (is_symbol(v)) return (u32)v;
  Str* s = STR(v);
  if (s->atom) return s->atom;
  const u32 hash = str_hash(s);
  for (Key key = S->atom_table[hash & S->atom_mask]; key; key = S->atoms[key].next) {
    if (!str_equal(STR(S->atoms[key].value), s)) continue;
    return s->atom = key;
  }
  if (S->atom_count > S->atom_mask) rehash_atoms((S->atom_mask + 1) * 2);
  // An atom outlives the longer string this may be part of.
  if (s->cell.flags & STR_SLICE) {
    Str* copy = str_alloc(s->cell.length, s->cell.flags & STR_WIDE);
    memcpy(copy->chars, str_chars(s), (size_t)s->cell.length << (s->cell.flags & STR_WIDE));
    v = string(copy);
  }
  const Key key = add_atom(v, hash);
  return STR(v)->atom = s->atom = key;
}

static Value new_symbol(Value description) {
  const Key key = add_atom(UNDEFINED, 0);
  S->atoms[key].value = description;
  S->atoms[key].next = NOT_INDEX;
  return TAG(T_SYMBOL) | key;
}
INLINE bool is_symbol_key(Key key) { return S->atoms[key].next == NOT_INDEX; }
// The name of a class's `#name` is a symbol that no program can hold.
INLINE bool is_private(Key key) { return S->atoms[key].value == HOLE; }

static Value key_value(Key key) { return is_symbol_key(key) ? TAG(T_SYMBOL) | key : S->atoms[key].value; }

static Key js_key(Value v) {
  if (is_string(v) || is_symbol(v)) return js_atom(v);
  v = js_primitive(v, 2);
  return js_atom(is_symbol(v) ? v : string(js_string(v)));
}

// Shapes

static Shape* shape_new(Value proto) {
  Shape* s = gc_alloc(sizeof(Shape), K_SHAPE);
  s->proto = proto;
  return s;
}

static void index_add(Shape* s, Key key, u32 slot) {
  u32* table = (u32*)s->index->bytes;
  const u32 mask = s->index->cell.length / 4 - 1;
  u32 at = key * 0x9e3779b1u >> 7 & mask;
  while (table[at]) at = (at + 1) & mask;
  table[at] = slot + 1;
}

static void index_build(Shape* s, u32 count) {
  u32 size = 32;
  while (size < count * 2) size *= 2;
  Bytes* index = gc_alloc(sizeof(Bytes) + size * 4, K_BYTES);
  index->cell.length = size * 4;
  s->index = index;
  for (u32 i = 0; i < s->cell.length; i++) if (s->props->items[i].key) index_add(s, s->props->items[i].key, i);
}

// The slot of a property, or -1.
static i32 shape_find(Shape* s, Key key) {
  const u32 count = s->cell.length;
  if (count <= 8) {
    for (u32 i = 0; i < count; i++) if (s->props->items[i].key == key) return i;
    return -1;
  }
  if (!s->index) index_build(s, count);
  const u32* table = (u32*)s->index->bytes;
  const u32 mask = s->index->cell.length / 4 - 1;
  for (u32 at = key * 0x9e3779b1u >> 7 & mask; table[at]; at = (at + 1) & mask) {
    if (s->props->items[table[at] - 1].key == key) return table[at] - 1;
  }
  return -1;
}

static Props* props_new(u32 capacity) {
  const bool large = capacity > 0xffff;
  if (large) capacity = (capacity + PROPS_STEP - 1) & ~(PROPS_STEP - 1u);
  Props* props = gc_alloc(sizeof(Props) + (size_t)capacity * sizeof(Prop), K_PROPS);
  props->cell.flags = large ? PROPS_LARGE : 0;
  props->cell.aux = large ? capacity / PROPS_STEP : capacity;
  return props;
}
INLINE u32 props_room(const Props* props) { return props->cell.flags & PROPS_LARGE ? props->cell.aux * (u32)PROPS_STEP : props->cell.aux; }

static void props_push(Shape* s, Prop prop) {
  const u32 count = s->cell.length;
  Props* props = s->props;
  // Shapes along one line share their list, and only the longest may add to it.
  if (!props || props_room(props) == count || props->cell.length != count) {
    Props* larger = props_new(count < 4 ? 4 : count * 2);
    if (props) memcpy(larger->items, props->items, count * sizeof(Prop));
    s->props = props = larger;
  }
  props->items[count] = prop;
  props->cell.length = s->cell.length = count + 1;
}

static Shape* shape_unique(Shape* from) {
  Shape* s = shape_new(from->proto);
  s->cell.flags = SHAPE_UNIQUE | (from->cell.flags & SHAPE_CLOSED);
  const u32 count = from->cell.length;
  if (count) {
    s->props = props_new(count + 4);
    s->props->cell.length = s->cell.length = count;
    memcpy(s->props->items, from->props->items, count * sizeof(Prop));
  }
  return s;
}

// Shapes that follow another: each adds one property to it, or has another prototype.

static bool is_step(const Shape* s, const Shape* from, Value proto, Key key, u32 flags) {
  return s->proto == proto && (proto != from->proto || (s->added.key == key && s->added.flags == flags)) && s->cell.kind == K_SHAPE;
}
// Where a table has the step, or its place.
static Shape** step_place(const Shape* from, Value proto, Key key, u32 flags) {
  const Steps* steps = from->steps;
  u32 at = (proto == from->proto ? key * 8 + flags : (u32)(proto >> 4)) * 0x9e3779b1u >> 7 & steps->mask;
  while (steps->items[at] && !is_step(steps->items[at], from, proto, key, flags)) at = (at + 1) & steps->mask;
  return (Shape**)&steps->items[at];
}
static void index_steps(Shape* from) {
  u32 count = 0, size = 64;
  for (Shape* child = from->children; child; child = child->sibling) count++;
  while (size < count * 4) size *= 2;
  // This may collect, and leave fewer.
  Steps* steps = gc_alloc(sizeof(Steps) + (size_t)size * sizeof(Shape*), K_BYTES);
  steps->mask = size - 1;
  from->steps = steps;
  for (Shape* child = from->children; child; child = child->sibling, steps->count++) *step_place(from, child->proto, child->added.key, child->added.flags) = child;
}
#define MOST_WALKED 16
static Shape* find_step(Shape* from, Value proto, Key key, u32 flags) {
  if (from->steps) return *step_place(from, proto, key, flags);
  u32 walked = 0;
  for (Shape* child = from->children; child; child = child->sibling, walked++) if (is_step(child, from, proto, key, flags)) return child;
  if (walked > MOST_WALKED) index_steps(from);
  return NULL;
}
static void add_step(Shape* from, Shape* s) {
  s->sibling = from->children;
  from->children = s;
  if (!from->steps) return;
  if (++from->steps->count * 2 > from->steps->mask) index_steps(from);
  else *step_place(from, s->proto, s->added.key, s->added.flags) = s;
}

#define MOST_SHARED 64

static Shape* shape_add(Shape* from, Key key, u32 flags) {
  if (ATOM(key).index != NOT_INDEX) S->indexed = true;
  if (from->cell.flags & SHAPE_UNIQUE) {
    // Room for the index comes first, because there may be none.
    if (from->index && (from->cell.length + 1) * 2 > from->index->cell.length / 4) index_build(from, from->cell.length + 1);
    props_push(from, (Prop){ key, flags });
    if (from->index) index_add(from, key, from->cell.length - 1);
    return from;
  }
  Shape* step = find_step(from, from->proto, key, flags);
  if (step) return step;
  if (from->cell.length >= MOST_SHARED || from->cell.flags & SHAPE_CLOSED) return shape_add(shape_unique(from), key, flags);
  Shape* s = shape_new(from->proto);
  s->props = from->props;
  s->cell.length = from->cell.length;
  props_push(s, (Prop){ key, flags });
  s->added = (Prop){ key, flags };
  add_step(from, s);
  return s;
}

#define CACHE_AT(shape, key) ((CacheEntry*)S - 1 - ((uintptr_t)(shape) >> 4 ^ (key)) % CACHE_SIZE)

// Shapes of objects with this prototype and no properties start from one place. The cache has them
// with the prototype in place of a shape.
static Shape* shape_of_proto(Value proto) {
  if (proto == JS_NULL) return S->empty;
  CacheEntry* c = CACHE_AT(pointer(proto), 0);
  if (likely(c->shape == pointer(proto) && !c->key)) return (Shape*)c->holder;
  Shape* s = find_step(S->empty, proto, 0, 0);
  if (s) { *c = (CacheEntry){ .shape = pointer(proto), .holder = (Obj*)s }; return s; }
  s = shape_new(proto);
  add_step(S->empty, s);
  OBJ(proto)->cell.flags |= SHAPE_PROTO;
  return s;
}

static void flush_cache(void) { memset((u8*)S - CACHE_BYTES, 0, CACHE_BYTES); }
// Lookups through a prototype are cached, so changing which properties one has forgets them. What is cached is
// where a value is, so giving a property another value does not.
INLINE void touch(Obj* o) { if (unlikely(o->cell.flags & SHAPE_PROTO)) flush_cache(); }

static Shape* own_shape(Obj* o) {
  if (!(o->shape->cell.flags & SHAPE_UNIQUE)) o->shape = shape_unique(o->shape);
  touch(o);
  return o->shape;
}

// Objects

#define MOST_SLOTS 0xffff
INLINE Obj* object_new(Shape* shape, u32 slots) {
  Obj* o = gc_alloc(sizeof(Plain) + slots * 8, K_OBJECT);
  o->cell.aux = slots;
  o->shape = shape;
  return o;
}

INLINE Obj* object_alloc(size_t bytes, enum Kind kind, enum Proto proto) {
  Obj* o = gc_alloc(bytes, kind);
  o->shape = S->plain[proto];
  return o;
}

static Value object_of(u32 site, const Small* keys, u32 count) {
  Shape* shape = pointer(S->sites[site]);
  if (unlikely(!shape)) {
    shape = S->plain[PROTO_OBJECT];
    for (u32 i = 0; i < count; i++) shape = shape_add(shape, keys[i], P_PLAIN);
    S->sites[site] = object(shape);
  }
  // Room for a few more, or for a literal that starts empty.
  return object(object_new(shape, count < 4 ? 4 : count));
}

// The object of a literal in the program. Its values follow in order.
static Value js_object(u32 at) { return object_of(literals[at + 1], &literals[at + 2], literals[at]); }

// Objects that a constructor makes get room for as many properties as earlier ones came to have. The first shape
// of its prototype, which nothing was added to make, remembers how many.
#define MOST_ROOM 32
static u32 room_for(const Shape* first) { return first->added.key < 4 ? 4 : first->added.key; }
static void ask_for_room(Value proto, u32 count) {
  if (proto == JS_NULL || proto == S->protos[PROTO_OBJECT] || count > MOST_ROOM) return;
  Shape* first = shape_of_proto(proto);
  if (first->added.key < count) first->added.key = count;
}

static void add_property(Obj* o, Key key, Value v, u32 flags) {
  const u32 index = o->shape->cell.length;
  if (index >= o->cell.aux) {
    const u32 extra = index - o->cell.aux;
    ask_for_room(o->shape->proto, index + 1);
    if (!o->more || extra >= o->more->cell.length) {
      const u32 capacity = extra < 4 ? 4 : extra * 2;
      Vector* more = gc_alloc(sizeof(Vector) + capacity * 8, K_VECTOR);
      more->cell.length = capacity;
      if (o->more) memcpy(more->items, o->more->items, extra * 8);
      o->more = more;
    }
  }
  o->shape = shape_add(o->shape, key, flags);
  *slot(o, index) = v;
  touch(o);
}

// Adds a plain property that `c` says is absent.
static void add_absent(Obj* o, CacheEntry* c, Value v) {
  Shape *const from = o->shape, *const next = c->next;
  if (likely(next && next->cell.length <= o->cell.aux)) {
    o->shape = next;
    ((Plain*)o)->slots[next->cell.length - 1] = v;
    touch(o);
    return;
  }
  const Key key = c->key;
  add_property(o, key, v, P_PLAIN);
  if (c->shape == from && c->key == key && !(o->shape->cell.flags & SHAPE_UNIQUE)) c->next = o->shape;
}

INLINE Vector* vector_new(u32 length) {
  Vector* v = gc_alloc(sizeof(Vector) + (size_t)length * 8, K_VECTOR);
  v->cell.length = length;
  return v;
}

static Vector* vector_replace(u32 length, const Vector* old) {
  Vector* v = gc_replace(sizeof(Vector) + (size_t)length * 8, K_VECTOR, old);
  v->cell.length = length;
  return v;
}

// Room for `count` properties in an object that has none yet.
static void object_reserve(Obj* o, u32 count) {
  if (count <= o->cell.aux) return;
  Vector* more = vector_new(count - o->cell.aux);
  o->more = more;
}

// An accessor's value is a vector of its getter and setter.
#define GETTER(v) (((Vector*)pointer(v))->items[0])
#define SETTER(v) (((Vector*)pointer(v))->items[1])

// Properties that some kinds of object hold outside their shapes.

enum Exotic { EX_NONE, EX_VALUE, EX_ABSENT };
INLINE bool is_exotic(const Obj* o) { return o->cell.kind != K_OBJECT && o->cell.kind != K_ERROR; }

typedef struct Found { Value value; u32 flags; } Found;

static bool own_property(Obj* o, Key key, Found* found) {
  if (is_exotic(o)) {
    const enum Exotic e = exotic_get(o, key, &found->value, &found->flags);
    if (e != EX_NONE) return e == EX_VALUE;
  }
  const i32 at = shape_find(o->shape, key);
  if (at < 0) return false;
  *found = (Found){ *slot(o, at), o->shape->props->items[at].flags };
  return true;
}

// Methods that no one has read as a value are numbers. Reading one makes the function.
static Value reveal(Obj* holder, u32 at) {
  Value* place = slot(holder, at);
  if (is_builtin(*place)) *place = builtin_value((u32)*place);
  return *place;
}

static Value proto_of(Value v) {
  switch (tag(v)) {
    case T_STRING: return S->protos[PROTO_STRING];
    case T_BOOL: return S->protos[PROTO_BOOLEAN];
    case T_SYMBOL: return S->protos[PROTO_SYMBOL];
    case T_BIGINT: return S->protos[PROTO_BIGINT];  //? BIGINT
    case T_OBJECT: return v;
    case T_UNDEFINED: case T_NULL: return HOLE;
    default: return S->protos[PROTO_NUMBER];
  }
}

COLD __attribute__((noreturn)) static void nullish_error(Value v, Key key, const char* what) {
  Builder b = { 0 };
  build_text(&b, what);
  build_text(&b, v == JS_NULL ? " null" : " undefined");
  if (key) {
    build_text(&b, " (");
    build_str(&b, is_symbol_key(key) ? str_latin("a symbol", 8) : STR(S->atoms[key].value));
    build_text(&b, ")");
  }
  throw_text(PROTO_TYPE_ERROR, build_end(&b));
}

// Finds a property on an object or its prototypes. `raw` leaves a built-in method as its number.
static Value get_slow(Value v, Key key, Value receiver, bool raw) {
  Value at = proto_of(v);
  if (at == HOLE) nullish_error(v, key, "Cannot read properties of");
  if (is_string(v)) {
    Str* s = STR(v);
    if (key == A_length) return integer(s->cell.length);
    const u32 index = ATOM(key).index;
    if (index < s->cell.length) return string(str_char(str_at(s, index)));
  }
  for (; is_object(at); at = OBJ(at)->shape->proto) {
    Obj* o = OBJ(at);
    if (is_exotic(o)) {
      if (o->cell.kind == K_PROXY) return proxy_get(at, key, receiver);  //? PROXY
      Value value;
      u32 flags;
      const enum Exotic e = exotic_get(o, key, &value, &flags);
      if (e == EX_VALUE) return value;
      if (e == EX_ABSENT && o->cell.kind == K_TYPED) return UNDEFINED;
    }
    const i32 found = shape_find(o->shape, key);
    if (found < 0) continue;
    if (o->shape->props->items[found].flags & P_ACCESSOR) {
      const Value getter = GETTER(*slot(o, found));
      return is_undefined(getter) ? UNDEFINED : js_call0(getter, receiver);
    }
    return raw ? *slot(o, found) : reveal(o, found);
  }
  return UNDEFINED;
}

// Looks for a property and keeps where it is. NULL if that depends on more than the object's shape.
static CacheEntry* look_up(Obj* first, Key key) {
  Shape* const shape = first->shape;
  CacheEntry* c = CACHE_AT(shape, key);
  if (c->shape == shape && (c->key & ~(ACCESSOR_KEY | BUILTIN_KEY)) == key) return c;
  // A prototype's own shape can change in place too, but whatever changes it calls `touch`.
  if (shape->cell.flags & SHAPE_UNIQUE && !(first->cell.flags & SHAPE_PROTO)) return NULL;
  bool ordinary = true;
  for (Obj* o = first;; o = OBJ(o->shape->proto)) {
    if (is_exotic(o)) {
      Value value;
      u32 flags;
      if (o->cell.kind == K_PROXY || exotic_get(o, key, &value, &flags) != EX_NONE) return NULL;
      ordinary = false;
      // Reading a function's name can give it a shape of its own.
      if (first->shape != shape) return NULL;
    }
    const i32 found = shape_find(o->shape, key);
    if (found >= 0) {
      // An entry has no room for a slot this far.
      if (found > 0xffff) return NULL;
      const u32 flags = o->shape->props->items[found].flags;
      const u32 mark = flags & P_ACCESSOR ? ACCESSOR_KEY : is_builtin(*slot(o, found)) ? BUILTIN_KEY : 0;
      *c = (CacheEntry){ shape, key | mark, found, o == first && flags & P_WRITABLE && !(flags & P_ACCESSOR), false, o == first ? NULL : o, NULL };
      return c;
    }
    if (!is_object(o->shape->proto)) break;
  }
  if (!ordinary) return NULL;
  *c = (CacheEntry){ shape, key, 0, false, true, S->nothing, NULL };
  return c;
}
INLINE CacheEntry* cached(Obj* o, Key key) {
  CacheEntry* c = CACHE_AT(o->shape, key);
  return likely(c->shape == o->shape && c->key == key) ? c : look_up(o, key);
}
INLINE Value* cached_slot(Obj* o, const CacheEntry* c) { return slot(c->holder ? c->holder : o, c->slot); }

__attribute__((noinline)) static Value get_missed(Value v, Key key) {
  if (likely(is_object(v))) {
    Obj* o = OBJ(v);
    CacheEntry* c = look_up(o, key);
    if (likely(c)) {
      const Value found = *cached_slot(o, c);
      if (c->key & ACCESSOR_KEY) return is_undefined(GETTER(found)) ? UNDEFINED : js_call0(GETTER(found), v);
      if (likely(!is_builtin(found))) { c->key = key; return found; }
    }
  }
  return get_slow(v, key, v, false);
}
// Calls nothing on the way that most reads take, so that it needs no stack.
static Value js_get(Value v, Key key) {
  if (likely(is_object(v))) {
    Obj* o = OBJ(v);
    const CacheEntry* c = CACHE_AT(o->shape, key);
    if (likely(c->shape == o->shape && c->key == key)) {
      Obj* holder = c->holder ? c->holder : o;
      if (likely(c->slot < holder->cell.aux)) return ((Plain*)holder)->slots[c->slot];
      return holder->more->items[c->slot - holder->cell.aux];
    }
  }
  return get_missed(v, key);
}

static Value js_get_with(Value v, Key key, Value receiver) { return get_slow(v, key, receiver, false); }

COLD __attribute__((noreturn)) static void read_only(Key key) {
  Builder b = { 0 };
  build_text(&b, "Cannot assign to read only property '");
  build_str(&b, is_symbol_key(key) ? str_latin("symbol", 6) : STR(S->atoms[key].value));
  build_text(&b, "'");
  throw_text(PROTO_TYPE_ERROR, build_end(&b));
}

INLINE bool is_closed(const Obj* o) { return o->shape->cell.flags & SHAPE_CLOSED; }

// Whether a new element of an array may meet a setter first.
static bool asks_prototype(const Obj* o, Key key) {
  const u32 index = ATOM(key).index;
  return o->cell.kind == K_ARRAY && index != NOT_INDEX && o->shape->proto != S->protos[PROTO_ARRAY]
    && (index >= o->cell.length || ((const Array*)o)->items->items[index] == HOLE);
}

static bool js_try_set(Value target, Key key, Value value, Value receiver) {
  Value at = proto_of(target);
  if (at == HOLE) nullish_error(target, key, "Cannot set properties of");
  for (; is_object(at); at = OBJ(at)->shape->proto) {
    Obj* o = OBJ(at);
    if (o->cell.kind == K_PROXY) return proxy_set(at, key, value, receiver);  //? PROXY
    if (at == receiver && is_exotic(o) && !is_closed(o) && !asks_prototype(o, key)) {
      const enum Exotic e = exotic_set(o, key, value);
      if (e != EX_NONE) return e == EX_VALUE;
    }
    Found found;
    if (!own_property(o, key, &found)) continue;
    if (found.flags & P_ACCESSOR) {
      const Value setter = SETTER(found.value);
      if (is_undefined(setter)) return false;
      js_call1(setter, receiver, value);
      return true;
    }
    if (!(found.flags & P_WRITABLE)) return false;
    if (at == receiver) {
      const i32 index = shape_find(o->shape, key);
      if (index < 0) return exotic_set(o, key, value) == EX_VALUE;
      *slot(o, index) = value;
      return true;
    }
    break;
  }
  if (!is_object(receiver)) return false;
  // Another receiver is asked what it has and told what to define, which a proxy can see.
  if (receiver != target) {
    Descriptor current, d = { D_VALUE, 0, value, UNDEFINED, UNDEFINED };
    if (!get_own_property(receiver, key, &current)) d = (Descriptor){ D_ALL_DATA, P_PLAIN, value, UNDEFINED, UNDEFINED };
    else if (current.has & D_GET || !(current.flags & P_WRITABLE)) return false;
    return define_own_property(receiver, key, &d);
  }
  Obj* o = OBJ(receiver);
  if (is_closed(o)) return false;
  if (is_exotic(o)) {
    const enum Exotic e = exotic_set(o, key, value);
    if (e != EX_NONE) return e == EX_VALUE;
  }
  add_property(o, key, value, P_PLAIN);
  return true;
}

__attribute__((noinline)) static void set_missed(Value target, Key key, Value value) {
  if (likely(is_object(target))) {
    Obj* o = OBJ(target);
    CacheEntry* c = cached(o, key);
    if (likely(c)) {
      if (likely(c->writable)) { *slot(o, c->slot) = value; return; }
      if (c->absent && !is_closed(o)) { add_absent(o, c, value); return; }
    } else if (o->cell.kind == K_OBJECT) {
      const i32 at = shape_find(o->shape, key);
      if (at >= 0 && (o->shape->props->items[at].flags & (P_WRITABLE | P_ACCESSOR)) == P_WRITABLE) { *slot(o, at) = value; return; }
    }
  }
  if (!js_try_set(target, key, value, target)) read_only(key);
}
static void js_set(Value target, Key key, Value value) {
  if (likely(is_object(target))) {
    Obj* o = OBJ(target);
    const CacheEntry* c = CACHE_AT(o->shape, key);
    if (likely(c->shape == o->shape && c->key == key && c->writable && c->slot < o->cell.aux)) {
      ((Plain*)o)->slots[c->slot] = value;
      return;
    }
  }
  set_missed(target, key, value);
}

// `super.key = value`, where `super` is `base`.
static void js_set_super(Value base, Key key, Value value, Value self) {
  if (!js_try_set(base, key, value, self)) read_only(key);
}

// Creates or replaces an own property without calling setters.
static void js_define(Value target, Key key, Value value, u32 flags) {
  Obj* o = OBJ(target);
  if (o->cell.kind == K_PROXY) { proxy_define(target, key, value, flags); return; }  //? PROXY
  if (o->cell.kind == K_FUNCTION) function_reveal(o);
  if (is_exotic(o) && flags == P_PLAIN && !is_closed(o)) {
    Found old;
    if (shape_find(o->shape, key) < 0 || !own_property(o, key, &old)) {
      const enum Exotic e = exotic_set(o, key, value);
      if (e != EX_NONE) return;
    }
  } else if (o->cell.kind == K_ARRAY && ATOM(key).index != NOT_INDEX) {
    array_vacate((Array*)o, ATOM(key).index);
  }
  const i32 at = shape_find(o->shape, key);
  if (at < 0) { add_property(o, key, value, flags); return; }
  if (o->shape->props->items[at].flags != flags) own_shape(o)->props->items[at].flags = flags;
  *slot(o, at) = value;
  touch(o);
}

static Vector* accessor_pair(Value getter, Value setter) {
  Vector* pair = vector_new(2);
  pair->items[0] = getter == HOLE ? UNDEFINED : getter;
  pair->items[1] = setter == HOLE ? UNDEFINED : setter;
  return pair;
}
static void js_define_accessor(Value target, Key key, Value getter, Value setter, u32 flags) {
  Obj* o = OBJ(target);
  const i32 at = shape_find(o->shape, key);
  Vector* pair = accessor_pair(getter, setter);
  if (at >= 0 && o->shape->props->items[at].flags & P_ACCESSOR) {
    if (getter == HOLE) pair->items[0] = GETTER(*slot(o, at));
    if (setter == HOLE) pair->items[1] = SETTER(*slot(o, at));
  }
  js_define(target, key, object(pair), (flags & ~P_WRITABLE) | P_ACCESSOR);
}

static bool js_delete(Value target, Key key) {
  if (!is_object(target)) {
    if (is_nullish(target)) nullish_error(target, key, "Cannot convert to object:");
    return true;
  }
  Obj* o = OBJ(target);
  if (o->cell.kind == K_PROXY) return proxy_delete(target, key);  //? PROXY
  if (is_exotic(o)) {
    const enum Exotic e = exotic_delete(o, key);
    if (e != EX_NONE) return e == EX_VALUE;
  }
  i32 at = shape_find(o->shape, key);
  if (at < 0) return true;
  if (!(o->shape->props->items[at].flags & P_CONFIGURABLE)) return false;
  Shape* s = own_shape(o);
  s->props->items[at] = (Prop){ 0 };
  *slot(o, at) = UNDEFINED;
  // This leaves a gap, a property with no key that finds nothing and cannot be listed. Moving the others up
  // waits until half are gaps, which `added` counts, or until there are too few for an index.
  const u32 count = s->cell.length;
  if (++s->added.key * 2 < count && count > 8) return true;
  u32 kept = 0;
  for (u32 i = 0; i < count; i++) {
    if (!s->props->items[i].key) continue;
    s->props->items[kept] = s->props->items[i];
    *slot(o, kept++) = *slot(o, i);
  }
  for (u32 i = kept; i < count; i++) *slot(o, i) = UNDEFINED;
  s->cell.length = s->props->cell.length = kept;
  s->added.key = 0;
  s->index = NULL;
  return true;
}

static bool js_has_own(Value target, Key key) {
  if (is_string(target)) return key == A_length || ATOM(key).index < STR(target)->cell.length;
  if (!is_object(target)) return false;
  if (OBJ(target)->cell.kind == K_PROXY) { Descriptor d; return proxy_get_own(target, key, &d); }  //? PROXY
  Found found;
  return own_property(OBJ(target), key, &found);
}

static bool js_has(Value target, Key key) {
  if (!is_object(target)) js_type_error("Cannot use 'in' operator to search in a primitive");
  for (Value at = target; is_object(at); at = OBJ(at)->shape->proto) {
    if (OBJ(at)->cell.kind == K_PROXY) return proxy_has(at, key);  //? PROXY
    if (js_has_own(at, key)) return true;
    // A typed array answers for every number by itself, and does not ask its prototype.
    if (OBJ(at)->cell.kind == K_TYPED && typed_answers(OBJ(at), key)) return false;  //? TYPED
  }
  return false;
}

static Value js_get_prototype(Value v) {
  if (is_kind(v, K_PROXY)) return proxy_prototype(v);  //? PROXY
  if (is_object(v)) return OBJ(v)->shape->proto;
  const Value proto = proto_of(v);
  if (proto == HOLE) js_type_error("Cannot convert undefined or null to object");
  return proto;
}

static bool set_prototype(Value target, Value proto) {
  if (is_kind(target, K_PROXY)) return proxy_set_prototype(target, proto);  //? PROXY
  Obj* o = OBJ(target);
  if (o->shape->proto == proto) return true;
  if (is_closed(o) || target == S->protos[PROTO_OBJECT]) return false;
  for (Value at = proto; is_object(at); at = OBJ(at)->shape->proto) if (at == target) return false;
  if (is_object(proto)) OBJ(proto)->cell.flags |= SHAPE_PROTO;
  if (o->shape->cell.length == 0 && !(o->shape->cell.flags & SHAPE_UNIQUE)) o->shape = shape_of_proto(proto);
  else own_shape(o)->proto = proto;
  flush_cache();
  return true;
}

static void js_set_prototype(Value target, Value proto) {
  if (!is_object(target) || !(is_object(proto) || proto == JS_NULL)) return;
  if (!set_prototype(target, proto)) js_type_error(is_closed(OBJ(target)) ? "Object is not extensible" : "Cyclic prototype value");
}

// A Shell sort, because `qsort` would call back with the instance's register in the C library's use.
static void sort_indices(Key* keys, u32 count) {
  u32 gap = 1;
  while (gap < count / 3) gap = gap * 3 + 1;
  for (; gap; gap /= 3) for (u32 i = gap; i < count; i++) {
    const Key key = keys[i];
    u32 at = i;
    for (; at >= gap && ATOM(keys[at - gap]).index > ATOM(key).index; at -= gap) keys[at] = keys[at - gap];
    keys[at] = key;
  }
}

// Names which are indices go upwards, merged from the elements and the shape.
static void add_indices(Array* keys, Value target, u32 which) {
  const u32 count = is_string(target) ? STR(target)->cell.length : exotic_length(OBJ(target));
  Shape* s = is_object(target) ? OBJ(target)->shape : NULL;
  u32 named = 0;
  if (s) for (u32 i = 0; i < s->cell.length; i++) named += ATOM(s->props->items[i].key).index != NOT_INDEX;
  Key* sorted = NULL;
  u32 found = 0;
  if (named) {
    sorted = (Key*)((Bytes*)gc_alloc(sizeof(Bytes) + named * sizeof(Key), K_BYTES))->bytes;
    for (u32 i = 0; i < s->cell.length; i++) {
      const Prop p = s->props->items[i];
      if (ATOM(p.key).index != NOT_INDEX && !(which & KEYS_ENUMERABLE && !(p.flags & P_ENUMERABLE))) sorted[found++] = p.key;
    }
    sort_indices(sorted, found);
  }
  const Value* elements = is_array(target) ? ARR(target)->items->items : NULL;
  u32 at = 0;
  for (u32 i = 0; i < count; i++) {
    while (at < found && ATOM(sorted[at]).index < i) array_push(keys, S->atoms[sorted[at++]].value);
    if (elements && elements[i] == HOLE) continue;
    array_push(keys, string(number_text(i)));
  }
  while (at < found) array_push(keys, S->atoms[sorted[at++]].value);
}

// Names in the order the language gives them: indices upwards, then the rest as they were added.
static Value js_own_keys(Value target, u32 which) {
  if (is_kind(target, K_PROXY)) return proxy_keys(target, which);  //? PROXY
  const bool is_holder = is_object(target);
  Array* keys = array_new(is_holder ? OBJ(target)->shape->cell.length : 8);
  if (!is_holder && !is_string(target)) return object(keys);
  Obj* o = is_holder ? OBJ(target) : NULL;
  if (which & KEYS_STRINGS) {
    // A plain object has nothing outside its shape, and rarely an index in it.
    bool indices = !o || o->cell.kind != K_OBJECT;
    if (!indices) for (u32 i = 0; i < o->shape->cell.length && !indices; i++) indices = ATOM(o->shape->props->items[i].key).index != NOT_INDEX;
    if (indices) add_indices(keys, target, which);
    if (!(which & KEYS_ENUMERABLE)) {
      if (!o || (o->cell.kind == K_ARRAY && !(o->cell.flags & ARRAY_ARGUMENTS)) || (o->cell.kind == K_BOXED && is_string(((Boxed*)o)->value))) array_push(keys, S->atoms[A_length].value);
    }
  }
  if (!o) return object(keys);
  Shape* s = o->shape;
  for (u32 pass = KEYS_STRINGS; pass <= KEYS_SYMBOLS; pass <<= 1) {
    if (!(which & pass)) continue;
    for (u32 i = 0; i < s->cell.length; i++) {
      const Prop p = s->props->items[i];
      if (!p.key || ATOM(p.key).index != NOT_INDEX || is_private(p.key) || is_symbol_key(p.key) != (pass == KEYS_SYMBOLS)) continue;
      if ((which & KEYS_ENUMERABLE && !(p.flags & P_ENUMERABLE))) continue;
      array_push(keys, key_value(p.key));
    }
  }
  return object(keys);
}

// Whether what an object holds can be read straight from a shape that nothing changes in place.
static bool is_steady(Value v) {
  if (!is_kind(v, K_OBJECT)) return false;
  const Shape* s = OBJ(v)->shape;
  if (s->cell.flags & SHAPE_UNIQUE) return false;
  for (u32 i = 0; i < s->cell.length; i++) if (ATOM(s->props->items[i].key).index != NOT_INDEX) return false;
  return true;
}

typedef void (*Visit)(Value context, Key key, Value value);

typedef struct Without { u32 count; const Key* keys; } Without;
static bool leaves_out(const Without* without, Key key) {
  if (without) for (u32 i = 0; i < without->count; i++) if (without->keys[i] == key) return true;
  return false;
}

// Visits the own enumerable properties of a value, reading each just before its turn.
static void each_own(Value source, u32 which, const Without* without, Value context, Visit visit) {
  which |= KEYS_ENUMERABLE;
  if (is_steady(source)) {
    Obj* o = OBJ(source);
    Shape* s = o->shape;
    const u32 count = s->cell.length;
    for (u32 pass = KEYS_STRINGS; pass <= KEYS_SYMBOLS; pass <<= 1) {
      if (!(which & pass)) continue;
      for (u32 i = 0; i < count; i++) {
        const Prop p = s->props->items[i];
        if (is_private(p.key) || is_symbol_key(p.key) != (pass == KEYS_SYMBOLS) || leaves_out(without, p.key)) continue;
        if (likely(o->shape == s && !(p.flags & P_ACCESSOR))) { if (p.flags & P_ENUMERABLE) visit(context, p.key, *slot(o, i)); continue; }
        Descriptor d;
        if (get_own_property(source, p.key, &d) && d.flags & P_ENUMERABLE) visit(context, p.key, js_get(source, p.key));
      }
    }
    return;
  }
  // A proxy lists every key, so that each is asked for only once.
  const Value keys = js_own_keys(source, which & ~KEYS_ENUMERABLE);
  for (u32 i = 0; i < ARR(keys)->obj.cell.length; i++) {
    const Key key = js_atom(ARR(keys)->items->items[i]);
    if (leaves_out(without, key)) continue;
    Descriptor d;
    if (get_own_property(source, key, &d) && d.flags & P_ENUMERABLE) visit(context, key, js_get(source, key));
  }
}

// Property descriptors

static Value revealed(Value v) { return is_builtin(v) ? builtin_value((u32)v) : v; }

static bool get_own_property(Value target, Key key, Descriptor* d) {
  if (is_kind(target, K_PROXY)) return proxy_get_own(target, key, d);  //? PROXY
  Found found;
  if (!own_property(OBJ(target), key, &found)) return false;
  *d = (Descriptor){ D_ALL_DATA, found.flags & P_PLAIN, UNDEFINED, UNDEFINED, UNDEFINED };
  if (found.flags & P_ACCESSOR) {
    d->has = D_ALL_ACCESSOR;
    d->get = revealed(GETTER(found.value));
    d->set = revealed(SETTER(found.value));
  } else d->value = revealed(found.value);
  return true;
}

static bool array_define_length(Array* a, const Descriptor* d) {
  Obj* o = &a->obj;
  const bool writable = !(o->cell.flags & (ARRAY_FROZEN | ARRAY_FIXED_LENGTH));
  u32 length = o->cell.length;
  if (d->has & D_VALUE) {
    const u32 wanted = to_int32(js_number(d->value));
    if (wanted != js_number(d->value)) js_error(PROTO_RANGE_ERROR, "Invalid array length");
    length = wanted;
  }
  if (d->has & (D_GET | D_SET) || d->flags & d->has & (P_CONFIGURABLE | P_ENUMERABLE)) return false;
  if (!writable) return !(d->flags & d->has & P_WRITABLE) && length == o->cell.length;
  bool done = true;
  if (length >= o->cell.length) array_resize(a, length);
  else done = array_truncate(a, length);
  if (d->has & P_WRITABLE && !(d->flags & P_WRITABLE)) o->cell.flags |= ARRAY_FIXED_LENGTH;
  return done;
}

// [[DefineOwnProperty]], with ValidateAndApplyPropertyDescriptor. False means it was refused.
static bool define_own_property(Value target, Key key, const Descriptor* d) {
  if (is_kind(target, K_PROXY)) return proxy_define_own(target, key, d);  //? PROXY
  Obj* o = OBJ(target);
  const u32 index = ATOM(key).index;
  if (o->cell.kind == K_ARRAY) {
    if (key == A_length && !(o->cell.flags & ARRAY_ARGUMENTS)) return array_define_length((Array*)o, d);
    if (index != NOT_INDEX && index >= o->cell.length && o->cell.flags & ARRAY_FIXED_LENGTH) return false;
  }
  if (o->cell.kind == K_FUNCTION) function_reveal(o);
  if (o->cell.kind == K_TYPED && typed_answers(o, key)) return typed_define(o, key, d);  //? TYPED
  Descriptor current;
  const bool accessor = d->has & (D_GET | D_SET), data = d->has & (D_VALUE | P_WRITABLE);
  if (!get_own_property(target, key, &current)) {
    if (is_closed(o)) return false;
    const u32 flags = d->flags & d->has & P_PLAIN;
    if (accessor) js_define_accessor(target, key, d->has & D_GET ? d->get : UNDEFINED, d->has & D_SET ? d->set : UNDEFINED, flags);
    else js_define(target, key, d->has & D_VALUE ? d->value : UNDEFINED, flags);
    return true;
  }
  const bool was_accessor = current.has & D_GET;
  if (!(current.flags & P_CONFIGURABLE)) {
    if (d->flags & d->has & P_CONFIGURABLE) return false;
    if (d->has & P_ENUMERABLE && (d->flags ^ current.flags) & P_ENUMERABLE) return false;
    if ((accessor && !was_accessor) || (data && was_accessor)) return false;
    if (was_accessor) {
      if ((d->has & D_GET && d->get != current.get) || (d->has & D_SET && d->set != current.set)) return false;
    } else if (!(current.flags & P_WRITABLE)) {
      if (d->flags & d->has & P_WRITABLE) return false;
      if (d->has & D_VALUE && !js_same(d->value, current.value)) return false;
    }
  }
  const bool becomes_accessor = accessor || (was_accessor && !data);
  u32 flags = (current.flags & ~(d->has & P_PLAIN)) | (d->flags & d->has & P_PLAIN);
  if (becomes_accessor != was_accessor && !(d->has & P_WRITABLE)) flags &= ~P_WRITABLE;
  if (becomes_accessor) {
    js_define_accessor(target, key, d->has & D_GET ? d->get : was_accessor ? current.get : UNDEFINED, d->has & D_SET ? d->set : was_accessor ? current.set : UNDEFINED, flags & (P_ENUMERABLE | P_CONFIGURABLE));
    return true;
  }
  const Value value = d->has & D_VALUE ? d->value : was_accessor ? UNDEFINED : current.value;
  if (!was_accessor && flags == current.flags) {
    if (value == current.value) return true;
    // An element that keeps its attributes stays where it is.
    if (o->cell.kind == K_ARRAY && index < o->cell.length && ((Array*)o)->items->items[index] != HOLE) { ((Array*)o)->items->items[index] = value; return true; }
  }
  js_define(target, key, value, flags);
  return true;
}

static Descriptor to_descriptor(Value v) {
  if (!is_object(v)) js_type_error("Property description must be an object");
  Descriptor d = { 0, 0, UNDEFINED, UNDEFINED, UNDEFINED };
  static const Key names[] = { A_enumerable, A_configurable, A_value, A_writable, A_get, A_set };
  static const u8 bits[] = { P_ENUMERABLE, P_CONFIGURABLE, D_VALUE, P_WRITABLE, D_GET, D_SET };
  for (u32 i = 0; i < 6; i++) {
    if (!js_has(v, names[i])) continue;
    const Value part = js_get(v, names[i]);
    d.has |= bits[i];
    if (bits[i] & P_PLAIN) { if (js_truthy(part)) d.flags |= bits[i]; }
    else if (bits[i] == D_VALUE) d.value = part;
    else {
      if (!is_undefined(part) && !is_callable(part)) js_type_error("Getter and setter must be functions");
      if (bits[i] == D_GET) d.get = part; else d.set = part;
    }
  }
  if (d.has & (D_GET | D_SET) && d.has & (D_VALUE | P_WRITABLE)) js_type_error("A property cannot have both accessors and a value");
  return d;
}

static Value from_descriptor(const Descriptor* d) {
  const Value v = js_plain();
  if (d->has & D_VALUE) js_define(v, A_value, d->value, P_PLAIN);
  if (d->has & P_WRITABLE) js_define(v, A_writable, boolean(d->flags & P_WRITABLE), P_PLAIN);
  if (d->has & D_GET) js_define(v, A_get, d->get, P_PLAIN);
  if (d->has & D_SET) js_define(v, A_set, d->set, P_PLAIN);
  if (d->has & P_ENUMERABLE) js_define(v, A_enumerable, boolean(d->flags & P_ENUMERABLE), P_PLAIN);
  if (d->has & P_CONFIGURABLE) js_define(v, A_configurable, boolean(d->flags & P_CONFIGURABLE), P_PLAIN);
  return v;
}

static void define_or_throw(Value target, Key key, const Descriptor* d) {
  if (!define_own_property(target, key, d)) js_type_error("Cannot redefine property");
}

// Integrity

static bool is_extensible(Value v) {
  if (is_kind(v, K_PROXY)) return proxy_is_extensible(v);  //? PROXY
  return !is_closed(OBJ(v));
}

static bool prevent_extensions(Value v) {
  if (is_kind(v, K_PROXY)) return proxy_prevent_extensions(v);  //? PROXY
  Obj* o = OBJ(v);
  if (o->cell.kind == K_FUNCTION) function_reveal(o);
  own_shape(o)->cell.flags |= SHAPE_CLOSED;
  return true;
}

INLINE u32 sealed_flags(u32 flags, bool frozen) { return flags & (frozen && !(flags & P_ACCESSOR) ? ~(P_CONFIGURABLE | P_WRITABLE) : ~P_CONFIGURABLE); }

// The shape of sealed or frozen objects that were alike before, which they share as well. It is a step without a key.
enum { STEP_SEALED = 16, STEP_FROZEN = 32 };
static Shape* shape_sealed(Shape* from, bool frozen) {
  const u32 step = frozen ? STEP_FROZEN : STEP_SEALED, count = from->cell.length;
  Shape* s = find_step(from, from->proto, 0, step);
  if (s) return s;
  s = shape_new(from->proto);
  s->cell.flags = SHAPE_CLOSED;
  s->added.flags = step;
  if (count) {
    Props* props = props_new(count);
    s->props = props;
    props->cell.length = s->cell.length = count;
    for (u32 i = 0; i < count; i++) {
      const Prop p = from->props->items[i];
      props->items[i] = (Prop){ p.key, is_private(p.key) ? p.flags : sealed_flags(p.flags, frozen) };
    }
  }
  add_step(from, s);
  return s;
}

// Object.seal, and with `frozen` Object.freeze.
static bool seal_object(Value v, bool frozen) {
  Obj* const plain = OBJ(v);
  if ((plain->cell.kind == K_OBJECT || plain->cell.kind == K_ARRAY) && !(plain->shape->cell.flags & (SHAPE_UNIQUE | SHAPE_CLOSED)) && !(plain->cell.flags & SHAPE_PROTO)) {
    if (plain->cell.kind == K_ARRAY) plain->cell.flags |= frozen ? ARRAY_SEALED | ARRAY_FROZEN : ARRAY_SEALED;
    plain->shape = shape_sealed(plain->shape, frozen);
    return true;
  }
  if (!prevent_extensions(v)) return false;
  if (is_kind(v, K_PROXY)) { seal_each(v, frozen); return true; }  //? PROXY
  Obj* o = OBJ(v);
  if (o->cell.kind == K_TYPED && typed_length(o)) js_type_error("Cannot freeze array buffer views with elements");  //? TYPED
  if (o->cell.kind == K_ARRAY) o->cell.flags |= frozen ? ARRAY_SEALED | ARRAY_FROZEN : ARRAY_SEALED;
  Shape* s = own_shape(o);
  for (u32 i = 0; i < s->cell.length; i++) {
    Prop* p = &s->props->items[i];
    if (is_private(p->key)) continue;
    p->flags = sealed_flags(p->flags, frozen);
  }
  flush_cache();
  return true;
}

static void seal_each(Value v, bool frozen) {
  const Value keys = js_own_keys(v, KEYS_STRINGS | KEYS_SYMBOLS);
  for (u32 i = 0; i < ARR(keys)->obj.cell.length; i++) {
    const Key key = js_atom(ARR(keys)->items->items[i]);
    Descriptor d = { P_CONFIGURABLE, 0, UNDEFINED, UNDEFINED, UNDEFINED }, current;
    if (frozen) {
      if (!get_own_property(v, key, &current)) continue;
      if (!(current.has & D_GET)) d.has |= P_WRITABLE;
    }
    define_or_throw(v, key, &d);
  }
}

// Object.isSealed, and with `frozen` Object.isFrozen.
static bool is_sealed(Value v, bool frozen) {
  if (!is_object(v)) return true;
  if (is_extensible(v)) return false;
  Obj* o = OBJ(v);
  if (o->cell.kind == K_PROXY) {  //? PROXY
    const Value keys = js_own_keys(v, KEYS_STRINGS | KEYS_SYMBOLS);  //? PROXY
    for (u32 i = 0; i < ARR(keys)->obj.cell.length; i++) {  //? PROXY
      Descriptor d;  //? PROXY
      if (!get_own_property(v, js_atom(ARR(keys)->items->items[i]), &d)) continue;  //? PROXY
      if (d.flags & P_CONFIGURABLE || (frozen && d.has & D_VALUE && d.flags & P_WRITABLE)) return false;  //? PROXY
    }  //? PROXY
    return true;  //? PROXY
  }  //? PROXY
  if (o->cell.kind == K_TYPED && typed_length(o)) return false;  //? TYPED
  if (o->cell.kind == K_ARRAY) {
    if (frozen && !(o->cell.flags & (ARRAY_FROZEN | ARRAY_FIXED_LENGTH)) && !(o->cell.flags & ARRAY_ARGUMENTS)) return false;
    if (!(o->cell.flags & (frozen ? ARRAY_FROZEN : ARRAY_SEALED))) for (u32 i = 0; i < o->cell.length; i++) if (((Array*)o)->items->items[i] != HOLE) return false;
  }
  for (u32 i = 0; i < o->shape->cell.length; i++) {
    const Prop p = o->shape->props->items[i];
    if (is_private(p.key)) continue;
    if (p.flags & P_CONFIGURABLE || (frozen && !(p.flags & P_ACCESSOR) && p.flags & P_WRITABLE)) return false;
  }
  return true;
}

// Elements

INLINE bool as_index(Value v, u32* index) {
  // What is not a number is a NaN here, which equals nothing.
  const double d = to_double(v);
  *index = (u32)d;
  return *index == d && *index != NOT_INDEX;
}

__attribute__((noinline)) static Value elem_missed(Value target, Value key) {
  u32 index;
  if (as_index(key, &index)) {
    if (is_string(target)) {
      Str* s = STR(target);
      if (index < s->cell.length) return string(str_char(str_at(s, index)));
    }
    if (is_kind(target, K_TYPED)) return typed_get(OBJ(target), index);  //? TYPED
  }
  if (is_nullish(target)) nullish_error(target, is_string(key) ? js_atom(key) : 0, "Cannot read properties of");
  return js_get(target, js_key(key));
}

// Calls nothing on the way that most reads take either.
static Value js_elem(Value target, Value key) {
  if (likely(is_array(target))) {
    const Array* a = ARR(target);
    const double d = to_double(key);
    const u32 index = (u32)d;
    if (likely(index < a->obj.cell.length && index == d)) {
      const Value v = a->items->items[index];
      if (likely(v != HOLE)) return v;
    }
  }
  return elem_missed(target, key);
}

static void js_set_elem(Value target, Value key, Value value) {
  u32 index;
  if (as_index(key, &index)) {
    if (likely(is_array(target)) && !is_closed(OBJ(target))) {
      Array* a = ARR(target);
      if (likely(index < a->obj.cell.length && a->items->items[index] != HOLE)) { a->items->items[index] = value; return; }
      if (index == a->obj.cell.length && !(a->obj.cell.flags & ARRAY_FIXED_LENGTH) && a->obj.shape->proto == S->protos[PROTO_ARRAY]) { array_push(a, value); return; }
    }
    if (is_kind(target, K_TYPED)) { typed_set(OBJ(target), index, value); return; }  //? TYPED
  }
  if (is_nullish(target)) nullish_error(target, 0, "Cannot set properties of");
  js_set(target, js_key(key), value);
}
