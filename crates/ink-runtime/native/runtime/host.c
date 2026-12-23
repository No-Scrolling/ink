// The host functions that Ink's SDK calls.

// Calls the first argument with those from the third on, on the stack the second gives if it is not 0.
__attribute__((naked, noinline)) static void call_on(void) {
  __asm__(
    "stp x29, x30, [sp, #-32]!\n"
    "str x19, [sp, #16]\n"
    "mov x29, sp\n"
    "mov x19, sp\n"
    "cbz x1, 1f\n"
    "mov sp, x1\n"
    "1:\n"
    "mov x9, x0\n"
    "mov x0, x2\n"
    "mov x1, x3\n"
    "mov x2, x4\n"
    "mov x3, x5\n"
    "mov x4, x6\n"
    "blr x9\n"
    "mov sp, x19\n"
    "ldr x19, [sp, #16]\n"
    "ldp x29, x30, [sp], #32\n"
    "ret\n");
}
static uintptr_t host_stack(void) {
  uintptr_t sp = 0;
  sp = thread_stack();  //? coroutine_resume
  return sp;
}
// Android refuses calls from any stack but the thread's own, and a coroutine's is small for the host.
#define HOST(name, ...) ((__typeof__(S->host->calls->name(NULL, __VA_ARGS__)) (*)())call_on)((void*)HOST_CALL(name), host_stack(), S->host->context, __VA_ARGS__)

static void host_check(int32_t status) {
  if (status == INK_OK) return;
  const InkBytes message = HOST_CALL(error)(S->host->context);
  throw_text(status == INK_TYPE_ERROR ? PROTO_TYPE_ERROR : status == INK_RANGE_ERROR ? PROTO_RANGE_ERROR : PROTO_ERROR, str_utf8(message.data, message.length));
}

static Str* host_string(Value v) {
  if (is_string(v)) return STR(v);
  Builder b = { 0 };
  build_text(&b, "Error converting from js '");
  build_str(&b, STR(js_typeof(v)));
  build_text(&b, "' into type 'string'");
  throw_text(PROTO_TYPE_ERROR, build_end(&b));
}

// The bytes of a typed array of one kind.
static bool typed_bytes(Value v, enum Proto proto, InkBytes* bytes) {
  if (!is_kind(v, K_TYPED) || ((View*)OBJ(v))->type != proto - PROTO_INT8) return false;
  const i64 length = view_length((View*)OBJ(v));
  if (length < 0) return false;
  *bytes = (InkBytes){ element_at((View*)OBJ(v), 0), (size_t)length << element_shifts[proto - PROTO_INT8] };
  return true;
}

//: __inkPost(1) U
static Value host_post(Function* f, Value self, u32 argc, const Value* argv) {
  host_check(HOST(post, take_message(write_message(argv[0]))));
  return UNDEFINED;
}
//: __inkPostBytes(2) U
static Value host_post_bytes(Function* f, Value self, u32 argc, const Value* argv) {
  const size_t from = write_message(argv[0]);
  InkBytes bytes;
  if (!typed_bytes(argv[1], PROTO_UINT8, &bytes)) { S->out.length = from; js_type_error("Expected Uint8Array"); }
  host_check(HOST(post_bytes, take_message(from), bytes));
  return UNDEFINED;
}

// The points of a canvas path go to the host by themselves, and `true` in their place.
static Value take_points(Value operation, InkBytes* points) {
  if (!is_object(operation) || js_get(operation, A_op) != TEXT(canvaspath)) return operation;
  const Value list = js_get(operation, A_points);
  if (is_nullish(list)) return operation;
  if (!typed_bytes(list, PROTO_FLOAT32, points)) js_type_error("CanvasPath points must be a Float32Array");
  if (points->length % 8) js_type_error("CanvasPath points must be x, y pairs");
  const Value copy = js_plain();
  js_spread(copy, operation);
  js_define(copy, A_points, JS_TRUE, P_PLAIN);
  return copy;
}
// The batch without its points, which are left in `*paths`.
static Value take_paths(Value batch, Bytes** paths) {
  const u32 count = ARR(batch)->obj.cell.length;
  Array* sent = array_new(count);
  *paths = gc_alloc(sizeof(Bytes) + count * sizeof(InkBytes), K_BYTES);
  for (u32 i = 0; i < count; i++) {
    InkBytes points = { NULL, 0 };
    array_push(sent, take_points(js_elem(batch, number(i)), &points));
    if (points.data) ((InkBytes*)(*paths)->bytes)[(*paths)->cell.length++] = points;
  }
  return object(sent);
}
//: __inkCommit(1) U
static Value host_commit(Function* f, Value self, u32 argc, const Value* argv) {
  Value batch = argv[0];
  if (!is_array(batch)) js_type_error("Expected an array of React operations");
  Bytes* paths = NULL;
  batch = take_paths(batch, &paths);  //? FLOAT32
  const InkBytes message = take_message(write_message(batch));
  if (paths) for (u32 i = 0; i < paths->cell.length; i++) {
    const InkBytes points = ((InkBytes*)paths->bytes)[i];
    host_check(HOST(path, (const float*)points.data, points.length / 4));
  }
  host_check(HOST(commit, message));
  return UNDEFINED;
}
//: __inkNow(0) D
static Value host_now(Function* f, Value self, u32 argc, const Value* argv) { return number(HOST_CALL(now)(S->host->context)); }
//: __inkNextId(0) D
static Value host_next_id(Function* f, Value self, u32 argc, const Value* argv) {
  double id = 0;
  host_check(HOST_CALL(next_id)(S->host->context, &id));
  return number(id);
}
//: __inkSchedule(2) U
static Value host_schedule(Function* f, Value self, u32 argc, const Value* argv) {
  HOST(schedule, (u32)js_number(argv[0]), (u32)js_number(argv[1]));
  return UNDEFINED;
}
//: __inkCancelTimer(1) U
static Value host_cancel(Function* f, Value self, u32 argc, const Value* argv) {
  HOST(cancel, (u32)js_number(argv[0]));
  return UNDEFINED;
}
//: __inkUrl(3) S
static Value host_url(Function* f, Value self, u32 argc, const Value* argv) {
  const InkBytes input = host_text(host_string(argv[1]));
  InkBytes base = { NULL, 0 };
  const bool against = !is_undefined(argv[2]);
  if (against) base = host_text(host_string(argv[2]));
  const InkBytes href = HOST(url, (u32)js_number(argv[0]), input, against ? &base : NULL);
  return href.data ? string(str_utf8(href.data, href.length)) : JS_NULL;
}
