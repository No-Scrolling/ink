// Throwing, catching and running out of stack or memory.

// `js_try` links a frame and saves the registers a function must keep, then returns 0. Throwing
// returns from it again, with 1. It is assembly because the C library's version also encodes every
// register and saves signals.
#if defined(__aarch64__)
__attribute__((naked, noinline, returns_twice)) static int js_try(Try* frame) {
  __asm__(
    "ldp x9, x10, [x28]\n"
    "stp x9, x10, [x0]\n"
    "str x0, [x28]\n"
    "mov x9, sp\n"
    "stp x19, x20, [x0, #16]\n"
    "stp x21, x22, [x0, #32]\n"
    "stp x23, x24, [x0, #48]\n"
    "stp x25, x26, [x0, #64]\n"
    "stp x27, x29, [x0, #80]\n"
    "stp x30, x9, [x0, #96]\n"
    "stp d8, d9, [x0, #112]\n"
    "stp d10, d11, [x0, #128]\n"
    "stp d12, d13, [x0, #144]\n"
    "stp d14, d15, [x0, #160]\n"
    "mov w0, #0\n"
    "ret\n");
}
// Clears the stack from `dead` up to where it goes back to, which would otherwise go on holding what was there.
__attribute__((naked, noinline, noreturn)) static void unwind_to(Try* frame, uintptr_t dead) {
  __asm__(
    "ldp x19, x20, [x0, #16]\n"
    "ldp x21, x22, [x0, #32]\n"
    "ldp x23, x24, [x0, #48]\n"
    "ldp x25, x26, [x0, #64]\n"
    "ldp x27, x29, [x0, #80]\n"
    "ldp x30, x9, [x0, #96]\n"
    "ldp d8, d9, [x0, #112]\n"
    "ldp d10, d11, [x0, #128]\n"
    "ldp d12, d13, [x0, #144]\n"
    "ldp d14, d15, [x0, #160]\n"
    "1: cmp x1, x9\n"
    "b.hs 2f\n"
    "stp xzr, xzr, [x1], #16\n"
    "b 1b\n"
    "2: mov sp, x9\n"
    "mov w0, #1\n"
    "ret\n");
}
#else
#error "Compiled programs need arm64"
#endif

__attribute__((noreturn)) static void js_throw(Value v) {
  Try* frame = S->top;
  // An iterator that a loop above was in the middle of hears that it is over.
  while (S->iterators != frame->iterators) {
    S->exception = v;
    if (v == RETURNING) { js_close(S->iterators); continue; }  //? GENERATOR ASYNC_GENERATOR
    js_close_quietly(S->iterators);
  }
  S->exception = v;
  S->top = frame->up;
  ALLOW(__builtin_frame_address(0), (uintptr_t)frame - (uintptr_t)__builtin_frame_address(0));
  unwind_to(frame, (uintptr_t)__builtin_frame_address(0));
}

// Where the code of the library starts and ends.
#ifdef __APPLE__
extern const u8 library_start[] __asm__("section$start$__TEXT$__text"), library_end[] __asm__("section$end$__TEXT$__text"), library_base[] __asm__("___dso_handle");
#else
extern __attribute__((visibility("hidden"))) const u8 library_base[] __asm__("__ehdr_start"), library_start[] __asm__("__executable_start"), library_end[] __asm__("etext");
#endif

// Each place is what follows a call in the library, over 4, above 12 bits of how many words into the stack it
// was found. A program has no unwind tables and no frame pointers, so this takes every word that could be one.
// `ink trace` has the tables, and knows from them which of these are the calls that were running.
UNCHECKED __attribute__((used)) static u32 scan_places(u32* places, uintptr_t sp, uintptr_t caller) {
  u32 count = 0, depth = 0;
  places[count++] = (u32)((caller - (uintptr_t)library_base) >> 2) << 12;
  uintptr_t end = S->stack_top;
  for (Coroutine* co = S->running;; co = co->outer) {  //? GENERATOR ASYNC_GENERATOR ASYNC_FUNCTION
    for (const uintptr_t* at = (const uintptr_t*)sp; at < (const uintptr_t*)end && count < PLACES && depth < 4096; at++, depth++) {
      const uintptr_t word = *at;
      if (word <= (uintptr_t)library_start || word >= (uintptr_t)library_end || word & 3) continue;
      const u32 before = ((const u32*)word)[-1];
      if (before >> 26 == 0x25 || (before & 0xfffffc1f) == 0xd63f0000) places[count++] = (u32)((word - (uintptr_t)library_base) >> 2) << 12 | depth;
    }
    if (!co) break;  //? GENERATOR ASYNC_GENERATOR ASYNC_FUNCTION
    sp = co->resumer_sp; end = co->resumer_top;  //? GENERATOR ASYNC_GENERATOR ASYNC_FUNCTION
  }  //? GENERATOR ASYNC_GENERATOR ASYNC_FUNCTION
  return count;
}
// Fills in PLACES or fewer, and returns how many. The first is in the function that calls this.
__attribute__((naked, noinline)) static u32 find_places(u32* places) {
  __asm__(
    "mov x1, sp\n"
    "mov x2, x30\n"
    "b %0\n" : : "S"(scan_places));
}

// Anything but an error has no place of its own, so the last one that was thrown keeps it here.
static void note_places(Value v) { if (!is_kind(v, K_ERROR)) { S->thrown = v; S->place_count = find_places(S->places); } }
// For `throw`. What the runtime throws again keeps its place.
COLD __attribute__((noreturn)) static void js_throw_new(Value v) { note_places(v); js_throw(v); }

static Value error_new(enum Proto type, Str* message) {
  // The places follow the slots, where the collector does not look.
  Obj* e = gc_alloc(sizeof(Plain) + 2 * 8 + PLACES * 4, K_ERROR);
  e->cell.length = find_places((u32*)&((Plain*)e)->slots[2]);
  e->cell.aux = 2;
  e->shape = S->plain[type];
  const Value error = object(e);
  if (message) js_define(error, A_message, string(message), P_WRITABLE | P_CONFIGURABLE);
  return error;
}

COLD __attribute__((noreturn)) static void throw_text(enum Proto type, Str* message) { js_throw(error_new(type, message)); }
COLD __attribute__((noreturn)) static void js_error(enum Proto type, const char* message) { throw_text(type, str_latin(message, strlen(message))); }
COLD __attribute__((noreturn)) static void js_type_error(const char* message) { js_error(PROTO_TYPE_ERROR, message); }

COLD __attribute__((noreturn)) static void out_of_memory(void) { S->thrown = HOLE; S->place_count = find_places(S->places); die("InternalError: the app ran out of memory"); }

COLD __attribute__((noreturn)) static void js_stack_overflow(void) {
  __atomic_thread_fence(__ATOMIC_ACQUIRE);
  if (host_stopped()) die("InternalError: interrupted");
  // Room to make the error.
  const uintptr_t limit = S->stack_limit;
  __atomic_store_n(&S->stack_limit, limit - 64 * 1024, __ATOMIC_SEQ_CST);
  const Value error = error_new(PROTO_RANGE_ERROR, str_latin("Maximum call stack size exceeded", 32));
  __atomic_store_n(&S->stack_limit, limit, __ATOMIC_SEQ_CST);
  // The host may have raised the limit meanwhile.
  if (host_stopped()) die("InternalError: interrupted");
  js_throw(error);
}

// Every function starts with this. The host raises the limit to stop a program.
INLINE void js_enter(void) {
  const uintptr_t limit = __atomic_load_n(&S->stack_limit, __ATOMIC_RELAXED);
#if defined(__aarch64__)
  __asm__ goto("cmp sp, %0\nb.lo %l1" : : "r"(limit) : "cc" : past);
  return;
past:
  js_stack_overflow();
#else
  if (unlikely((uintptr_t)__builtin_frame_address(0) < limit)) js_stack_overflow();
#endif
}

COLD __attribute__((noreturn)) static void js_uninitialised(Key name) {
  Builder b = { 0 };
  build_text(&b, "Cannot access '");
  build_str(&b, STR(S->atoms[name].value));
  build_text(&b, "' before initialization");
  throw_text(PROTO_REFERENCE_ERROR, build_end(&b));
}
// A `let`, `const` or class that may not have a value yet.
INLINE Value js_checked(Value v, Key name) {
  if (unlikely(v == HOLE)) js_uninitialised(name);
  return v;
}
COLD __attribute__((noreturn)) static void js_constant(Key name) {
  Builder b = { 0 };
  build_text(&b, "Assignment to constant variable '");
  build_str(&b, STR(S->atoms[name].value));
  build_text(&b, "'");
  throw_text(PROTO_TYPE_ERROR, build_end(&b));
}
COLD __attribute__((noreturn)) static void js_undeclared(Key name) {
  Builder b = { 0 };
  build_str(&b, STR(S->atoms[name].value));
  build_text(&b, " is not defined");
  throw_text(PROTO_REFERENCE_ERROR, build_end(&b));
}

// Error and the constructors that extend it

static Value error_construct(enum Proto type, Value message, Value options) {
  const Value target = js_take_new_target();
  const Value error = error_new(type, NULL);
  OBJ(error)->shape = shape_for(target, type);
  if (!is_undefined(message)) js_define(error, A_message, string(js_string(message)), P_WRITABLE | P_CONFIGURABLE);
  if (is_object(options) && js_has(options, A_cause)) js_define(error, A_cause, js_get(options, A_cause), P_WRITABLE | P_CONFIGURABLE);
  return error;
}
//: new Error(1) ERROR
static Value error_error(Function* f, Value self, u32 argc, const Value* argv) { return error_construct(PROTO_ERROR, argv[0], argv[1]); }
//: new TypeError(1) TYPE_ERROR
static Value error_type(Function* f, Value self, u32 argc, const Value* argv) { return error_construct(PROTO_TYPE_ERROR, argv[0], argv[1]); }
//: new RangeError(1) RANGE_ERROR
static Value error_range(Function* f, Value self, u32 argc, const Value* argv) { return error_construct(PROTO_RANGE_ERROR, argv[0], argv[1]); }
//: new SyntaxError(1) SYNTAX_ERROR
static Value error_syntax(Function* f, Value self, u32 argc, const Value* argv) { return error_construct(PROTO_SYNTAX_ERROR, argv[0], argv[1]); }
//: new ReferenceError(1) REFERENCE_ERROR
static Value error_reference(Function* f, Value self, u32 argc, const Value* argv) { return error_construct(PROTO_REFERENCE_ERROR, argv[0], argv[1]); }
//: new URIError(1) URI_ERROR
static Value error_uri(Function* f, Value self, u32 argc, const Value* argv) { return error_construct(PROTO_URI_ERROR, argv[0], argv[1]); }
//: new EvalError(1) EVAL_ERROR
static Value error_eval(Function* f, Value self, u32 argc, const Value* argv) { return error_construct(PROTO_EVAL_ERROR, argv[0], argv[1]); }

//: new AggregateError(2) AGGREGATE_ERROR
static Value error_aggregate(Function* f, Value self, u32 argc, const Value* argv) {
  const Value error = error_construct(PROTO_AGGREGATE_ERROR, argv[1], argv[2]), errors = js_array(0, NULL);
  js_append_all(errors, argv[0]);
  js_define(error, A_errors, errors, P_WRITABLE | P_CONFIGURABLE);
  return error;
}

//: Error.isError(1) B
static Value error_is_error(Function* f, Value self, u32 argc, const Value* argv) { return boolean(is_kind(argv[0], K_ERROR)); }

static char* write_hex(char* to, u32 value, u32 digits) {
  while (digits--) *to++ = "0123456789ABCDEF"[value >> (digits * 4) & 15];
  return to;
}
// The most that this writes, for PLACES.
#define PLACES_TEXT (32 + PLACES * 9)
// Writes where something happened, as numbers of 8 digits after what tells this library from every other.
static void write_places(char* to, const u32* places, u32 count) {
  to = stpcpy(to, "\n    at ink");
#ifndef __APPLE__
  // The linker's note with the build ID is among the library's notes.
  const Elf64_Phdr* part = (const Elf64_Phdr*)(library_base + sizeof(Elf64_Ehdr));
  while (part->p_type != PT_NOTE) part++;
  const u32* note = (const u32*)(library_base + part->p_vaddr);
  while (note[2] != NT_GNU_BUILD_ID || note[3] != 0x554e47) note += 3 + (note[0] + 3) / 4 + (note[1] + 3) / 4;
  *to++ = ' ';
  for (u32 i = 0; i < 8; i++) to = write_hex(to, ((const u8*)&note[4])[i], 2);
#endif
  for (u32 i = 0; i < count; i++) {
    *to++ = ' ';
    to = write_hex(to, places[i], 8);
  }
  *to = 0;
}
static void build_places(Builder* b, const u32* places, u32 count) {
  char text[PLACES_TEXT];
  write_places(text, places, count);
  build_text(b, text);
}

static Value error_text(Value error) {
  const Value name = js_get(error, A_name), message = js_get(error, A_message);
  Str* first = is_undefined(name) ? str_latin("Error", 5) : js_string(name);
  Str* second = is_undefined(message) ? STR(EMPTY_STRING) : js_string(message);
  if (!first->cell.length) return string(second);
  if (!second->cell.length) return string(first);
  return string(str_concat(str_concat(first, str_latin(": ", 2)), second));
}
// The name, the message and the places, which `ink trace` turns into functions and lines.
static void build_stack(Builder* b, Value error) {
  build_str(b, STR(error_text(error)));
  if (is_kind(error, K_ERROR)) build_places(b, (const u32*)&((Plain*)OBJ(error))->slots[2], OBJ(error)->cell.length);
}
static Value error_stack(Value error) {
  Builder b = { 0 };
  build_stack(&b, error);
  return string(build_end(&b));
}
//: get Error.prototype.stack(0) US
static Value error_get_stack(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_object(self)) js_type_error("Error.prototype.stack requires that 'this' be an Object");
  return is_kind(self, K_ERROR) ? error_stack(self) : UNDEFINED;
}
//: set Error.prototype.stack(1) U
static Value error_set_stack(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_object(self) || self == S->protos[PROTO_ERROR]) js_type_error("Cannot set the stack of this value");
  js_define(self, A_stack, argv[0], P_PLAIN);
  return UNDEFINED;
}
//: Error.captureStackTrace(1) U
static Value error_capture(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_object(argv[0])) js_type_error("Invalid argument");
  js_define(argv[0], A_stack, error_stack(argv[0]), P_WRITABLE | P_CONFIGURABLE);
  return UNDEFINED;
}

//= Error.prototype.message ""
//= Error.prototype.name "Error"
//= TypeError.prototype.name "TypeError"
//= TypeError.prototype.message ""
//= RangeError.prototype.name "RangeError"
//= RangeError.prototype.message ""
//= SyntaxError.prototype.name "SyntaxError"
//= SyntaxError.prototype.message ""
//= ReferenceError.prototype.name "ReferenceError"
//= ReferenceError.prototype.message ""
//= URIError.prototype.name "URIError"
//= URIError.prototype.message ""
//= EvalError.prototype.name "EvalError"
//= EvalError.prototype.message ""
//= AggregateError.prototype.name "AggregateError"
//= AggregateError.prototype.message ""

//: Error.prototype.toString(0) S
static Value error_to_string(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_object(self)) js_type_error("Error.prototype.toString requires that 'this' be an Object");
  return error_text(self);
}
