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

#ifdef INK_INTERRUPTIBLE
__attribute__((noreturn, noinline)) static void ink_interrupt(void) {
  strcpy(ink_message, "InternalError: interrupted");
  ink_die();
}
#endif

static void ink_stack_overflow(void) {
  static const char message[] = "Maximum call stack size exceeded";
  // Room to build and unwind the error.
  char* const limit = ink_stack_limit;
  ink_stack_limit -= 64 * 1024;
  const u32 error = porf_alloc(8, INK_RANGE_ERROR_TYPE);
  *(jsbits*)(MEM + error) = porf_pack(porf_bstr_of(message, sizeof message - 1));
  ink_stack_limit = limit;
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

// Host calls

static jsval ink_error_text(void) {
  const InkBytes message = ink_host->error(ink_host->context);
  return ink_string(message.data, message.length);
}

static int ink_path(uint32_t points, uint32_t count) {
  return ink_host->path(ink_host->context, (const float*)(MEM + *(u32*)(MEM + points + 4) + 4), count);
}

static int ink_commit(uint32_t text, int type) {
  u8* owned;
  const int status = ink_host->commit(ink_host->context, ink_text(text, type, &owned));
  free(owned);
  return status;
}

static int ink_post(uint32_t text, int type) {
  u8* owned;
  const int status = ink_host->post(ink_host->context, ink_text(text, type, &owned));
  free(owned);
  return status;
}

static int ink_post_bytes(uint32_t text, int type, uint32_t bytes, uint32_t length) {
  u8* owned;
  const InkBytes message = ink_text(text, type, &owned);
  const InkBytes payload = { MEM + *(u32*)(MEM + bytes + 4) + 4, length };
  const int status = ink_host->post_bytes(ink_host->context, message, payload);
  free(owned);
  return status;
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

#define INK_STRING_(x) #x
#define INK_STRING(x) INK_STRING_(x)
#ifdef __APPLE__
#define INK_EDGE(edge, kind) __asm(edge "$__DATA$__i" kind "_" INK_STRING(INK_PROGRAM))
#else
#define INK_EDGE(edge, kind) __asm(edge "ink_" kind "_" INK_STRING(INK_PROGRAM))
#endif
#ifdef __APPLE__
extern char ink_data_start[] INK_EDGE("section$start", "d"), ink_data_end[] INK_EDGE("section$end", "d");
extern char ink_bss_start[] INK_EDGE("section$start", "b"), ink_bss_end[] INK_EDGE("section$end", "b");
#else
// the linker makes these, and would otherwise export them
#pragma GCC visibility push(hidden)
extern char ink_data_start[] INK_EDGE("__start_", "data"), ink_data_end[] INK_EDGE("__stop_", "data");
extern char ink_bss_start[] INK_EDGE("__start_", "bss"), ink_bss_end[] INK_EDGE("__stop_", "bss");
#pragma GCC visibility pop
#endif

// What the program's variables held before it first ran.
static char* ink_initial;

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

typedef int32_t (*InkBody)(void* context);

// Runs `body` with the stack the collector scans ending below `anchor`, failing the call
// on anything it throws or cannot recover from.
__attribute__((noinline)) static int32_t ink_guard(InkBody body, void* context) {
  if (_setjmp(ink_trap) != 0) {
    porf_try_depth = 0;
    // Porffor's own wording describes its allocator.
    if (strncmp(ink_message, "porffor: out of memory", 22) == 0) strcpy(ink_message, "InternalError: out of memory");
    ink_report(ink_message, strlen(ink_message));
    return INK_FAILED;
  }
  porf_try_depth = 1;
  porf_try_ensure();
  if (_setjmp(porf_try_data[0]) != 0) {
    porf_try_depth = 0;
    ink_report_value(porf_exception, 0);
    return INK_FAILED;
  }
  const int32_t result = body(context);
  porf_try_depth = 0;
  return result;
}

__attribute__((noinline)) static int32_t ink_enter(InkBody body, void* context) {
  if (ink_failed || !ink_host) return INK_FAILED;
  porf_c_stack_top = __builtin_frame_address(0);
  ink_stack_limit = (char*)porf_c_stack_top - INK_STACK_BYTES;
  ink_message[0] = 0;
  return ink_guard(body, context);
}

static int32_t ink_start_body(void* context) {
  (void)context;
  porf_init(0, NULL);
  porf_start();
  return INK_DONE;
}

static int32_t ink_start(const InkHost* host) {
  if (!ink_initial) {
    const size_t size = ink_data_end - ink_data_start;
    char* copy = malloc(size);
    if (!copy) return INK_FAILED;
    ink_initial = copy;
    memcpy(copy, ink_data_start, size);
  }
  ink_host = host;
#ifdef INK_INTERRUPTIBLE
  ink_stopped = host->stopped;
#endif
  return ink_enter(ink_start_body, NULL);
}

typedef struct { InkBytes message; const InkBytes* bytes; } InkMessage;

static int32_t ink_receive_body(void* context) {
  const InkMessage* input = context;
  jsbits argv[2] = { porf_pack(ink_string(input->message.data, input->message.length)), JV_UNDEFINED_BITS };
  if (input->bytes) {
    jsbits length = porf_pack(porf_box_num(input->bytes->length));
    const jsval bytes = ink_call(INK_ALLOCATE, 1, &length);
    argv[1] = porf_pack(bytes);
    memcpy(MEM + *(u32*)(MEM + porf_jv_ptr(bytes) + 4) + 4, input->bytes->data, input->bytes->length);
  }
  ink_call(INK_RECEIVE, 2, argv);
  return INK_DONE;
}

static int32_t ink_receive(InkBytes message, const InkBytes* bytes) {
  InkMessage input = { message, bytes };
  return ink_enter(ink_receive_body, &input);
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

static int32_t ink_resolve(double id, const InkBytes* value, const InkBytes* kind, const InkBytes* message, int32_t retryable) {
  InkResult result = { id, value, kind, message, retryable };
  return ink_enter(ink_resolve_body, &result);
}

static int32_t ink_fire_timer_body(void* context) {
  // Only programs which set timers register the hook.
  if (!ink_hooks[INK_FIRE_TIMER]) return INK_DONE;
  jsbits id = porf_pack(porf_box_num(*(uint32_t*)context));
  ink_call(INK_FIRE_TIMER, 1, &id);
  return INK_DONE;
}

static int32_t ink_fire_timer(uint32_t id) { return ink_enter(ink_fire_timer_body, &id); }

static int32_t ink_run_jobs_body(void* context) {
  jsbits limit = porf_pack(porf_box_num(*(uint32_t*)context));
  ink_call(INK_RUN_JOBS, 1, &limit);
  if (porf_promise_job_len != 0) return INK_PENDING;
  const jsval first = ink_call(INK_REJECTION, 0, NULL);
  if (porf_jv_type(first) != 72) return INK_DONE;
  ink_report_value(porf_arr_get(porf_jv_ptr(first), 0), 1);
  return INK_FAILED;
}

static int32_t ink_run_jobs(uint32_t limit) { return ink_enter(ink_run_jobs_body, &limit); }

static void ink_release(void) {
#ifdef __ANDROID__
  mallopt(M_PURGE_ALL, 0);
#endif
}

static int32_t ink_idle_body(void* context) {
  porf_scrub_stack();
  porf_gc_idle();
  ink_release();
  return INK_DONE;
}

static int64_t ink_idle(void) {
  if (ink_failed || !ink_host) return -1;
  const int64_t due = porf_gc_idle_due();
  if (due != 0) return due;
  ink_enter(ink_idle_body, NULL);
  return ink_failed ? -1 : porf_gc_idle_due();
}

static void ink_collect(void) {
  if (ink_failed || !ink_host) return;
  porf_gc_busy = 1;
  ink_enter(ink_idle_body, NULL);
}

static void ink_stop(void) {
  if (!ink_initial) return;
  if (porf_mem) munmap(porf_mem, PORF_ARENA_RESERVE);
  // One mapping holds the collector's tables, `porf_gc_kinds` first.
  if (porf_gc_kinds) munmap(porf_gc_kinds, (size_t)(PORF_ARENA_RESERVE >> 4) + (size_t)(PORF_ARENA_RESERVE >> 7) * 4
    + (size_t)(PORF_ARENA_RESERVE >> 9) + PORF_GC_NPAGES + (size_t)PORF_GC_NPAGES * sizeof(struct porf_gc_page));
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
  char* const initial = ink_initial;
  memcpy(ink_data_start, initial, ink_data_end - ink_data_start);
  memset(ink_bss_start, 0, ink_bss_end - ink_bss_start);
  free(initial);
  ink_release();
}

#pragma clang section bss="" data=""

#define INK_SYMBOL_(name) ink_program_##name
#define INK_SYMBOL(name) INK_SYMBOL_(name)
__attribute__((visibility("default"))) const InkProgram INK_SYMBOL(INK_PROGRAM) = {
  INK_PROGRAM_ABI, ink_start, ink_receive, ink_resolve, ink_fire_timer, ink_run_jobs, ink_idle, ink_collect, ink_stop,
};
