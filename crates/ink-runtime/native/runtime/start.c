// An instance of a program: its built-in objects, and the calls the host makes.

static void read_atoms(void) {
  rehash_atoms(1024);
  // What a gap among an object's properties has for a key.
  add_atom(UNDEFINED, 0);
  const u8* at = atom_text;
  for (u32 i = 0; i < STRING_COUNT; i++) {
    u32 length = 0;
    for (u32 shift = 0;; shift += 7) { length |= (*at & 127) << shift; if (!(*at++ & 128)) break; }
    const bool wide = length & 1;
    Str* s = str_alloc(length >> 1, wide);
    memcpy(s->chars, at, (size_t)(length >> 1) << wide);
    at += (size_t)(length >> 1) << wide;
    if (S->atom_count > S->atom_mask) rehash_atoms((S->atom_mask + 1) * 2);
    s->atom = add_atom(string(s), str_hash(s));
    S->texts[s->atom] = string(s);
  }
  // Then the well-known symbols, with their descriptions, and private names.
  for (u32 i = 0; S->atom_count < ATOM_COUNT; i++) {
    const Key key = add_atom(HOLE, 0);
    if (i < SYMBOL_COUNT) S->atoms[key].value = ATOM_VALUE(symbol_descriptions[i]);
    S->atoms[key].next = NOT_INDEX;
  }
}

// Adds what the program uses to a built-in object.
static void install(Value target, u32 holder) {
  const Install* entry = installs;
  while (!(entry->kind == INSTALL_HOLDER && entry->value == holder)) if (entry++->value == HOLDER_COUNT && entry[-1].kind == INSTALL_HOLDER) return;
  // One shape for this object alone, so that adding to it leaves nothing behind.
  if (!(OBJ(target)->shape->cell.flags & SHAPE_UNIQUE)) OBJ(target)->shape = shape_unique(OBJ(target)->shape);
  for (entry++; entry->kind != INSTALL_HOLDER; entry++) {
    if (entry->kind == INSTALL_GET) js_define_accessor(target, entry->name, entry->value, HOLE, P_CONFIGURABLE);
    else if (entry->kind == INSTALL_SET) js_define_accessor(target, entry->name, HOLE, entry->value, P_CONFIGURABLE);
    else if (entry->kind == INSTALL_TEXT) js_define(target, entry->name, ATOM_VALUE(entry->value), is_symbol_key(entry->name) ? P_CONFIGURABLE : P_WRITABLE | P_CONFIGURABLE);
    else if (entry->kind == INSTALL_PROTO) js_define(target, entry->name, S->protos[entry->value], P_CONFIGURABLE);
    else js_define(target, entry->name, entry->value, entry->kind == INSTALL_CONSTANT ? 0 : P_WRITABLE | P_CONFIGURABLE);
  }
}

// Prototypes that inherit from another than `Object.prototype`.
#define PARENT(child, parent) [PROTO_##child] = PROTO_##parent
static const u8 parents[PROTO_COUNT] = {
  PARENT(TYPE_ERROR, ERROR), PARENT(RANGE_ERROR, ERROR), PARENT(SYNTAX_ERROR, ERROR), PARENT(REFERENCE_ERROR, ERROR),
  PARENT(URI_ERROR, ERROR), PARENT(EVAL_ERROR, ERROR), PARENT(AGGREGATE_ERROR, ERROR), PARENT(SUPPRESSED_ERROR, ERROR),
  PARENT(ARRAY_ITERATOR, ITERATOR), PARENT(MAP_ITERATOR, ITERATOR), PARENT(SET_ITERATOR, ITERATOR), PARENT(STRING_ITERATOR, ITERATOR),
  PARENT(REGEXP_ITERATOR, ITERATOR), PARENT(ITERATOR_HELPER, ITERATOR), PARENT(GENERATOR, ITERATOR), PARENT(ASYNC_GENERATOR, ASYNC_ITERATOR),
  PARENT(ASYNC_FUNCTION, FUNCTION), PARENT(GENERATOR_FUNCTION, FUNCTION), PARENT(ASYNC_GENERATOR_FUNCTION, FUNCTION),
  PARENT(INT8, TYPED), PARENT(UINT8, TYPED), PARENT(UINT8C, TYPED), PARENT(INT16, TYPED), PARENT(UINT16, TYPED), PARENT(INT32, TYPED),
  PARENT(UINT32, TYPED), PARENT(FLOAT16, TYPED), PARENT(FLOAT32, TYPED), PARENT(FLOAT64, TYPED), PARENT(BIGINT64, TYPED), PARENT(BIGUINT64, TYPED),
};

static void make_builtins(void) {
  S->empty = shape_new(JS_NULL);
  S->nothing = object_new(S->empty, 1);
  SLOT(object(S->nothing), 0) = UNDEFINED;
  for (u32 i = 0; i < PROTO_COUNT; i++) S->protos[i] = object(object_new(S->empty, 0));
  S->protos[PROTO_FUNCTION] = closure_new(&nothing_info, 0);  //? function_construct
  for (u32 i = 0; i < PROTO_COUNT; i++) {
    Obj* o = OBJ(S->protos[i]);
    o->shape = shape_new(i ? S->protos[parents[i]] : JS_NULL);
    o->shape->cell.flags = SHAPE_UNIQUE;
    o->cell.flags |= SHAPE_PROTO;
    S->plain[i] = shape_of_proto(S->protos[i]);
  }
  for (u32 i = 0; i < PROTO_COUNT; i++) install(S->protos[i], i);
  S->global = object(object_new(S->plain[PROTO_OBJECT], 0));
  install(S->global, HOLDER_GLOBAL);
#ifdef NAMESPACES
  static const u32 namespaces[][2] = { NAMESPACES };
  for (u32 i = 0; i < sizeof namespaces / sizeof *namespaces; i++) {
    const Value space = js_plain();
    install(space, namespaces[i][1]);
    js_define(S->global, namespaces[i][0], space, P_WRITABLE | P_CONFIGURABLE);
  }
#endif
}

// The function object of a built-in, the same one each time.
static Value builtin_value(u32 index) {
  Value* made = &S->functions[index];
  if (*made) return *made;
  const Builtin* info = &builtins[index];
  *made = closure_new(info, 0);
  if (info->flags & F_CONSTRUCTOR) {
    const enum Proto proto = info->flags >> 8;
    if (parents[proto]) for (u32 i = 0; i < BUILTIN_COUNT; i++) if (builtins[i].flags & F_CONSTRUCTOR && builtins[i].flags >> 8 == parents[proto]) js_set_prototype(*made, builtin_value(i));
    // Naming PROTO_PROXY outside a conditional line would link all of Proxy into every program.
    bool prototype = true;
    prototype = proto != PROTO_PROXY;  //? PROXY
    if (prototype) js_define(*made, A_prototype, S->protos[proto], 0);
    install(*made, HOLDER_STATIC(proto));
  }
  return *made;
}

static void mark_program(void) {
  mark_values(S->globals, GLOBAL_COUNT);
  mark_values(S->sites, SITE_COUNT);
  mark_values(S->protos, PROTO_COUNT);
  mark_values(S->functions, BUILTIN_COUNT);
  mark_values(S->locale, LOCALE_COUNT);  //? locale_set
  mark(S->global); mark(S->new_target); mark(S->exception); mark(S->thrown); mark(S->rejected); mark(S->timers); mark(S->symbols);
  for (u32 i = 0; i < PROTO_COUNT; i++) mark_cell(S->plain[i]);
  for (Key key = 1; key < S->atom_count; key++) if (key < ATOM_COUNT || is_symbol_key(key)) mark(S->atoms[key].value);
  mark_jobs();
}

// Ends the call in progress, whatever the program would do about it.
__attribute__((noreturn)) static void die(const char* message) {
  snprintf(S->message, sizeof S->message, "%s", message);
  S->failed = true;
  unwind_to(&S->guard, UINTPTR_MAX);
}
static bool host_stopped(void) { return __atomic_load_n(S->host->stopped, __ATOMIC_SEQ_CST); }

static void report(InkBytes message) {
  S->failed = true;
  HOST_CALL(fail)(S->host->context, message);
}

// Only a program with `console` has the code that shows an object.
static void build_uncaught(Builder* b, Value v) {
  if (true) { build_shown(b, v, &(Around){ 0 }); return; }  //? console_write
  if (!is_kind(v, K_ERROR)) {
    const char* quote = is_string(v) ? "\"" : "";
    build_text(b, quote);
    build_str(b, is_symbol(v) ? STR(symbol_text(v)) : js_string(v));
    build_text(b, quote);
    return;
  }
  build_stack(b, v);
  Found cause = { v, 0 };  //? A_cause
  // A cause can have itself for one.
  for (u32 i = 0; i < 5 && is_object(cause.value) && own_property(OBJ(cause.value), A_cause, &cause); i++) {  //? A_cause
    build_text(b, "\nCaused by: ");  //? A_cause
    if (is_kind(cause.value, K_ERROR)) build_stack(b, cause.value); else build_str(b, js_string(cause.value));  //? A_cause
  }  //? A_cause
}

static Str* describe(Value v, bool rejection) {
  Builder b = { 0 };
  if (!is_kind(v, K_ERROR)) build_text(&b, rejection ? "Unhandled promise rejection: " : "Uncaught ");
  build_uncaught(&b, v);
  if (v == S->thrown && S->place_count) build_places(&b, S->places, S->place_count);
  return build_end(&b);
}

// UTF-8 of a string for the host. The collector owns the memory, and nothing collects before the host is done.
static InkBytes host_text(Str* s) {
  const size_t length = str_to_utf8(s, NULL);
  if (length == s->cell.length && !(s->cell.flags & STR_WIDE)) return (InkBytes){ str_chars(s), length };
  Bytes* bytes = gc_alloc(sizeof(Bytes) + length, K_BYTES);
  bytes->cell.length = length;
  str_to_utf8(s, bytes->bytes);
  return (InkBytes){ bytes->bytes, length };
}

static void report_value(Value v, bool rejection) {
  Try frame;
  if (js_try(&frame) == 0) { report(host_text(describe(v, rejection))); js_leave(&frame); }
  else report((InkBytes){ (const u8*)"Uncaught exception", 18 });
}

#define MAIN_STACK (1024u * 1024u)

typedef int32_t (*Body)(void* context);
typedef struct Entering { Body body; void* context; } Entering;

// Runs a call from the host, failing it on whatever the program does not catch.
__attribute__((noinline)) static int32_t enter_guarded(const Entering* entering) {
  if (S->failed) return INK_FAILED;
  S->stack_top = S->main_top = (uintptr_t)__builtin_frame_address(0);
  S->running = NULL;
  S->iterators = NULL;
  S->top = NULL;
  S->turn++;  //? WEAKREF
  set_limit(S->main_top - MAIN_STACK);
  if (host_stopped()) { report((InkBytes){ (const u8*)"InternalError: interrupted", 26 }); return INK_FAILED; }
  if (js_try(&S->guard)) {
    ALLOW((void*)(S->main_top - MAIN_STACK), (uintptr_t)__builtin_frame_address(0) - S->main_top + MAIN_STACK);
    S->running = NULL;
    if (S->thrown == HOLE) write_places(S->message + strlen(S->message), S->places, S->place_count);
    report((InkBytes){ (const u8*)S->message, strlen(S->message) });
    return INK_FAILED;
  }
  Try frame;
  if (js_try(&frame)) { report_value(S->exception, false); return INK_FAILED; }
  return entering->body(entering->context);
}

// In assembly because C cannot say it: the compiler puts a register variable's register back when a
// function that assigns it returns, and may read its old value after assigning the new one.
__attribute__((naked, noinline)) static int32_t enter_with(Instance* instance, const Entering* entering) {
  __asm__(
    "stp x29, x30, [sp, #-32]!\n"
    "mov x29, sp\n"
    "stp x27, x28, [sp, #16]\n"
    "mov x28, x0\n"
    "ldr x27, [x0, %1]\n"
    "mov x0, x1\n"
    "bl %0\n"
    "ldp x27, x28, [sp, #16]\n"
    "ldp x29, x30, [sp], #32\n"
    "ret\n" : : "S"(enter_guarded), "i"(offsetof(Instance, read)));
}
static int32_t enter(InkInstance* instance, Body body, void* context) { return enter_with((Instance*)instance, &(Entering){ body, context }); }

static InkInstance* program_create(const InkHost* host, uint32_t entry) {
  u8* memory = calloc(1, CACHE_BYTES + sizeof(Instance));
  if (!memory) return NULL;
  Instance* instance = (Instance*)(memory + CACHE_BYTES);
  instance->host = host;
  instance->read = js_get;
  instance->entry = entry;
  instance->functions = calloc(BUILTIN_COUNT + 1, sizeof(Value));
  instance->heap = heap_create();
  if (!instance->functions || !instance->heap) return NULL;
  return (InkInstance*)instance;
}

static int32_t start_body(void* context) {
  S->rejected = S->new_target = S->timers = UNDEFINED;
  read_atoms();
  make_builtins();
  S->started = true;
  run_program();
  return INK_DONE;
}
static int32_t program_start(InkInstance* instance) { return enter(instance, start_body, NULL); }

static Value read_message(InkBytes message, bool in_short) {
  S->in = message;
  S->in_short = in_short;
  return read_value(*in_bytes(1));
}

// What the program gets in place of a message that there is no room for: an answer becomes one that failed, and
// anything else is left out, as nothing waits for it.
#define NO_ROOM "There is not enough memory for the answer"
static Value refused_message(InkBytes message) {
  const Value start = read_message(message, true);
  if (!is_object(start) || !is_number(js_get(start, A_id)) || js_atom(string(js_string(js_get(start, A_type)))) != A_result) {
    console_write(TEXT(error), 1, ARGUMENTS(string(str_latin("There was not enough memory for a message", 41))));  //? console_write
    return UNDEFINED;
  }
  const Value answer = js_plain();
  js_define(answer, A_type, TEXT(result), P_PLAIN);
  js_define(answer, A_id, js_get(start, A_id), P_PLAIN);
  js_define(answer, A_kind, TEXT(memory), P_PLAIN);
  js_define(answer, A_message, string(str_latin(NO_ROOM, sizeof NO_ROOM - 1)), P_PLAIN);
  return answer;
}

typedef struct Delivery { InkBytes message; const InkBytes* bytes; } Delivery;
static int32_t receive_body(void* context) {
  const Delivery* input = context;
  Value message, bytes = UNDEFINED;
  Try frame;
  if (js_try(&frame) == 0) {
    message = read_message(input->message, false);
    if (input->bytes) bytes = typed_from_bytes(input->bytes->data, input->bytes->length);  //? UINT8
    js_leave(&frame);
  } else {
    message = refused_message(input->message);
    if (is_undefined(message)) return INK_DONE;
    bytes = UNDEFINED;
  }
  js_run2(js_get(S->global, A___inkReceive), message, bytes);
  return INK_DONE;
}
static int32_t program_receive(InkInstance* instance, InkBytes message, const InkBytes* bytes) { return enter(instance, receive_body, &(Delivery){ message, bytes }); }

typedef struct Settlement { double id; const InkBytes *value, *kind, *message; int32_t retryable; } Settlement;
static Value optional_text(const InkBytes* text) { return text ? string(str_utf8(text->data, text->length)) : UNDEFINED; }
static int32_t resolve_body(void* context) {
  const Settlement* result = context;
  Value argv[5] = { number(result->id), UNDEFINED, UNDEFINED, UNDEFINED, result->retryable < 0 ? UNDEFINED : boolean(result->retryable) };
  Try frame;
  if (js_try(&frame) == 0) {
    argv[1] = optional_text(result->value);
    argv[2] = optional_text(result->kind);
    argv[3] = optional_text(result->message);
    js_leave(&frame);
  } else {
    argv[1] = UNDEFINED;
    argv[2] = TEXT(memory);
    argv[3] = string(str_latin(NO_ROOM, sizeof NO_ROOM - 1));
  }
  const Value resolver = js_get(S->global, A___inkResolveNativeResult);
  if (is_callable(resolver)) { js_call(resolver, UNDEFINED, 5, argv); return INK_DONE; }
  // A program can take messages without Ink's SDK.
  static const Key names[] = { A_id, A_value, A_kind, A_message, A_retryable };
  const Value message = js_plain();
  js_define(message, A_type, TEXT(result), P_PLAIN);
  for (u32 i = 0; i < 5; i++) if (!is_undefined(argv[i])) js_define(message, names[i], argv[i], P_PLAIN);
  js_run2(js_get(S->global, A___inkReceive), message, UNDEFINED);
  return INK_DONE;
}
static int32_t program_resolve(InkInstance* instance, double id, const InkBytes* value, const InkBytes* kind, const InkBytes* message, int32_t retryable) {
  return enter(instance, resolve_body, &(Settlement){ id, value, kind, message, retryable });
}

static int32_t timer_body(void* context) {
  timer_fire(*(uint32_t*)context);  //? timer_start
  return INK_DONE;
}
static int32_t program_fire_timer(InkInstance* instance, uint32_t id) { return enter(instance, timer_body, &id); }

static int32_t jobs_body(void* context) {
  if (run_jobs(*(uint32_t*)context)) return INK_PENDING;
  if (is_undefined(S->rejected)) return INK_DONE;
  const Array* all = ARR(S->rejected);
  S->rejected = UNDEFINED;
  for (u32 i = 0; i < all->obj.cell.length; i++) {
    const Value promise = all->items->items[i];
    if (is_undefined(promise)) continue;
    report_value(PROMISE(promise)->result, true);
    return INK_FAILED;
  }
  return INK_DONE;
}
static int32_t program_run_jobs(InkInstance* instance, uint32_t limit) { return enter(instance, jobs_body, &limit); }

static int32_t collect_body(void* context) {
  if (!S->started) return INK_DONE;
  gc_collect();
  release_free_blocks();
  release_free_stacks();
  return INK_DONE;
}
static void program_collect(InkInstance* instance) { enter(instance, collect_body, NULL); }
#define QUIET_MS 1000
// Room for messages that outlasts a quiet spell.
#define MOST_KEPT 65536
// Collects while nothing else is waiting: at once after a lot of work, or once the program has been quiet
// for a while, and then unused memory goes back to the system too.
static int32_t idle_body(void* context) {
  int64_t* wait = context;
  if (!S->started) return INK_DONE;
  // Marking what is alive takes far more work than a small update does, so many of them share one collection.
  if (little_to_free() && S->out.capacity <= MOST_KEPT) return INK_DONE;
  const double now = HOST_CALL(now)(S->host->context);
  if (H->allocated != H->seen) {
    if (H->allocated > IDLE_LIMIT && H->allocated > H->live) gc_collect();
    H->seen = H->allocated;
    H->quiet_since = now;
  }
  const double left = QUIET_MS - (now - H->quiet_since);
  if (left > 0) { *wait = left < 1 ? 1 : left; return INK_DONE; }
  // One large message would otherwise keep its space for good.
  if (S->out.capacity > MOST_KEPT) { free(S->out.data); memset(&S->out, 0, sizeof S->out); }
  gc_collect();
  release_free_blocks();
  release_free_stacks();
  return INK_DONE;
}
static int64_t program_idle(InkInstance* instance) {
  int64_t wait = -1;
  enter(instance, idle_body, &wait);
  return wait;
}

static void program_interrupt(InkInstance* instance) { __atomic_store_n(&((Instance*)instance)->stack_limit, UINTPTR_MAX, __ATOMIC_SEQ_CST); }

static void program_stop(InkInstance* stopped) {
  Instance* instance = (Instance*)stopped;
  heap_destroy(instance->heap);
  unmap_stacks(instance);
  free(instance->atoms); free(instance->atom_table); free(instance->jobs.items); free(instance->functions);
  free(instance->out.data);
  free((u8*)instance - CACHE_BYTES);
}
