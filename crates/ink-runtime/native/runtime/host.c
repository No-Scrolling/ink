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
  host_check(HOST(post, take_message(write_message(argv[0], write_sent))));
  return UNDEFINED;
}
//: __inkPostBytes(2) U
static Value host_post_bytes(Function* f, Value self, u32 argc, const Value* argv) {
  const size_t from = write_message(argv[0], write_sent);
  InkBytes bytes;
  if (!typed_bytes(argv[1], PROTO_UINT8, &bytes)) { S->out.length = from; js_type_error("Expected Uint8Array"); }
  host_check(HOST(post_bytes, take_message(from), bytes));
  return UNDEFINED;
}

// Writes a commit as ../../program/README.md describes. Its operations are those of `packages/ink/src/host.ts`.
enum { OP_END, OP_CREATE, OP_UPDATE, OP_PATH, OP_TEXT, OP_INSERT, OP_REMOVE, OP_HIDDEN };
static void write_id(Value operation, Key key) {
  const Value id = js_get(operation, key);
  out_varint(is_nullish(id) ? 0 : (u64)js_number(id));
}
static void write_props(Value operation) {
  const Value props = js_get(operation, A_props);
  if (!is_object(props)) js_type_error("invalid React properties");
  write_properties(props, &(Around){ NULL, props, 0 }, true);
}
static void write_points(Value operation) {
  const Value points = js_get(operation, A_points);
  InkBytes bytes;
  out_byte(js_truthy(js_get(operation, A_create)));
  if (is_nullish(points)) { out_varint(0); return; }
  if (!typed_bytes(points, PROTO_FLOAT32, &bytes)) js_type_error("CanvasPath points must be a Float32Array");
  if (bytes.length % 8) js_type_error("CanvasPath points must be x, y pairs");
  out_varint(bytes.length / 8 + 1);
  memcpy(out_space(bytes.length), bytes.data, bytes.length);
}
static void write_changes(Value changes) {
  const u32 count = array_like_length(changes);
  if (count % 2) js_type_error("invalid text batch length");
  out_varint(count / 2);
  for (u32 i = 0; i < count; i += 2) {
    out_varint((u64)js_number(js_elem(changes, number(i))));
    out_text(js_string(js_elem(changes, number(i + 1))), 0);
  }
}
static u32 operation_kind(Value operation) {
  switch (js_atom(js_get(operation, A_op))) {
    case A_create: return OP_CREATE;
    case A_update: return OP_UPDATE;
    case A_canvaspath: return OP_PATH;  //? FLOAT32
    case A_text: return OP_TEXT;
    case A_insert: return OP_INSERT;
    case A_remove: return OP_REMOVE;
    case A_hidden: return OP_HIDDEN;
    default: js_type_error("unknown React operation");
  }
}
static void write_operation(Value operation) {
  const u32 kind = operation_kind(operation);
  out_byte(kind);
  if (kind == OP_TEXT) { write_changes(js_get(operation, A_changes)); return; }
  write_id(operation, A_id);
  if (kind == OP_CREATE) out_text(js_string(js_get(operation, A_type)), 0);
  if (kind == OP_PATH) write_points(operation);  //? FLOAT32
  if (kind <= OP_PATH) write_props(operation);
  if (kind == OP_INSERT || kind == OP_REMOVE) write_id(operation, A_parent);
  if (kind == OP_INSERT) write_id(operation, A_before);
  if (kind == OP_HIDDEN) out_byte(js_truthy(js_get(operation, A_value)));
}
static void write_commit(Value batch) {
  if (!is_array(batch)) js_type_error("Expected an array of React operations");
  for (u32 i = 0; i < ARR(batch)->obj.cell.length; i++) write_operation(js_elem(batch, number(i)));
  out_byte(OP_END);
}
//: __inkCommit(1) U
static Value host_commit(Function* f, Value self, u32 argc, const Value* argv) {
  host_check(HOST(commit, take_message(write_message(argv[0], write_commit))));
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
//: __inkUrl(3) SN
static Value host_url(Function* f, Value self, u32 argc, const Value* argv) {
  const InkBytes input = host_text(host_string(argv[1]));
  InkBytes base = { NULL, 0 };
  const bool against = !is_undefined(argv[2]);
  if (against) base = host_text(host_string(argv[2]));
  const InkBytes href = HOST(url, (u32)js_number(argv[0]), input, against ? &base : NULL);
  return href.data ? string(str_utf8(href.data, href.length)) : JS_NULL;
}
//: __inkIntl(3) SN
static Value host_intl(Function* f, Value self, u32 argc, const Value* argv) {
  const InkBytes request = host_text(host_string(argv[1])), value = host_text(host_string(argv[2]));
  const InkBytes result = HOST(intl, (u32)js_number(argv[0]), request, &value);
  return result.data ? string(str_utf8(result.data, result.length)) : JS_NULL;
}
