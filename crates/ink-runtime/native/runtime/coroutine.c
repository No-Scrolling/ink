// Generators and async functions run on stacks of their own, so the compiler treats their bodies like
// any other function: stopping one is a call that returns later.

//= GENERATOR_FUNCTION.prototype PROTO_GENERATOR
//= GENERATOR_FUNCTION[Symbol.toStringTag] "GeneratorFunction"
//= GENERATOR[Symbol.toStringTag] "Generator"

#define STACK_BYTES (1u << 20)
#define STACKS_AT_ONCE 64
// How many stacks may be taken before looking for the ones that nothing can resume.
#define FEWEST_STACKS 512
// The least memory that a stack in use holds.
#define STACK_LEAST 8192
// Coroutines that run each other, as when an async function calls itself. Each has a stack to fill, so their
// number is what a program without end would exhaust.
#define MOST_NESTED 2048
// Room for what the runtime, the C library and functions that call each other directly do below the last check.
#define STACK_MARGIN (192u << 10)

enum Mode { MODE_NEXT, MODE_THROW, MODE_RETURN };
enum { CO_NEW, CO_SUSPENDED, CO_RUNNING, CO_DONE, CO_FAILED };
// Thrown to leave a generator early. No `catch` sees it.
#define RETURNING (HOLE + 1)

typedef struct Coroutine {
  Cell cell;
  u8 *stack, state, mode;
  u32 argc, depth;
  uintptr_t sp, resumer_sp, resumer_top;
  struct Coroutine *outer, *next, **link;  // `link` points at what points here, in the list of those with stacks.
  Try* top;
  Iterator* iterators;
  Function* function;
  Value self, sent, returned, promise;
  Value argv[];
} Coroutine;

// Saves what a call must keep, then goes on where `to` was saved.
__attribute__((naked, noinline)) static void switch_stack(uintptr_t* from, uintptr_t to) {
  __asm__(
    "stp x29, x30, [sp, #-160]!\n"
    "stp x19, x20, [sp, #16]\n"
    "stp x21, x22, [sp, #32]\n"
    "stp x23, x24, [sp, #48]\n"
    "stp x25, x26, [sp, #64]\n"
    "stp d8, d9, [sp, #96]\n"
    "stp d10, d11, [sp, #112]\n"
    "stp d12, d13, [sp, #128]\n"
    "stp d14, d15, [sp, #144]\n"
    "mov x9, sp\n"
    "str x9, [x0]\n"
    "mov sp, x1\n"
    "ldp x19, x20, [sp, #16]\n"
    "ldp x21, x22, [sp, #32]\n"
    "ldp x23, x24, [sp, #48]\n"
    "ldp x25, x26, [sp, #64]\n"
    "ldp d8, d9, [sp, #96]\n"
    "ldp d10, d11, [sp, #112]\n"
    "ldp d12, d13, [sp, #128]\n"
    "ldp d14, d15, [sp, #144]\n"
    "ldp x29, x30, [sp], #160\n"
    "ret\n");
}

static u8* take_stack(void) {
  if (S->stacks >= S->stacks_kept * 2 + FEWEST_STACKS) gc_collect();
  S->stacks++;
  if (!S->free_stacks) {
    u8* all = mmap(NULL, (size_t)STACK_BYTES * STACKS_AT_ONCE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON | MAP_NORESERVE, -1, 0);
    if (all == MAP_FAILED) out_of_memory();
    // The last word of all links to what was mapped before, and the one before the last of each free stack to
    // the next free one.
    void** mapped = (void**)(all + (size_t)STACKS_AT_ONCE * STACK_BYTES - 8);
    *mapped = S->mapped_stacks;
    S->mapped_stacks = mapped;
    for (u32 i = STACKS_AT_ONCE; i--;) {
      void** link = (void**)(all + (size_t)(i + 1) * STACK_BYTES - 16);
      *link = S->free_stacks;
      S->free_stacks = link;
    }
  }
  void** link = S->free_stacks;
  S->free_stacks = *link;
  return (u8*)link + 16 - STACK_BYTES;
}
static void give_stack(Coroutine* co) {
  ALLOW((void*)co->sp, (uintptr_t)co->stack + STACK_BYTES - co->sp);
  *co->link = co->next;
  if (co->next) co->next->link = co->link;
  S->stacks--;
  void** link = (void**)(co->stack + STACK_BYTES - 16);
  *link = S->free_stacks;
  S->free_stacks = link;
  co->stack = NULL;
}

static void release_free_stacks(void) {
  // The page that holds the link stays.
  for (void** link = S->free_stacks; link; link = *link) madvise((u8*)link + 16 - STACK_BYTES, STACK_BYTES - 16384, MADV_DONTNEED);
}

static void unmap_stacks(Instance* instance) {
  for (void **mapped = instance->mapped_stacks, **next; mapped; mapped = next) {
    next = *mapped;
    u8* all = (u8*)mapped + 8 - (size_t)STACKS_AT_ONCE * STACK_BYTES;
    ALLOW(all, (size_t)STACKS_AT_ONCE * STACK_BYTES);
    munmap(all, (size_t)STACKS_AT_ONCE * STACK_BYTES);
  }
}

static void set_limit(uintptr_t limit) {
  __atomic_store_n(&S->stack_limit, limit, __ATOMIC_SEQ_CST);
  // Whoever stops the program sets a flag and then raises the limit, which this may have undone.
  if (host_stopped()) __atomic_store_n(&S->stack_limit, UINTPTR_MAX, __ATOMIC_SEQ_CST);
}

// Where the thread's own stack ends while a coroutine runs.
static uintptr_t thread_stack(void) {
  uintptr_t sp = 0;
  for (Coroutine* co = S->running; co; co = co->outer) sp = co->resumer_sp;
  return sp;
}

static void suspend(Coroutine* co) { switch_stack(&co->sp, co->resumer_sp); }

__attribute__((noinline, noreturn)) static void coroutine_main(void) {
  Coroutine* const co = S->running;
  Try frame;
  if (js_try(&frame) == 0) {
    const Code body = ((const BodyInfo*)co->function->info)->body;
    co->sent = body(co->function, co->self, co->argc, co->argv);
    js_leave(&frame);
    co->state = CO_DONE;
  } else {
    co->state = CO_FAILED;
    co->sent = S->exception;
    if (S->exception == RETURNING) { co->state = CO_DONE; co->sent = co->returned; }
  }
  suspend(co);
  __builtin_unreachable();
}

static Coroutine* coroutine_new(Function* f, Value self, u32 argc, const Value* argv) {
  const u32 room = argc > f->info->parameters ? argc : f->info->parameters, count = room < FEWEST_ARGUMENTS ? FEWEST_ARGUMENTS : room;
  Coroutine* co = gc_alloc(sizeof(Coroutine) + count * 8, K_COROUTINE);
  co->function = f;
  co->self = self;
  co->argc = argc;
  co->cell.length = count;
  co->promise = co->sent = co->returned = UNDEFINED;
  for (u32 i = 0; i < count; i++) co->argv[i] = i < argc ? argv[i] : UNDEFINED;
  return co;
}

// Runs a coroutine until it stops itself or ends. `state` then tells which, and `sent` holds what it gave.
static void coroutine_resume(Coroutine* co, Value sent, enum Mode mode) {
  co->depth = S->running ? S->running->depth + 1 : 0;
  if (co->depth == MOST_NESTED) js_stack_overflow();
  if (co->state == CO_NEW) {
    co->stack = take_stack();
    co->next = S->coroutines;
    if (co->next) co->next->link = &co->next;
    co->link = &S->coroutines;
    S->coroutines = co;
    // As `switch_stack` leaves a stack, with the start of the body to return to.
    u64* saved = (u64*)(co->stack + STACK_BYTES - 16 - 160);
    memset(saved, 0, 160);
    saved[1] = (u64)(uintptr_t)coroutine_main;
    co->sp = (uintptr_t)saved;
  }
  co->state = CO_RUNNING;
  co->mode = mode;
  co->sent = sent;
  co->outer = S->running;
  co->resumer_top = S->stack_top;
  Try* const top = S->top;
  Iterator* const iterators = S->iterators;
  const uintptr_t limit = __atomic_load_n(&S->stack_limit, __ATOMIC_RELAXED);
  S->running = co;
  S->top = co->top;
  S->iterators = co->iterators;
  S->stack_top = (uintptr_t)co->stack + STACK_BYTES;
  set_limit((uintptr_t)co->stack + STACK_MARGIN);
  switch_stack(&co->resumer_sp, co->sp);
  co->top = S->top;
  co->iterators = S->iterators;
  S->running = co->outer;
  S->top = top;
  S->iterators = iterators;
  S->stack_top = co->resumer_top;
  set_limit(limit);
  if (co->state >= CO_DONE) give_stack(co);
}

// Stops the running coroutine, giving `v` to whoever resumed it. Returns what it is resumed with.
static Value coroutine_pause(Value v) {
  Coroutine* co = S->running;
  co->sent = v;
  co->state = CO_SUSPENDED;
  suspend(co);
  if (co->mode == MODE_THROW) js_throw(co->sent);
  if (co->mode == MODE_RETURN) { co->returned = co->sent; js_throw(RETURNING); }
  return co->sent;
}
// The start of each `catch` in a generator.
static void js_pass_return(void) { if (S->exception == RETURNING) js_throw(RETURNING); }

// Every stack in use, for the collector. `sp` is where the running one ends.
static void mark_stacks(uintptr_t sp) {
  mark_stack(sp, S->stack_top);
  for (Coroutine* co = S->running; co; co = co->outer) { mark_cell(co); mark_stack(co->resumer_sp, co->resumer_top); }
}
static void mark_coroutine(Coroutine* co) {
  mark_cell(co->function); mark(co->self); mark(co->sent); mark(co->returned); mark(co->promise); mark_values(co->argv, co->cell.length);
  if (co->state == CO_SUSPENDED) mark_stack(co->sp, (uintptr_t)co->stack + STACK_BYTES);
}
// Takes back the stacks of coroutines that nothing can resume.
static void sweep_coroutines(void) {
  for (Coroutine *co = S->coroutines, *next; co; co = next) {
    next = co->next;
    if (!is_marked(co)) give_stack(co);
  }
  S->stacks_kept = S->stacks;
}

// Generators

typedef struct Generator { Obj obj; Coroutine* co; } Generator;

// Stands in a generator's `promise` when what it gives out is another iterator's whole result.
#define PASSING JS_TRUE

static Value generator_new(Function* f, Value self, u32 argc, const Value* argv, enum Proto usual, u8 flags) {
  Coroutine* co = coroutine_new(f, self, argc, argv);
  co->cell.flags = flags;
  // Parameters with patterns and defaults get their values now, not at the first `next`.
  if (f->info->flags & F_PREPARES) {
    coroutine_resume(co, UNDEFINED, MODE_NEXT);
    if (co->state == CO_FAILED) js_throw(co->sent);
  }
  Generator* g = (Generator*)object_alloc(sizeof(Generator), K_GENERATOR, usual);
  const Value proto = js_get(object(f), A_prototype);
  if (is_object(proto)) g->obj.shape = shape_of_proto(proto);
  g->co = co;
  return object(g);
}
static Value start_generator(Function* f, Value self, u32 argc, const Value* argv) { return generator_new(f, self, argc, argv, PROTO_GENERATOR, 0); }
static void js_ready(void) { coroutine_pause(UNDEFINED); }
static void mark_generator(Obj* o) { mark_cell(((Generator*)o)->co); }

static Value generator_resume(Value self, Value sent, enum Mode mode) {
  Coroutine* co = is_kind(self, K_GENERATOR) ? ((Generator*)OBJ(self))->co : NULL;
  if (!co || co->cell.flags) js_type_error("next method called on incompatible receiver");
  if (co->state == CO_RUNNING) js_type_error("Generator is already running");
  if (co->state == CO_NEW && mode != MODE_NEXT) co->state = CO_DONE;
  if (co->state >= CO_DONE) {
    if (mode == MODE_THROW) js_throw(sent);
    return iterator_result(mode == MODE_RETURN ? sent : UNDEFINED, true);
  }
  coroutine_resume(co, sent, mode);
  if (co->state == CO_FAILED) js_throw(co->sent);
  if (co->promise == PASSING) { co->promise = UNDEFINED; return co->sent; }
  return iterator_result(co->sent, co->state == CO_DONE);
}
//: GENERATOR.next(1) O
static Value generator_next(Function* f, Value self, u32 argc, const Value* argv) { return generator_resume(self, argv[0], MODE_NEXT); }
//: GENERATOR.throw(1) O
static Value generator_throw(Function* f, Value self, u32 argc, const Value* argv) { return generator_resume(self, argv[0], MODE_THROW); }
//: GENERATOR.return(1) O
static Value generator_return(Function* f, Value self, u32 argc, const Value* argv) { return generator_resume(self, argv[0], MODE_RETURN); }

static Value js_yield(Value v) { return coroutine_pause(v); }

// `yield*` passes everything on to another iterator.
static Value js_yield_all(Value iterable) {
  const Value it = js_call0(js_get(iterable, SYM_iterator), iterable);
  const Value next = js_get(it, A_next);
  Value sent = UNDEFINED;
  enum Mode mode = MODE_NEXT;
  for (;;) {
    Value result;
    if (mode == MODE_NEXT) result = js_call1(next, it, sent);
    else {
      const Value method = js_get(it, mode == MODE_THROW ? A_throw : A_return);
      if (is_nullish(method)) {
        if (mode == MODE_RETURN) { S->running->returned = sent; js_throw(RETURNING); }
        const Value close = js_get(it, A_return);
        if (!is_nullish(close)) js_call0(close, it);
        js_type_error("The iterator does not provide a 'throw' method");
      }
      result = js_call1(method, it, sent);
    }
    if (!is_object(result)) js_type_error("Iterator result is not an object");
    if (js_truthy(js_get(result, A_done))) {
      const Value v = js_get(result, A_value);
      if (mode != MODE_RETURN) return v;
      S->running->returned = v;
      js_throw(RETURNING);
    }
    Coroutine* co = S->running;
    co->sent = result;
    co->promise = PASSING;
    co->state = CO_SUSPENDED;
    suspend(co);
    sent = co->sent;
    mode = co->mode;
  }
}
