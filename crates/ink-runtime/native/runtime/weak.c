// WeakMap, WeakSet, WeakRef and FinalizationRegistry, and the step of the collector that they need.

static void check_weak_key(Value key) {
  if (!is_object(key) && !is_symbol(key)) js_type_error("Invalid value used as a weak key");
  // A symbol from `Symbol.for` lasts as long as the program.
  if (is_symbol(key) && !is_undefined(symbol_registered(key))) js_type_error("Invalid value used as a weak key");
}
#define CAN_BE_WEAK(v) (is_object(v) || is_symbol(v))

//: new WeakMap(0) WEAKMAP
static Value weakmap_construct(Function* f, Value self, u32 argc, const Value* argv) { return construct_collection(self, argv[0], K_WEAKMAP, PROTO_WEAKMAP, A_set, weakmap_set); }
//= WeakMap.prototype[Symbol.toStringTag] "WeakMap"
#define WEAKMAP_OF(v) collection_of(v, K_WEAKMAP)
//: WeakMap.prototype.get(1) *
static Value weakmap_get(Function* f, Value self, u32 argc, const Value* argv) {
  const Value* entry = table_find(WEAKMAP_OF(self), argv[0]);
  return entry && CAN_BE_WEAK(argv[0]) ? entry[1] : UNDEFINED;
}
//: WeakMap.prototype.has(1) B
static Value weakmap_has(Function* f, Value self, u32 argc, const Value* argv) {
  const Collection* c = WEAKMAP_OF(self);
  return boolean(CAN_BE_WEAK(argv[0]) && table_find(c, argv[0]) != NULL);
}
//: WeakMap.prototype.set(2) *
static Value weakmap_set(Function* f, Value self, u32 argc, const Value* argv) {
  Collection* c = WEAKMAP_OF(self);
  check_weak_key(argv[0]);
  table_set(c, argv[0], argv[1]);
  return self;
}
//: WeakMap.prototype.getOrInsert(2) *
static Value weakmap_get_or_insert(Function* f, Value self, u32 argc, const Value* argv) {
  Collection* c = WEAKMAP_OF(self);
  check_weak_key(argv[0]);
  return get_or_insert(c, argv[0], argv[1], false);
}
//: WeakMap.prototype.getOrInsertComputed(2) *
static Value weakmap_get_or_compute(Function* f, Value self, u32 argc, const Value* argv) {
  Collection* c = WEAKMAP_OF(self);
  check_weak_key(argv[0]);
  return get_or_insert(c, argv[0], argv[1], true);
}
//: WeakMap.prototype.delete(1) B
static Value weakmap_delete(Function* f, Value self, u32 argc, const Value* argv) {
  Collection* c = WEAKMAP_OF(self);
  return boolean(CAN_BE_WEAK(argv[0]) && table_delete(c, argv[0]));
}

//: new WeakSet(0) WEAKSET
static Value weakset_construct(Function* f, Value self, u32 argc, const Value* argv) { return construct_collection(self, argv[0], K_WEAKSET, PROTO_WEAKSET, A_add, weakset_add); }
//= WeakSet.prototype[Symbol.toStringTag] "WeakSet"
#define WEAKSET_OF(v) collection_of(v, K_WEAKSET)
//: WeakSet.prototype.add(1) *
static Value weakset_add(Function* f, Value self, u32 argc, const Value* argv) {
  Collection* c = WEAKSET_OF(self);
  check_weak_key(argv[0]);
  table_set(c, argv[0], UNDEFINED);
  return self;
}
//: WeakSet.prototype.has(1) B
static Value weakset_has(Function* f, Value self, u32 argc, const Value* argv) {
  const Collection* c = WEAKSET_OF(self);
  return boolean(CAN_BE_WEAK(argv[0]) && table_find(c, argv[0]) != NULL);
}
//: WeakSet.prototype.delete(1) B
static Value weakset_delete(Function* f, Value self, u32 argc, const Value* argv) {
  Collection* c = WEAKSET_OF(self);
  return boolean(CAN_BE_WEAK(argv[0]) && table_delete(c, argv[0]));
}

// WeakRef. It holds its target until the host next calls the program, as the language keeps one
// alive until the job that made or read it is over.

typedef struct WeakRef { Obj obj; Value target; u32 turn; struct WeakRef* next_weak; } WeakRef;

//: new WeakRef(1) WEAKREF
static Value weakref_construct(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = js_take_new_target();
  if (self != HOLE) js_type_error("Constructor requires 'new'");
  check_weak_key(argv[0]);
  WeakRef* ref = (WeakRef*)object_alloc(sizeof(WeakRef), K_WEAKREF, PROTO_WEAKREF);
  ref->obj.shape = shape_for(target, PROTO_WEAKREF);
  ref->target = argv[0];
  ref->turn = S->turn;
  return object(ref);
}
//= WeakRef.prototype[Symbol.toStringTag] "WeakRef"
//: WeakRef.prototype.deref(0) *
static Value weakref_deref(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_kind(self, K_WEAKREF)) js_type_error("Method called on incompatible receiver");
  WeakRef* ref = (WeakRef*)OBJ(self);
  ref->turn = S->turn;
  return ref->target;
}

// FinalizationRegistry. The language lets an engine never call the callback, and this one never does,
// so all there is to keep is which tokens can still be unregistered.

typedef struct Registry { Obj obj; Value tokens; } Registry;

//: new FinalizationRegistry(1) FINALIZATION
static Value registry_construct(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = js_take_new_target();
  if (self != HOLE) js_type_error("Constructor requires 'new'");
  if (!is_callable(argv[0])) js_type_error("FinalizationRegistry requires a function");
  Registry* r = (Registry*)object_alloc(sizeof(Registry), K_REGISTRY, PROTO_FINALIZATION);
  r->obj.shape = shape_for(target, PROTO_FINALIZATION);
  r->tokens = object(collection_new(K_WEAKSET, PROTO_WEAKSET, 1));
  return object(r);
}
//= FinalizationRegistry.prototype[Symbol.toStringTag] "FinalizationRegistry"

static Collection* registry_tokens(Value v) {
  if (!is_kind(v, K_REGISTRY)) js_type_error("Method called on incompatible receiver");
  return (Collection*)OBJ(((Registry*)OBJ(v))->tokens);
}

//: FinalizationRegistry.prototype.register(2) U
static Value registry_register(Function* f, Value self, u32 argc, const Value* argv) {
  Collection* tokens = registry_tokens(self);
  check_weak_key(argv[0]);
  if (argv[0] == argv[1]) js_type_error("The target and held value must not be the same");
  if (is_undefined(argv[2])) return UNDEFINED;
  check_weak_key(argv[2]);
  table_set(tokens, argv[2], UNDEFINED);
  return UNDEFINED;
}
//: FinalizationRegistry.prototype.unregister(1) B
static Value registry_unregister(Function* f, Value self, u32 argc, const Value* argv) {
  Collection* tokens = registry_tokens(self);
  check_weak_key(argv[0]);
  return boolean(table_delete(tokens, argv[0]));
}

// Collecting. Marking a weak object only lists it. Once all else is marked, the values of entries
// whose keys are alive are marked, until that finds no more keys, and the rest are dropped.

static void mark_weakly(Obj* o) {
  if (o->cell.kind == K_WEAKREF) {
    WeakRef* ref = (WeakRef*)o;
    if (ref->turn == S->turn) { mark(ref->target); return; }
    ref->next_weak = S->weak_refs;
    S->weak_refs = ref;
  } else {
    Collection* c = (Collection*)o;
    c->next_weak = S->weak_tables;
    S->weak_tables = c;
  }
}

INLINE bool is_alive(Value v) { return !is_object(v) || is_marked(pointer(v)); }

// Keeps a cell without marking what it holds.
static void mark_bare(const void* p) {
  const size_t depth = H->depth;
  mark_cell(p);
  H->depth = depth;
}

static void collect_weak(void) {
  for (bool again = true; again;) {
    again = false;
    for (Collection* c = S->weak_tables; c; c = c->next_weak) {
      if (!c->table) continue;
      mark_bare(c->table);
      mark(c->table->items[1]);
      if (c->stride != 2) continue;
      for (u32 i = 0; i < c->used; i++) {
        const Value* entry = &c->table->items[TABLE_HEADER + (size_t)i * 2];
        if (entry[0] == HOLE || !is_alive(entry[0]) || tag(entry[1]) < T_BIGINT || is_marked(pointer(entry[1]))) continue;
        mark(entry[1]);
        again = true;
      }
    }
    trace();
  }
  for (Collection* c = S->weak_tables; c; c = c->next_weak) {
    for (u32 i = 0; c->table && i < c->used; i++) {
      Value* entry = &c->table->items[TABLE_HEADER + (size_t)i * c->stride];
      if (entry[0] == HOLE || is_alive(entry[0])) continue;
      entry[0] = HOLE;
      if (c->stride == 2) entry[1] = UNDEFINED;
      c->live--;
    }
  }
  for (WeakRef* ref = S->weak_refs; ref; ref = ref->next_weak) if (!is_alive(ref->target)) ref->target = UNDEFINED;
  S->weak_tables = NULL;
  S->weak_refs = NULL;
}
