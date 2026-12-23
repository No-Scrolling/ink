// Follows Porffor's output: the host calls runtime modules make, and the program's entry points.

enum { INK_RECEIVE, INK_RESOLVE, INK_ALLOCATE, INK_RUN_JOBS, INK_REJECTION, INK_DESCRIBE, INK_FIRE_TIMER, INK_HOOKS };

static const InkHost* ink_host;
static jsbits ink_hooks[INK_HOOKS];
// Set once a call has failed, after which only `stop` does anything.
static int ink_failed;
static jmp_buf ink_trap;

static void ink_hook(int slot, double value, int type) {
  ink_hooks[slot] = porf_pack(porf_box(value, type));
  porf_gc_native_root_add(value, type);
}

__attribute__((noreturn)) static void ink_die(void) {
  _longjmp(ink_trap, 1);
}

__attribute__((noreturn)) static void ink_interrupt(void) {
  strcpy(ink_message, "InternalError: interrupted");
  ink_die();
}

static int ink_interrupted(void) { return __atomic_load_n(ink_stopped, __ATOMIC_SEQ_CST); }

// The stack is used up, or the host has raised the limit to stop the program.
__attribute__((noinline)) static void ink_stack_overflow(void) {
  static const char message[] = "Maximum call stack size exceeded";
  // Pairs with the host's store, so that the flag it set before is read.
  __atomic_thread_fence(__ATOMIC_ACQUIRE);
  if (ink_interrupted()) ink_interrupt();
  // Room to build and unwind the error.
  const uintptr_t limit = ink_stack_limit;
  __atomic_store_n(&ink_stack_limit, limit - 64 * 1024, __ATOMIC_SEQ_CST);
  const u32 error = porf_alloc(8, INK_RANGE_ERROR_TYPE);
  *(jsbits*)(MEM + error) = porf_pack(porf_bstr_of(message, sizeof message - 1));
  __atomic_store_n(&ink_stack_limit, limit, __ATOMIC_SEQ_CST);
  // The host may have stopped the program meanwhile, and the limit it raised is gone.
  if (ink_interrupted()) ink_interrupt();
  porf_throw(porf_box((f64)error, INK_RANGE_ERROR_TYPE));
}

// Strings

static uint32_t ink_next_scalar(const u8* chars, int wide, uint32_t length, uint32_t* index) {
  const uint32_t i = (*index)++;
  if (!wide) return chars[i];
  const uint32_t unit = porf_load_un_u16(chars + i * 2);
  if (unit < 0xd800 || unit > 0xdfff) return unit;
  if (unit < 0xdc00 && i + 1 < length) {
    const uint32_t low = porf_load_un_u16(chars + i * 2 + 2);
    if (low >= 0xdc00 && low <= 0xdfff) {
      (*index)++;
      return 0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00);
    }
  }
  return 0xfffd;
}

static size_t ink_encode_scalar(uint32_t c, u8* out) {
  if (c < 0x80) {
    if (out) out[0] = c;
    return 1;
  }
  const size_t size = c < 0x800 ? 2 : c < 0x10000 ? 3 : 4;
  if (out) {
    for (size_t i = size - 1; i > 0; i--, c >>= 6) out[i] = 0x80 | (c & 0x3f);
    out[0] = (u8)(0xf00 >> size) | c;
  }
  return size;
}

static size_t ink_encode(uint32_t text, int type, u8* out) {
  const uint32_t length = *(u32*)(MEM + text);
  const u8* chars = MEM + text + 4;
  size_t size = 0;
  for (uint32_t i = 0; i < length;) size += ink_encode_scalar(ink_next_scalar(chars, type == 67, length, &i), out ? out + size : NULL);
  return size;
}

// UTF-8 of a string. ASCII is borrowed from the heap, anything else is copied into `owned`.
static InkBytes ink_text(uint32_t text, int type, u8** owned) {
  const uint32_t length = *(u32*)(MEM + text);
  const u8* chars = MEM + text + 4;
  *owned = NULL;
  if (type != 67) {
    uint32_t i = 0;
    while (i < length && chars[i] < 0x80) i++;
    if (i == length) return (InkBytes){ chars, length };
  }
  const size_t size = ink_encode(text, type, NULL);
  *owned = malloc(size ? size : 1);
  if (!*owned) ink_die();
  ink_encode(text, type, *owned);
  return (InkBytes){ *owned, size };
}

static uint32_t ink_utf8_length(uint32_t text, int type) { return ink_encode(text, type, NULL); }
static void ink_utf8_write(uint32_t text, int type, uint32_t bytes) { ink_encode(text, type, MEM + *(u32*)(MEM + bytes + 4) + 4); }

// The bytes of the sequence at `s`, negative when it is invalid: its maximal subpart,
// or zero when the input ends before it does.
static int ink_sequence(const u8* s, size_t length, uint32_t* scalar) {
  const u8 first = s[0];
  if (first < 0x80) {
    *scalar = first;
    return 1;
  }
  if (first < 0xc2 || first > 0xf4) return -1;
  const int size = first < 0xe0 ? 2 : first < 0xf0 ? 3 : 4;
  uint32_t c = first & (0x7f >> size);
  for (int i = 1; i < size; i++) {
    if ((size_t)i >= length) return 0;
    const u8 low = i == 1 && first == 0xe0 ? 0xa0 : i == 1 && first == 0xf0 ? 0x90 : 0x80;
    const u8 high = i == 1 && first == 0xed ? 0x9f : i == 1 && first == 0xf4 ? 0x8f : 0xbf;
    if (s[i] < low || s[i] > high) return -i;
    c = c << 6 | (s[i] & 0x3f);
  }
  *scalar = c;
  return size;
}

// A JavaScript string from UTF-8, invalid sequences becoming U+FFFD.
static jsval ink_string(const u8* s, size_t length) {
  size_t units = 0;
  uint32_t largest = 0;
  for (size_t i = 0; i < length;) {
    uint32_t c = 0xfffd;
    const int size = ink_sequence(s + i, length - i, &c);
    i += size > 0 ? size : size < 0 ? -size : length - i;
    units += c > 0xffff ? 2 : 1;
    if (c > largest) largest = c;
  }
  if (largest < 0x80) return porf_bstr_of((const char*)s, length);
  const int wide = largest > 0xff;
  const u32 out = porf_alloc(4 + units * (wide ? 2 : 1) + 2, wide ? 67 : 195);
  *(u32*)(MEM + out) = units;
  u8* to = MEM + out + 4;
  for (size_t i = 0; i < length;) {
    uint32_t c = 0xfffd;
    const int size = ink_sequence(s + i, length - i, &c);
    i += size > 0 ? size : size < 0 ? -size : length - i;
    if (!wide) *to++ = c;
    else if (c <= 0xffff) { porf_store_un_u16(to, c); to += 2; }
    else {
      porf_store_un_u16(to, 0xd800 + ((c - 0x10000) >> 10));
      porf_store_un_u16(to + 2, 0xdc00 + (c & 0x3ff));
      to += 4;
    }
  }
  return porf_box(out, wide ? 67 : 195);
}

static jsval ink_utf8_decode(uint32_t bytes, uint32_t length, int fatal, int stream, uint32_t* consumed) {
  const u8* s = MEM + *(u32*)(MEM + bytes + 4) + 4;
  uint32_t end = 0;
  while (end < length) {
    uint32_t c;
    const int size = ink_sequence(s + end, length - end, &c);
    if (size > 0) end += size;
    else if (size == 0 && stream) break;
    else if (fatal) return JV_UNDEFINED;
    else end += size ? -size : length - end;
  }
  *consumed = end;
  // Decoding allocates, which may move nothing but must not collect the input.
  return ink_string(s, end);
}

// Values, in the form `README.md` describes. Outgoing messages share one growing buffer.

static uint8_t* ink_out;
static size_t ink_out_capacity;
static InkBytes ink_in;
static size_t ink_in_at;

// Room for `size` more bytes, which are then part of the message.
static uint8_t* ink_out_space(size_t size) {
  if (size > ink_out_capacity - ink_out_length) {
    size_t capacity = ink_out_capacity ? ink_out_capacity : 4096;
    while (size > capacity - ink_out_length) capacity *= 2;
    uint8_t* const grown = realloc(ink_out, capacity);
    if (!grown) ink_die();
    ink_out = grown;
    ink_out_capacity = capacity;
  }
  ink_out_length += size;
  return ink_out + ink_out_length - size;
}

static void ink_out_byte(uint8_t byte) { *ink_out_space(1) = byte; }

static void ink_out_varint(uint64_t value) {
  for (; value >= 0x80; value >>= 7) ink_out_byte((uint8_t)value | 0x80);
  ink_out_byte((uint8_t)value);
}

// Integers up to 2^53 are exact, so they travel as varints.
static void ink_out_number(double value) {
  if (value == trunc(value) && fabs(value) <= 9007199254740992.0) {
    ink_out_byte(value < 0 ? 5 : 4);
    ink_out_varint(value < 0 ? (uint64_t)-value - 1 : (uint64_t)value);
  } else if (isfinite(value)) {
    ink_out_byte(6);
    memcpy(ink_out_space(8), &value, 8);
  } else ink_out_byte(1);
}

static void ink_out_utf8(uint32_t text, int type, size_t size) { ink_encode(text, type, ink_out_space(size)); }

static void ink_out_string(uint32_t text, int type) {
  const size_t size = ink_encode(text, type, NULL);
  ink_out_byte(7);
  ink_out_varint(size);
  ink_out_utf8(text, type, size);
}

// One more than its bytes, so that zero ends an object.
static void ink_out_key(uint32_t text, int type) {
  const size_t size = ink_encode(text, type, NULL);
  ink_out_varint(size + 1);
  ink_out_utf8(text, type, size);
}

static const uint8_t* ink_in_bytes(size_t length) {
  if (length > ink_in.length - ink_in_at) ink_die();
  ink_in_at += length;
  return ink_in.data + ink_in_at - length;
}

static uint8_t ink_in_byte(void) { return *ink_in_bytes(1); }

static double ink_in_varint(void) {
  uint64_t value = 0;
  for (int shift = 0; shift < 64; shift += 7) {
    const uint8_t byte = ink_in_byte();
    value |= (uint64_t)(byte & 0x7f) << shift;
    if (byte < 0x80) break;
  }
  return (double)value;
}

static double ink_in_float(void) {
  double value;
  memcpy(&value, ink_in_bytes(8), 8);
  return value;
}

static jsval ink_in_text(size_t length) { return ink_string(ink_in_bytes(length), length); }

// Host calls

static jsval ink_error_text(void) {
  const InkBytes message = ink_host->error(ink_host->context);
  return ink_string(message.data, message.length);
}

static int ink_path(uint32_t points, uint32_t count) {
  return ink_host->path(ink_host->context, (const float*)(MEM + *(u32*)(MEM + points + 4) + 4), count);
}

static InkBytes ink_written(size_t from) { return (InkBytes){ ink_out + from, ink_out_length - from }; }

static int ink_commit(size_t from) { return ink_host->commit(ink_host->context, ink_written(from)); }

static int ink_post(size_t from) { return ink_host->post(ink_host->context, ink_written(from)); }

static int ink_post_bytes(size_t from, uint32_t bytes, uint32_t length) {
  const InkBytes payload = { MEM + *(u32*)(MEM + bytes + 4) + 4, length };
  return ink_host->post_bytes(ink_host->context, ink_written(from), payload);
}

static int ink_next_id(double* id) { return ink_host->next_id(ink_host->context, id); }
static void ink_schedule(double id, double delay) { ink_host->schedule(ink_host->context, (uint32_t)id, (uint32_t)delay); }
static void ink_cancel(double id) { ink_host->cancel(ink_host->context, (uint32_t)id); }
static double ink_now(void) { return ink_host->now(ink_host->context); }

// `base_type` is 0 without a base.
static jsval ink_url(uint32_t operation, uint32_t text, int type, uint32_t base, int base_type) {
  u8 *owned, *owned_base = NULL;
  const InkBytes input = ink_text(text, type, &owned);
  InkBytes against = { NULL, 0 };
  if (base_type) against = ink_text(base, base_type, &owned_base);
  const InkBytes href = ink_host->url(ink_host->context, operation, input, base_type ? &against : NULL);
  free(owned);
  free(owned_base);
  if (!href.data) return porf_box(0, 7);
  return ink_string(href.data, href.length);
}

// An accessor or a read-only element leaves a hole here and lives in the array's underlying object.
static int ink_packed(uint32_t array, uint32_t from, uint32_t count) {
  if ((uint64_t)from + count > (uint32_t)PORF_ARR_LEN(array)) return 0;
  const jsbits* elements = (const jsbits*)(MEM + PORF_ARR_ENT(array)) + from;
  for (uint32_t i = 0; i < count; i++) if (elements[i] == 0) return 0;
  return 1;
}

// Entry points

typedef int32_t (*InkBody)(void* context);

// Runs `body` with the registers holding `instance`, and gives them back to the caller.
typedef int64_t (*InkBound)(void* context);

#if defined(__aarch64__)
// In assembly because C cannot say this: Clang puts a register variable's register back when a
// function which assigns it returns, and may read its old value after assigning the new one.
__attribute__((naked, noinline)) static int64_t ink_bound(char* state, uint8_t* mem, InkBound body, void* context) {
  __asm__(
    "stp x29, x30, [sp, #-32]!\n"
    "mov x29, sp\n"
    "stp x27, x28, [sp, #16]\n"
    "mov x28, x0\n"
    "mov x27, x1\n"
    "mov x0, x3\n"
    "blr x2\n"
    "ldp x27, x28, [sp, #16]\n"
    "ldp x29, x30, [sp], #32\n"
    "ret\n");
}
#else
static int64_t ink_bound(char* state, uint8_t* mem, InkBound body, void* context) {
  char* const caller_state = ink_state;
  uint8_t* const caller_mem = porf_mem;
  ink_state = state;
  porf_mem = mem;
  const int64_t result = body(context);
  ink_state = caller_state;
  porf_mem = caller_mem;
  return result;
}
#endif

static int64_t ink_on(InkInstance* instance, InkBound body, void* context) {
  return ink_bound((char*)instance, *(uint8_t**)((char*)instance + INK_AT_ink_mem), body, context);
}

static void ink_report(const char* message, size_t length) {
  ink_failed = 1;
  ink_host->fail(ink_host->context, (InkBytes){ (const u8*)message, length });
}

static jsval ink_call(int slot, int argc, jsbits* argv) {
  return porf_call_dynamic(porf_unpack(ink_hooks[slot]), JV_UNDEFINED, JV_UNDEFINED, argc, argv);
}

static void ink_report_value(jsval value, int rejection) {
  jsbits argv[2] = { porf_pack(value), porf_pack(porf_box(rejection, 2)) };
  porf_try_depth = 1;
  porf_try_ensure();
  if (ink_hooks[INK_DESCRIBE] && _setjmp(porf_try_data[0]) == 0) {
    const jsval text = ink_call(INK_DESCRIBE, 2, argv);
    u8* owned;
    const InkBytes message = ink_text(porf_jv_ptr(text), porf_jv_type(text), &owned);
    ink_report((const char*)message.data, message.length);
    free(owned);
  } else ink_report("Uncaught exception", 18);
  porf_try_depth = 0;
}

// Runs `body` with the stack the collector scans ending below `anchor`, failing the call
// on anything it throws or cannot recover from.
__attribute__((noinline)) static int32_t ink_guard(InkBody body, void* context) {
  if (_setjmp(ink_trap) != 0) {
    // The jump restores the registers, which predate the heap when starting fails.
    INK_SET_MEM(ink_mem);
    porf_try_depth = 0;
    // Porffor's own wording describes its allocator.
    if (strncmp(ink_message, "porffor: out of memory", 22) == 0) strcpy(ink_message, "InternalError: out of memory");
    ink_report(ink_message, strlen(ink_message));
    return INK_FAILED;
  }
  porf_try_depth = 1;
  porf_try_ensure();
  if (_setjmp(porf_try_data[0]) != 0) {
    INK_SET_MEM(ink_mem);
    porf_try_depth = 0;
    ink_report_value(porf_exception, 0);
    return INK_FAILED;
  }
  const int32_t result = body(context);
  porf_try_depth = 0;
  return result;
}

__attribute__((noinline)) static int32_t ink_enter_bound(InkBody body, void* context) {
  if (ink_failed) return INK_FAILED;
  porf_c_stack_top = __builtin_frame_address(0);
  // Ordered against `interrupt`: either its limit stays or its flag is seen here.
  __atomic_store_n(&ink_stack_limit, (uintptr_t)porf_c_stack_top - INK_STACK_BYTES, __ATOMIC_SEQ_CST);
  ink_message[0] = 0;
  if (ink_interrupted()) {
    ink_report("InternalError: interrupted", 26);
    return INK_FAILED;
  }
  return ink_guard(body, context);
}

typedef struct { InkBody body; void* context; } InkEntering;

static int64_t ink_enter_body(void* context) {
  const InkEntering* entering = context;
  return ink_enter_bound(entering->body, entering->context);
}

static int32_t ink_enter(InkInstance* instance, InkBody body, void* context) {
  InkEntering entering = { body, context };
  return (int32_t)ink_on(instance, ink_enter_body, &entering);
}

typedef struct { const InkHost* host; uint32_t entry; } InkCreation;

static int64_t ink_create_body(void* context) {
  const InkCreation* creation = context;
  ink_state_initialise();
  ink_host = creation->host;
  ink_entry = creation->entry;
  ink_stopped = creation->host->stopped;
  return 0;
}

static InkInstance* ink_create(const InkHost* host, uint32_t entry) {
  char* const state = calloc(1, ink_state_size());
  if (!state) return NULL;
  InkCreation creation = { host, entry };
  ink_on((InkInstance*)state, ink_create_body, &creation);
  return (InkInstance*)state;
}

static int32_t ink_start_body(void* context) {
  (void)context;
  porf_init(0, NULL);
  porf_start();
  return INK_DONE;
}

static int32_t ink_start(InkInstance* instance) { return ink_enter(instance, ink_start_body, NULL); }

typedef struct { InkBytes message; const InkBytes* bytes; } InkMessage;

static int32_t ink_receive_body(void* context) {
  const InkMessage* input = context;
  ink_in = input->message;
  ink_in_at = 0;
  jsbits argv[1] = { JV_UNDEFINED_BITS };
  // Without the hook the program posts no bytes, so it cannot be waiting for any.
  if (input->bytes && ink_hooks[INK_ALLOCATE]) {
    jsbits length = porf_pack(porf_box_num(input->bytes->length));
    const jsval bytes = ink_call(INK_ALLOCATE, 1, &length);
    argv[0] = porf_pack(bytes);
    memcpy(MEM + *(u32*)(MEM + porf_jv_ptr(bytes) + 4) + 4, input->bytes->data, input->bytes->length);
  }
  ink_call(INK_RECEIVE, 1, argv);
  return INK_DONE;
}

static int32_t ink_receive(InkInstance* instance, InkBytes message, const InkBytes* bytes) {
  InkMessage input = { message, bytes };
  return ink_enter(instance, ink_receive_body, &input);
}

typedef struct { double id; const InkBytes *value, *kind, *message; int32_t retryable; } InkResult;

static jsbits ink_optional(const InkBytes* text) {
  return text ? porf_pack(ink_string(text->data, text->length)) : JV_UNDEFINED_BITS;
}

static int32_t ink_resolve_body(void* context) {
  const InkResult* result = context;
  jsbits argv[5];
  argv[0] = porf_pack(porf_box_num(result->id));
  argv[1] = ink_optional(result->value);
  argv[2] = ink_optional(result->kind);
  argv[3] = ink_optional(result->message);
  argv[4] = result->retryable < 0 ? JV_UNDEFINED_BITS : porf_pack(porf_box(result->retryable != 0, 2));
  ink_call(INK_RESOLVE, 5, argv);
  return INK_DONE;
}

static int32_t ink_resolve(InkInstance* instance, double id, const InkBytes* value, const InkBytes* kind, const InkBytes* message, int32_t retryable) {
  InkResult result = { id, value, kind, message, retryable };
  return ink_enter(instance, ink_resolve_body, &result);
}

static int32_t ink_fire_timer_body(void* context) {
  // Only programs which set timers register the hook.
  if (!ink_hooks[INK_FIRE_TIMER]) return INK_DONE;
  jsbits id = porf_pack(porf_box_num(*(uint32_t*)context));
  ink_call(INK_FIRE_TIMER, 1, &id);
  return INK_DONE;
}

static int32_t ink_fire_timer(InkInstance* instance, uint32_t id) { return ink_enter(instance, ink_fire_timer_body, &id); }

static int32_t ink_run_jobs_body(void* context) {
  jsbits limit = porf_pack(porf_box_num(*(uint32_t*)context));
  ink_call(INK_RUN_JOBS, 1, &limit);
  if (porf_promise_job_len != 0) return INK_PENDING;
  const jsval first = ink_call(INK_REJECTION, 0, NULL);
  if (porf_jv_type(first) != 72) return INK_DONE;
  ink_report_value(porf_arr_get(porf_jv_ptr(first), 0), 1);
  return INK_FAILED;
}

static int32_t ink_run_jobs(InkInstance* instance, uint32_t limit) { return ink_enter(instance, ink_run_jobs_body, &limit); }

static void ink_release(void) {
#ifdef __ANDROID__
  mallopt(M_PURGE_ALL, 0);
#endif
}

static int32_t ink_idle_body(void* context) {
  (void)context;
  // One large message would otherwise keep its space for good.
  if (ink_out_capacity > 65536) {
    free(ink_out);
    ink_out = NULL;
    ink_out_capacity = ink_out_length = 0;
  }
  porf_scrub_stack();
  porf_gc_idle();
  ink_release();
  return INK_DONE;
}

static int64_t ink_idle_due(void* context) {
  (void)context;
  if (ink_failed) return -1;
  int64_t due = porf_gc_idle_due();
  if (due == 0) {
    ink_enter_bound(ink_idle_body, NULL);
    due = ink_failed ? -1 : porf_gc_idle_due();
  }
  return due;
}

static int64_t ink_idle(InkInstance* instance) { return ink_on(instance, ink_idle_due, NULL); }

static int64_t ink_collect_all(void* context) {
  (void)context;
  if (!ink_failed) {
    porf_gc_busy = 1;
    ink_enter_bound(ink_idle_body, NULL);
  }
  return 0;
}

static void ink_collect(InkInstance* instance) { ink_on(instance, ink_collect_all, NULL); }

// From any thread, so it touches no register.
static void ink_interrupt_instance(InkInstance* instance) {
  __atomic_store_n((uintptr_t*)((char*)instance + INK_AT_ink_stack_limit), UINTPTR_MAX, __ATOMIC_SEQ_CST);
}

static int64_t ink_free(void* context) {
  (void)context;
  if (porf_mem) munmap(porf_mem, PORF_ARENA_RESERVE);
  // One mapping holds the collector's tables, `porf_gc_kinds` first.
  if (porf_gc_kinds) munmap(porf_gc_kinds, (size_t)(PORF_ARENA_RESERVE >> 4) + (size_t)(PORF_ARENA_RESERVE >> 7) * 4
    + (size_t)(PORF_ARENA_RESERVE >> 9) + PORF_GC_NPAGES + (size_t)PORF_GC_NPAGES * sizeof(struct porf_gc_page));
  free(ink_out);
  free(porf_try_data);
  free(porf_promise_job_queue);
  free(porf_gc_touched);
  free(porf_gc_weakmaps);
  free(porf_gc_mark_queue);
  free(porf_gc_boxed_marks);
  free(porf_gc_static_marks);
  free(porf_gc_native_roots);
  free(porf_gc_native_root_free_slots);
  free(porf_gc_native_root_active);
  free(porf_gc_native_root_active_pos);
  return 0;
}

static void ink_stop(InkInstance* instance) {
  ink_on(instance, ink_free, NULL);
  free(instance);
  ink_release();
}

#define INK_SYMBOL_(name) ink_program_##name
#define INK_SYMBOL(name) INK_SYMBOL_(name)
__attribute__((visibility("default"))) const InkProgram INK_SYMBOL(INK_PROGRAM) = {
  INK_PROGRAM_ABI, INK_ENTRIES, ink_create, ink_start, ink_receive, ink_resolve, ink_fire_timer, ink_run_jobs, ink_idle, ink_collect, ink_interrupt_instance, ink_stop,
};
