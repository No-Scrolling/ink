// URI and legacy escaping, and the UTF-8 that `TextEncoder` and `TextDecoder` ask the host for.

// Letters and digits stay as they are, and so does what `kept` names.
static bool kept_as_is(u32 c, const char* kept) { return c < 0x80 && ((c | 32) - 'a' < 26 || c - '0' < 10 || (c && strchr(kept, c))); }

static void build_hex(Builder* b, u32 value, u32 digits) {
  while (digits--) build_unit(b, "0123456789ABCDEF"[value >> (digits * 4) & 15]);
}
static int hex_value(const Str* s, u32 at, u32 digits) {
  if (at + digits > s->cell.length) return -1;
  u32 value = 0;
  for (u32 i = 0; i < digits; i++) {
    const u32 digit = digit_of(str_at(s, at + i));
    if (digit > 15) return -1;
    value = value << 4 | digit;
  }
  return value;
}

COLD __attribute__((noreturn)) static void uri_error(void) { js_error(PROTO_URI_ERROR, "URI malformed"); }

static Value uri_encode(Value v, const char* kept) {
  const Str* s = js_string(v);
  Builder b = { 0 };
  for (u32 at = 0; at < s->cell.length;) {
    u32 c = str_point(s, &at);
    if (kept_as_is(c, kept)) { build_unit(&b, c); continue; }
    if ((c & 0xfffff800) == 0xd800) uri_error();
    const u32 more = c < 0x80 ? 0 : c < 0x800 ? 1 : c < 0x10000 ? 2 : 3;
    for (u32 i = 0; i <= more; i++) {
      const u32 part = c >> (6 * (more - i));
      build_unit(&b, '%');
      build_hex(&b, i ? 0x80 | (part & 0x3f) : more ? (0xf0 << (3 - more) & 0xff) | part : part, 2);
    }
  }
  return string(build_end(&b));
}

// `reserved` names what stays escaped.
static Value uri_decode(Value v, const char* reserved) {
  const Str* s = js_string(v);
  Builder b = { 0 };
  u32 done = 0;
  for (u32 at = 0; at < s->cell.length;) {
    if (str_at(s, at) != '%') { at++; continue; }
    const u32 start = at;
    const int first = hex_value(s, at + 1, 2);
    if (first < 0) uri_error();
    at += 3;
    u32 c = first;
    if (first >= 0x80) {
      const u32 length = first >= 0xf0 ? 4 : first >= 0xe0 ? 3 : 2;
      u8 bytes[4] = { first };
      for (u32 i = 1; i < length; i++, at += 3) {
        const int next = at < s->cell.length && str_at(s, at) == '%' ? hex_value(s, at + 1, 2) : -1;
        if (next < 0) uri_error();
        bytes[i] = next;
      }
      size_t used = 0;
      c = utf8_next(bytes, length, &used);
      if (used != length || (c == 0xfffd && first != 0xef)) uri_error();
    } else if (first && strchr(reserved, first)) continue;
    build_part(&b, s, done, start);
    build_point(&b, c);
    done = at;
  }
  if (!done) return string((Str*)s);
  build_part(&b, s, done, s->cell.length);
  return string(build_end(&b));
}

#define UNRESERVED "-_.!~*'()"
#define RESERVED ";/?:@&=+$,#"
//: encodeURIComponent(1) S
static Value encode_uri_component(Function* f, Value self, u32 argc, const Value* argv) { return uri_encode(argv[0], UNRESERVED); }
//: encodeURI(1) S
static Value encode_uri(Function* f, Value self, u32 argc, const Value* argv) { return uri_encode(argv[0], UNRESERVED RESERVED); }
//: decodeURIComponent(1) S
static Value decode_uri_component(Function* f, Value self, u32 argc, const Value* argv) { return uri_decode(argv[0], ""); }
//: decodeURI(1) S
static Value decode_uri(Function* f, Value self, u32 argc, const Value* argv) { return uri_decode(argv[0], RESERVED); }

//: escape(1) S
static Value global_escape(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* s = js_string(argv[0]);
  Builder b = { 0 };
  for (u32 i = 0; i < s->cell.length; i++) {
    const u32 c = str_at(s, i);
    if (kept_as_is(c, "@*_+-./")) { build_unit(&b, c); continue; }
    build_text(&b, c < 256 ? "%" : "%u");
    build_hex(&b, c, c < 256 ? 2 : 4);
  }
  return string(build_end(&b));
}
//: unescape(1) S
static Value global_unescape(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* s = js_string(argv[0]);
  Builder b = { 0 };
  for (u32 at = 0; at < s->cell.length; at++) {
    u32 c = str_at(s, at);
    if (c == '%') {
      int value = at + 1 < s->cell.length && str_at(s, at + 1) == 'u' ? hex_value(s, at + 2, 4) : -1;
      if (value >= 0) { c = value; at += 5; }
      else if ((value = hex_value(s, at + 1, 2)) >= 0) { c = value; at += 2; }
    }
    build_unit(&b, c);
  }
  return string(build_end(&b));
}

//: __inkEncodeUtf8(1) O
static Value host_encode_utf8(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* s = js_string(argv[0]);
  const size_t length = str_to_utf8(s, NULL);
  Bytes* bytes = gc_alloc(sizeof(Bytes) + length, K_BYTES);
  bytes->cell.length = length;
  str_to_utf8(s, bytes->bytes);
  return typed_from_bytes(bytes->bytes, length);
}

// Returns the text and how many bytes it took: a stream keeps a sequence which has not ended.
//: __inkDecodeUtf8(3) A
static Value host_decode_utf8(Function* f, Value self, u32 argc, const Value* argv) {
  InkBytes input;
  if (!typed_bytes(argv[0], PROTO_UINT8, &input)) js_type_error("Expected Uint8Array");
  const bool fatal = js_truthy(argv[1]), stream = js_truthy(argv[2]);
  const u8* text = input.data;
  const size_t length = input.length;
  size_t end = 0;
  while (end < length) {
    size_t at = end;
    const u32 c = utf8_next(text, length, &at);
    if (c == 0xfffd && !(at - end == 3 && text[end] == 0xef)) {
      if (stream && at == length && text[end] >= 0xc2 && text[end] <= 0xf4) break;
      if (fatal) js_type_error("Invalid UTF-8 data");
    }
    end = at;
  }
  const Value decoded = string(str_utf8(text, end));
  return js_array(2, (Value[]){ decoded, integer(end) });
}
