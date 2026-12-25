// Promises, the queue of jobs, and async functions.

enum { PENDING, FULFILLED, REJECTED };
enum { PROMISE_HANDLED = 8, PROMISE_SETTLING = 16 };

// What waits for a promise: a list of these, oldest first once it settles.
typedef struct Reaction {
  Cell cell;       // A vector of the values below.
  Value next;
  Value target;    // The promise to settle, a coroutine to resume, or undefined.
  Value resolve, reject;  // The functions of a target that is not a plain promise.
  Value fulfilled, rejected;
} Reaction;
#define REACTION_VALUES 6

typedef struct Promise { Obj obj; Value result, reactions; } Promise;
#define PROMISE(v) ((Promise*)pointer(v))
#define STATE(p) ((p)->obj.cell.length)

static void mark_promise(Obj* o) { mark(((Promise*)o)->result); mark(((Promise*)o)->reactions); }

static Value promise_new(void) {
  Promise* p = (Promise*)object_alloc(sizeof(Promise), K_PROMISE, PROTO_PROMISE);
  p->result = p->reactions = UNDEFINED;
  return object(p);
}

// Jobs are pairs: a reaction and the value it is for, with the low bit of the first set for a rejection.
static void add_job(Value kind, Value v) {
  struct Jobs* jobs = &S->jobs;
  if (jobs->count == jobs->capacity) {
    const u32 capacity = jobs->capacity ? jobs->capacity * 2 : 64;
    Value* items = malloc(capacity * 16);
    if (!items) out_of_memory();
    for (u32 i = 0; i < jobs->count; i++) memcpy(items + i * 2, jobs->items + (jobs->first + i) % jobs->capacity * 2, 16);
    free(jobs->items);
    *jobs = (struct Jobs){ items, 0, jobs->count, capacity };
  }
  Value* job = jobs->items + (jobs->first + jobs->count++) % jobs->capacity * 2;
  job[0] = kind;
  job[1] = v;
}

static void settle(Value promise, u32 state, Value v) {
  Promise* p = PROMISE(promise);
  Value waiting = p->reactions, ordered = UNDEFINED;
  // This comes first, because there may be no room for it.
  if (state == REJECTED && !(p->obj.cell.flags & PROMISE_HANDLED)) {
    if (is_undefined(S->rejected)) S->rejected = js_array(0, NULL);
    array_push(ARR(S->rejected), promise);
    if (v != S->thrown) note_places(v);
  }
  STATE(p) = state;
  p->result = v;
  p->reactions = UNDEFINED;
  while (!is_undefined(waiting)) { Reaction* r = pointer(waiting); const Value next = r->next; r->next = ordered; ordered = waiting; waiting = next; }
  for (; !is_undefined(ordered); ordered = ((Reaction*)pointer(ordered))->next) add_job(ordered | (state == REJECTED), v);
}

static void promise_reject(Value promise, Value reason) { settle(promise, REJECTED, reason); }

static Value resolve_function(Function* f, Value self, u32 argc, const Value* argv);
static Value reject_function(Function* f, Value self, u32 argc, const Value* argv);
static const FunctionInfo resolve_info = { resolve_function, 0, 1, 1, 0 };
static const FunctionInfo reject_info = { reject_function, 0, 1, 1, 0 };

// The two functions that settle a promise share a cell which tells whether one was called.
static void resolving_functions(Value promise, Value* functions) {
  const Value used = js_cell(JS_FALSE);
  functions[0] = closure_new(&resolve_info, 2);
  functions[1] = closure_new(&reject_info, 2);
  for (int i = 0; i < 2; i++) { FUNCTION(functions[i])->captured[0] = promise; FUNCTION(functions[i])->captured[1] = used; }
}

// A job for `then` of an object that is not a promise of ours: a vector of the promise, object and method.
static void promise_resolve(Value promise, Value v) {
  if (v == promise) { promise_reject(promise, error_new(PROTO_TYPE_ERROR, str_latin("Chaining cycle detected for promise", 35))); return; }
  if (!is_object(v)) { settle(promise, FULFILLED, v); return; }
  Try frame;
  Value then;
  if (js_try(&frame) == 0) { then = js_get(v, A_then); js_leave(&frame); }
  else { promise_reject(promise, S->exception); return; }
  if (!is_callable(then)) { settle(promise, FULFILLED, v); return; }
  Vector* job = vector_new(3);
  job->items[0] = promise; job->items[1] = v; job->items[2] = then;
  add_job(TAG(T_SYMBOL) | (u64)(uintptr_t)job, UNDEFINED);
}

static Value resolve_function(Function* f, Value self, u32 argc, const Value* argv) {
  if (CELL(f->captured[1]) == JS_TRUE) return UNDEFINED;
  CELL(f->captured[1]) = JS_TRUE;
  promise_resolve(f->captured[0], argv[0]);
  return UNDEFINED;
}
static Value reject_function(Function* f, Value self, u32 argc, const Value* argv) {
  if (CELL(f->captured[1]) == JS_TRUE) return UNDEFINED;
  CELL(f->captured[1]) = JS_TRUE;
  promise_reject(f->captured[0], argv[0]);
  return UNDEFINED;
}

static void promise_react(Value promise, Value target, Value resolve, Value reject, Value fulfilled, Value rejected) {
  Promise* p = PROMISE(promise);
  Reaction* r = (Reaction*)vector_new(REACTION_VALUES);
  r->next = UNDEFINED;
  r->target = target; r->resolve = resolve; r->reject = reject; r->fulfilled = fulfilled; r->rejected = rejected;
  if (STATE(p) == PENDING) { r->next = p->reactions; p->reactions = object(r); }
  else {
    add_job(object(r) | (STATE(p) == REJECTED), p->result);
    if (STATE(p) == REJECTED && !(p->obj.cell.flags & PROMISE_HANDLED) && !is_undefined(S->rejected)) {
      Array* all = ARR(S->rejected);
      for (u32 i = 0; i < all->obj.cell.length; i++) if (all->items->items[i] == promise) all->items->items[i] = UNDEFINED;
    }
  }
  p->obj.cell.flags |= PROMISE_HANDLED;
}

// A promise for a value: itself if it is a plain promise.
static Value promise_of(Value v) {
  if (is_kind(v, K_PROMISE) && OBJ(v)->shape->proto == S->protos[PROTO_PROMISE] && shape_find(OBJ(v)->shape, A_constructor) < 0) return v;
  const Value promise = promise_new();
  promise_resolve(promise, v);
  return promise;
}

// Async functions

//= ASYNC_FUNCTION[Symbol.toStringTag] "AsyncFunction"

static void async_step(Coroutine* co, Value sent, enum Mode mode) {
  coroutine_resume(co, sent, mode);
  if (co->cell.flags) { async_generator_step(co); return; }  //? ASYNC_GENERATOR
  if (co->state == CO_DONE) promise_resolve(co->promise, co->sent);
  else if (co->state == CO_FAILED) promise_reject(co->promise, co->sent);
}

static Value start_async(Function* f, Value self, u32 argc, const Value* argv) {
  Coroutine* co = coroutine_new(f, self, argc, argv);
  const Value promise = co->promise = promise_new();
  async_step(co, UNDEFINED, MODE_NEXT);
  return promise;
}

// Runs a built-in function that waits, as an async function does: what it throws rejects its promise.
static Value run_async(const BodyInfo* body, Value self, u32 argc, const Value* argv) { return start_async(FUNCTION(closure_new(&body->info, 0)), self, argc, argv); }

static Value js_await(Value v) {
  Coroutine* co = S->running;
  promise_react(promise_of(v), object(co), UNDEFINED, UNDEFINED, UNDEFINED, UNDEFINED);
  return coroutine_pause(UNDEFINED);
}

// Jobs

// `import()` of what the bundler did not find.
static Value js_import(Value name) {
  const Value promise = promise_new();
  promise_reject(promise, error_new(PROTO_TYPE_ERROR, str_concat(str_latin("Cannot find module ", 19), js_string(name))));
  return promise;
}

static void settle_target(Reaction* r, bool reject, Value v) {
  if (is_undefined(r->target)) return;
  if (is_kind(r->target, K_PROMISE) && is_undefined(r->resolve)) { if (reject) promise_reject(r->target, v); else promise_resolve(r->target, v); }
  else js_call1(reject ? r->reject : r->resolve, UNDEFINED, v);
}

static void run_job(Value kind, Value v) {
  Try frame;
  if (tag(kind) == T_SYMBOL) {
    const Vector* job = pointer(kind);
    Value functions[2];
    resolving_functions(job->items[0], functions);
    if (js_try(&frame) == 0) { js_call(job->items[2], job->items[1], 2, functions); js_leave(&frame); }
    else js_call1(functions[1], UNDEFINED, S->exception);
    return;
  }
  const bool rejected = kind & 1;
  Reaction* r = pointer(kind & ~1ull);
  if (is_kind(r->target, K_COROUTINE)) { async_step((Coroutine*)OBJ(r->target), v, rejected ? MODE_THROW : MODE_NEXT); return; }
  const Value handler = rejected ? r->rejected : r->fulfilled;
  if (!is_callable(handler)) { settle_target(r, rejected, v); return; }
  volatile bool failed = false;
  Value result;
  if (js_try(&frame) == 0) { result = js_call1(handler, UNDEFINED, v); js_leave(&frame); }
  else { failed = true; result = S->exception; }
  settle_target(r, failed, result);
}

// Runs up to `limit` jobs and returns whether more are left.
static bool run_jobs(u32 limit) {
  struct Jobs* jobs = &S->jobs;
  while (jobs->count && limit--) {
    const Value *job = jobs->items + jobs->first * 2, kind = job[0], v = job[1];
    jobs->first = (jobs->first + 1) % jobs->capacity;
    jobs->count--;
    run_job(kind, v);
  }
  return jobs->count;
}

static void mark_jobs(void) {
  for (u32 i = 0; i < S->jobs.count; i++) {
    const Value* job = S->jobs.items + (S->jobs.first + i) % S->jobs.capacity * 2;
    mark_cell(pointer(job[0] & ~1ull));
    mark(job[1]);
  }
}

// Promise

//= Promise.prototype[Symbol.toStringTag] "Promise"
//: new Promise(1) PROMISE
static Value promise_construct(Function* f, Value self, u32 argc, const Value* argv) {
  if (self != HOLE) js_type_error("Promise constructor cannot be invoked without 'new'");
  const Value target = js_take_new_target();
  if (!is_callable(argv[0])) js_type_error("Promise resolver is not a function");
  const Value promise = promise_new();
  OBJ(promise)->shape = shape_for(target, PROTO_PROMISE);
  Value functions[2];
  resolving_functions(promise, functions);
  Try frame;
  if (js_try(&frame) == 0) { js_call(argv[0], UNDEFINED, 2, functions); js_leave(&frame); }
  else js_call1(functions[1], UNDEFINED, S->exception);
  return promise;
}

// A promise that some constructor made, with the functions that settle it. For our own constructor
// both functions are undefined, and the promise is settled directly.
typedef struct Capability { Value promise, resolve, reject; } Capability;

static Value capability_function(Function* f, Value self, u32 argc, const Value* argv) {
  Vector* both = pointer(f->captured[0]);
  if (!is_undefined(both->items[0]) || !is_undefined(both->items[1])) js_type_error("Promise executor has already been invoked");
  both->items[0] = argv[0]; both->items[1] = argv[1];
  return UNDEFINED;
}
static const FunctionInfo capability_info = { capability_function, 0, 2, 2, 0 };

// `Promise` itself, once the program has read it as a value.
static Value read_promise(void) {
  Value made = 0;
  made = S->functions[B_promise_construct]; //? promise_construct
  return made ? made : UNDEFINED;
}
static bool is_our_promise(Value constructor) { return is_undefined(constructor) || is_builtin(constructor) || constructor == read_promise(); }

// What a static method of `Promise` was called on.
static Value this_constructor(Value self) {
  // Undefined is what a call written as `Promise.all` passes.
  if (!is_object(self) && !is_builtin(self) && !is_undefined(self)) js_type_error("Promise method called on a value that is not a constructor");
  return self;
}

static Capability capability_new(Value constructor) {
  if (is_our_promise(constructor)) return (Capability){ promise_new(), UNDEFINED, UNDEFINED };
  if (!is_constructor(constructor)) js_type_error("Promise constructor is not a constructor");
  const Value executor = closure_new(&capability_info, 1);
  Vector* both = vector_new(2);
  both->items[0] = both->items[1] = UNDEFINED;
  FUNCTION(executor)->captured[0] = object(both);
  const Value promise = js_new1(constructor, executor);
  if (!is_callable(both->items[0]) || !is_callable(both->items[1])) js_type_error("Promise resolve or reject function is not callable");
  return (Capability){ promise, both->items[0], both->items[1] };
}
static void capability_settle(Capability* c, bool reject, Value v) {
  if (is_undefined(c->resolve)) { if (reject) promise_reject(c->promise, v); else promise_resolve(c->promise, v); }
  else js_call1(reject ? c->reject : c->resolve, UNDEFINED, v);
}

// The constructor for what a method of a promise returns.
static Value promise_species(Value promise) {
  if (OBJ(promise)->shape == S->plain[PROTO_PROMISE]) return UNDEFINED;
  const Value constructor = js_get(promise, A_constructor);
  if (is_undefined(constructor)) return UNDEFINED;
  if (!is_object(constructor)) js_type_error("The constructor property is not an object");
  const Value species = js_get(constructor, SYM_species);
  return is_nullish(species) ? UNDEFINED : species;
}
//: get Promise[Symbol.species](0) F
//: get Array[Symbol.species](0) F
//: get Map[Symbol.species](0) F
//: get Set[Symbol.species](0) F
//: get ArrayBuffer[Symbol.species](0) F
//: get TypedArray[Symbol.species](0) F
static Value species_self(Function* f, Value self, u32 argc, const Value* argv) { return self; }

//: Promise.prototype.then(2) O
static Value promise_then(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_kind(self, K_PROMISE)) js_type_error("Promise.prototype.then called on incompatible receiver");
  Capability c = capability_new(promise_species(self));
  promise_react(self, c.promise, c.resolve, c.reject, argv[0], argv[1]);
  return c.promise;
}
//: Promise.prototype.catch(1) O
static Value promise_catch(Function* f, Value self, u32 argc, const Value* argv) { return js_invoke2(self, A_then, UNDEFINED, argv[0]); }

static Value return_captured(Function* f, Value self, u32 argc, const Value* argv) { return f->captured[0]; }
static Value throw_captured(Function* f, Value self, u32 argc, const Value* argv) { js_throw(f->captured[0]); }
static const FunctionInfo return_info = { return_captured, 0, 0, 0, 0 }, throw_info = { throw_captured, 0, 0, 0, 0 };
static Value finally_function(Function* f, Value self, u32 argc, const Value* argv) {
  const Value result = js_call0(f->captured[0], UNDEFINED);
  const Value after = closure_new(f->captured[2] == JS_TRUE ? &throw_info : &return_info, 1);
  FUNCTION(after)->captured[0] = argv[0];
  return js_invoke1(promise_from(f->captured[1], result), A_then, after);
}
static const FunctionInfo finally_info = { finally_function, 0, 1, 1, 0 };
//: Promise.prototype.finally(1) O
static Value promise_finally(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_object(self)) js_type_error("Promise.prototype.finally called on a non-object");
  if (!is_callable(argv[0])) return js_invoke2(self, A_then, argv[0], argv[0]);
  const Value species = promise_species(self);
  Value both[2];
  for (int i = 0; i < 2; i++) {
    both[i] = closure_new(&finally_info, 3);
    FUNCTION(both[i])->captured[0] = argv[0]; FUNCTION(both[i])->captured[1] = species; FUNCTION(both[i])->captured[2] = boolean(i);
  }
  return js_invoke2(self, A_then, both[0], both[1]);
}

static Value promise_from(Value constructor, Value v) {
  if (is_our_promise(constructor)) return promise_of(v);
  if (is_kind(v, K_PROMISE) && js_get(v, A_constructor) == constructor) return v;
  Capability c = capability_new(constructor);
  capability_settle(&c, false, v);
  return c.promise;
}
//: Promise.resolve(1) O
static Value promise_resolved(Function* f, Value self, u32 argc, const Value* argv) { return promise_from(this_constructor(self), argv[0]); }
//: Promise.reject(1) O
static Value promise_rejected(Function* f, Value self, u32 argc, const Value* argv) {
  Capability c = capability_new(this_constructor(self));
  capability_settle(&c, true, argv[0]);
  return c.promise;
}
//: Promise.withResolvers(0) O
static Value promise_with_resolvers(Function* f, Value self, u32 argc, const Value* argv) {
  Capability c = capability_new(this_constructor(self));
  const Value result = js_plain();
  Value functions[2] = { c.resolve, c.reject };
  if (is_undefined(c.resolve)) resolving_functions(c.promise, functions);
  js_define(result, A_promise, c.promise, P_PLAIN);
  js_define(result, A_resolve, functions[0], P_PLAIN);
  js_define(result, A_reject, functions[1], P_PLAIN);
  return result;
}

//: Promise.try(1) O
static Value promise_try(Function* f, Value self, u32 argc, const Value* argv) {
  const Value constructor = this_constructor(self);
  Try frame;
  if (js_try(&frame)) {
    Capability c = capability_new(constructor);
    capability_settle(&c, true, S->exception);
    return c.promise;
  }
  const Value result = js_call(argv[0], UNDEFINED, argc ? argc - 1 : 0, argv + 1);
  js_leave(&frame);
  return promise_from(constructor, result);
}

// `all`, `allSettled`, `any` and `race`. The state shared by an iteration's functions is a vector of
// what to settle, the list of results, and how many are still to come.
enum Combine { COMBINE_ALL, COMBINE_SETTLED, COMBINE_ANY, COMBINE_RACE };
enum { SHARED_PROMISE, SHARED_RESOLVE, SHARED_REJECT, SHARED_RESULTS, SHARED_LEFT, SHARED_COUNT };

static void combined(Vector* shared, enum Combine kind) {
  const double left = to_double(shared->items[SHARED_LEFT]) - 1;
  shared->items[SHARED_LEFT] = number(left);
  if (left) return;
  Capability c = { shared->items[SHARED_PROMISE], shared->items[SHARED_RESOLVE], shared->items[SHARED_REJECT] };
  if (kind != COMBINE_ANY) { capability_settle(&c, false, shared->items[SHARED_RESULTS]); return; }
  const Value error = error_new(PROTO_AGGREGATE_ERROR, str_latin("All promises were rejected", 26));  //? AGGREGATE_ERROR
  js_define(error, A_errors, shared->items[SHARED_RESULTS], P_WRITABLE | P_CONFIGURABLE);  //? AGGREGATE_ERROR
  capability_settle(&c, true, error);  //? AGGREGATE_ERROR
}
// Captures the shared state, its own index, which kind of result it takes, and whether it ran.
static Value combine_function(Function* f, Value self, u32 argc, const Value* argv) {
  Vector* used = pointer(f->captured[3]);
  if (used->items[0] == JS_TRUE) return UNDEFINED;
  used->items[0] = JS_TRUE;
  Vector* shared = pointer(f->captured[0]);
  const u32 kind = to_double(f->captured[2]);
  Value v = argv[0];
  if ((kind & 3) == COMBINE_SETTLED) {
    const bool rejected = kind & 4;
    v = js_plain();
    js_define(v, A_status, rejected ? TEXT(rejected) : TEXT(fulfilled), P_PLAIN);
    js_define(v, rejected ? A_reason : A_value, argv[0], P_PLAIN);
  }
  ARR(shared->items[SHARED_RESULTS])->items->items[(u32)to_double(f->captured[1])] = v;
  combined(shared, kind & 3);
  return UNDEFINED;
}
static const FunctionInfo combine_info = { combine_function, 0, 1, 1, 0 };

static Value combine(Value constructor, Value iterable, enum Combine kind) {
  Capability c = capability_new(this_constructor(constructor));
  Try frame;
  if (js_try(&frame)) { capability_settle(&c, true, S->exception); return c.promise; }
  // HOLE stands for our own `resolve`, which only a program that has read `Promise` can have replaced.
  Value resolve = HOLE;
  if (!is_our_promise(constructor)) resolve = js_get(constructor, A_resolve);
  else if (!is_undefined(read_promise())) {
    constructor = read_promise();
    resolve = js_get(constructor, A_resolve);
    if (is_builtin(resolve) ? builtins[(u32)resolve].code == promise_resolved : is_kind(resolve, K_FUNCTION) && FUNCTION(resolve)->info->code == promise_resolved) resolve = HOLE; //? promise_resolved
  }
  if (resolve != HOLE && !is_callable(resolve)) js_type_error("Promise resolve is not a function");
  Vector* shared = vector_new(SHARED_COUNT);
  shared->items[SHARED_PROMISE] = c.promise; shared->items[SHARED_RESOLVE] = c.resolve; shared->items[SHARED_REJECT] = c.reject;
  shared->items[SHARED_RESULTS] = js_array(0, NULL);
  shared->items[SHARED_LEFT] = integer(1);
  Value functions[2] = { c.resolve, c.reject };
  if (is_undefined(c.resolve)) resolving_functions(c.promise, functions);
  Iterator it;
  js_iterate(&it, iterable);
  u32 index = 0;
  for (Value v; (v = js_step(&it)) != HOLE; index++) {
    const Value each = resolve == HOLE ? promise_of(v) : js_call1(resolve, constructor, v);
    Value both[2] = { functions[0], functions[1] };
    if (kind != COMBINE_RACE) {
      array_push(ARR(shared->items[SHARED_RESULTS]), UNDEFINED);
      shared->items[SHARED_LEFT] = number(to_double(shared->items[SHARED_LEFT]) + 1);
      Vector* used = vector_new(1);
      used->items[0] = JS_FALSE;
      for (int i = 0; i < 2; i++) {
        if (kind == COMBINE_ALL && i || kind == COMBINE_ANY && !i) continue;
        both[i] = closure_new(&combine_info, 4);
        Value* held = FUNCTION(both[i])->captured;
        held[0] = object(shared); held[1] = integer(index); held[2] = integer(kind | i << 2); held[3] = object(used);
      }
    }
    js_invoke2(each, A_then, both[0], both[1]);
  }
  if (kind != COMBINE_RACE) combined(shared, kind);
  js_leave(&frame);
  return c.promise;
}
//: Promise.all(1) O
static Value promise_all(Function* f, Value self, u32 argc, const Value* argv) { return combine(self, argv[0], COMBINE_ALL); }
//: Promise.allSettled(1) O
static Value promise_all_settled(Function* f, Value self, u32 argc, const Value* argv) { return combine(self, argv[0], COMBINE_SETTLED); }
//: Promise.any(1) O
static Value promise_any(Function* f, Value self, u32 argc, const Value* argv) { (void)PROTO_AGGREGATE_ERROR; return combine(self, argv[0], COMBINE_ANY); }
//: Promise.race(1) O
static Value promise_race(Function* f, Value self, u32 argc, const Value* argv) { return combine(self, argv[0], COMBINE_RACE); }
