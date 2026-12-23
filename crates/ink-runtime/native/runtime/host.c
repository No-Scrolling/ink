// The host functions that Ink's SDK calls.

static void host_check(int32_t status) {
  if (status == INK_OK) return;
  const InkBytes message = S->host->error(S->host->context);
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

//: __inkPost(1) U
static Value host_post(Function* f, Value self, u32 argc, const Value* argv) {
  host_check(S->host->post(S->host->context, host_text(host_string(argv[0]))));
  return UNDEFINED;
}
//: __inkNow(0) D
static Value host_now(Function* f, Value self, u32 argc, const Value* argv) { return number(S->host->now(S->host->context)); }
//: __inkNextId(0) D
static Value host_next_id(Function* f, Value self, u32 argc, const Value* argv) {
  double id = 0;
  host_check(S->host->next_id(S->host->context, &id));
  return number(id);
}
//: __inkSchedule(2) U
static Value host_schedule(Function* f, Value self, u32 argc, const Value* argv) {
  S->host->schedule(S->host->context, js_number(argv[0]), js_number(argv[1]));
  return UNDEFINED;
}
//: __inkCancelTimer(1) U
static Value host_cancel(Function* f, Value self, u32 argc, const Value* argv) {
  S->host->cancel(S->host->context, js_number(argv[0]));
  return UNDEFINED;
}
//: __inkUrl(3) S
static Value host_url(Function* f, Value self, u32 argc, const Value* argv) {
  const InkBytes input = host_text(host_string(argv[1]));
  InkBytes base = { NULL, 0 };
  const bool against = !is_undefined(argv[2]);
  if (against) base = host_text(host_string(argv[2]));
  const InkBytes href = S->host->url(S->host->context, js_number(argv[0]), input, against ? &base : NULL);
  return href.data ? string(str_utf8(href.data, href.length)) : UNDEFINED;
}
//: __inkHook(2) U
static Value host_hook(Function* f, Value self, u32 argc, const Value* argv) {
  S->hooks[(u32)js_number(argv[0])] = argv[1];
  return UNDEFINED;
}
