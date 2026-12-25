// `atob` and `btoa`: https://html.spec.whatwg.org/#atob
// And the base64 and hex methods of `Uint8Array`.

COLD __attribute__((noreturn)) static void invalid_character(const char* message) {
  const Value e = error_new(PROTO_ERROR, str_latin(message, strlen(message)));
  js_define(e, A_name, TEXT(InvalidCharacterError), P_WRITABLE | P_CONFIGURABLE);
  js_throw(e);
}

static const char base64_digits[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
static int base64_digit(u32 c) {
  return c >= 'A' && c <= 'Z' ? c - 'A' : c >= 'a' && c <= 'z' ? c - 'a' + 26 : c >= '0' && c <= '9' ? c - '0' + 52 : c == '+' ? 62 : c == '/' ? 63 : -1;
}

//: btoa(1) S
static Value global_btoa(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* s = js_string(argv[0]);
  const u32 length = s->cell.length;
  Str* made = str_alloc((length + 2) / 3 * 4, false);
  u8* out = made->chars;
  for (u32 at = 0; at < length; at += 3) {
    u32 group = 0;
    for (u32 i = 0; i < 3; i++) {
      const u32 c = at + i < length ? str_at(s, at + i) : 0;
      if (c > 255) invalid_character("The string to be encoded contains characters outside of the Latin1 range.");
      group = group << 8 | c;
    }
    for (u32 i = 0; i < 4; i++) *out++ = at + i > length ? '=' : base64_digits[group >> (18 - i * 6) & 63];
  }
  return string(made);
}

//: atob(1) S
static Value global_atob(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* s = js_string(argv[0]);
  Str* made = str_alloc(s->cell.length / 4 * 3 + 3, false);
  u32 length = 0, group = 0, count = 0, padding = 0;
  for (u32 at = 0; at < s->cell.length; at++) {
    const u32 c = str_at(s, at);
    if (c == ' ' || (c >= '\t' && c <= '\r' && c != '\v')) continue;
    if (c == '=') { padding++; continue; }
    const int digit = base64_digit(c);
    if (digit < 0 || padding) invalid_character("The string to be decoded is not correctly encoded.");
    group = group << 6 | digit;
    if (++count % 4) continue;
    made->chars[length++] = group >> 16; made->chars[length++] = group >> 8; made->chars[length++] = group;
  }
  if (count % 4 == 1 || (padding && (padding > 2 || (count + padding) % 4))) invalid_character("The string to be decoded is not correctly encoded.");
  if (count % 4 == 2) made->chars[length++] = group >> 4;
  if (count % 4 == 3) { made->chars[length++] = group >> 10; made->chars[length++] = group >> 2; }
  made->cell.length = length;
  return string(made);
}

static View* uint8_of(Value v) {
  if (!is_kind(v, K_TYPED) || ((View*)OBJ(v))->type != E_UINT8) js_type_error("Receiver is not a Uint8Array");
  return (View*)OBJ(v);
}
static const Str* string_only(Value v) {
  if (!is_string(v)) js_type_error("Expected a string");
  return STR(v);
}
static Value options_object(Value v) {
  if (!is_undefined(v) && !is_object(v)) js_type_error("Options must be an object");
  return v;
}
// Which of the names an option is, or the first if it is not given.
static u32 option_of(Value options, Key key, const char* first, const char* second, const char* third) {
  const Value v = is_undefined(options) ? UNDEFINED : js_get(options, key);
  if (is_undefined(v)) return 0;
  const char* const names[] = { first, second, third };
  for (u32 i = 0; i < 3 && is_string(v); i++) if (names[i] && str_equal(STR(v), str_latin(names[i], strlen(names[i])))) return i;
  js_type_error("Unknown value of an option");
}

enum { CHUNK_LOOSE, CHUNK_STRICT, CHUNK_STOP };
// What a decoder got through: characters read, bytes written, and whether it then found a mistake.
typedef struct Decoded { u32 read, written; bool bad; } Decoded;

static u32 skip_space(const Str* s, u32 at) {
  while (at < s->cell.length) {
    const u32 c = str_at(s, at);
    if (!(c == ' ' || c == '\t' || c == '\n' || c == '\f' || c == '\r')) break;
    at++;
  }
  return at;
}
// Writes the bytes of the last, shorter group, and returns false if it has bits left over that it may not.
static bool last_group(u32 group, u32 count, bool exact, u8* out, u32* written) {
  const u32 spare = count == 2 ? 4 : 2;
  if (exact && group & ((1u << spare) - 1)) return false;
  group >>= spare;
  if (count == 3) out[(*written)++] = group >> 8;
  out[(*written)++] = group;
  return true;
}
// https://tc39.es/proposal-arraybuffer-base64/spec/#sec-frombase64
static Decoded from_base64(const Str* s, bool url, u32 last, u8* out, u32 most) {
  Decoded d = { 0, 0, false };
  const u32 length = s->cell.length;
  u32 group = 0, count = 0, at = 0;
  if (!most) return d;
  for (;;) {
    at = skip_space(s, at);
    if (at == length) {
      if (count) {
        if (last == CHUNK_STOP) return d;
        if (last == CHUNK_STRICT || count == 1) goto bad;
        last_group(group, count, false, out, &d.written);
      }
      d.read = length;
      return d;
    }
    u32 c = str_at(s, at++);
    if (c == '=') {
      if (count < 2) goto bad;
      at = skip_space(s, at);
      if (count == 2) {
        if (at == length) { if (last == CHUNK_STOP) return d; goto bad; }
        if (str_at(s, at) == '=') at = skip_space(s, at + 1);
        else goto bad;
      }
      if (at < length || !last_group(group, count, last == CHUNK_STRICT, out, &d.written)) goto bad;
      d.read = length;
      return d;
    }
    if (url) {
      if (c == '+' || c == '/') goto bad;
      c = c == '-' ? '+' : c == '_' ? '/' : c;
    }
    const int digit = base64_digit(c);
    if (digit < 0) goto bad;
    const u32 room = most - d.written;
    if ((room == 1 && count == 2) || (room == 2 && count == 3)) return d;
    group = group << 6 | digit;
    if (++count < 4) continue;
    out[d.written++] = group >> 16; out[d.written++] = group >> 8; out[d.written++] = group;
    d.read = at;
    group = count = 0;
    if (d.written == most) return d;
  }
bad:
  d.bad = true;
  return d;
}
static Decoded from_hex(const Str* s, u8* out, u32 most) {
  Decoded d = { 0, 0, false };
  if (s->cell.length % 2) { d.bad = true; return d; }
  for (; d.read < s->cell.length && d.written < most; d.read += 2) {
    const u32 high = digit_of(str_at(s, d.read)), low = digit_of(str_at(s, d.read + 1));
    if (high > 15 || low > 15) { d.bad = true; break; }
    out[d.written++] = high << 4 | low;
  }
  return d;
}
static void check_decoded(Decoded d) {
  if (d.bad) js_error(PROTO_SYNTAX_ERROR, "The string is not correctly encoded");
}
static Value decoded_array(const u8* bytes, Decoded d) {
  check_decoded(d);
  return typed_from_bytes(bytes, d.written);
}
// Where `setFrom` writes, which the view must still have.
static u8* set_target(const View* v, u32* most) {
  const i64 length = view_length(v);
  if (length < 0) js_type_error("Typed array is out of bounds");
  *most = length;
  return element_at(v, 0);
}
static Value set_result(Decoded d) {
  check_decoded(d);
  const Value result = js_plain();
  js_define(result, A_read, number(d.read), P_PLAIN);
  js_define(result, A_written, number(d.written), P_PLAIN);
  return result;
}

//: Uint8Array.fromBase64(1) O
static Value uint8_from_base64(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* s = string_only(argv[0]);
  const Value options = options_object(argv[1]);
  const bool url = option_of(options, A_alphabet, "base64", "base64url", NULL);
  const u32 last = option_of(options, A_lastChunkHandling, "loose", "strict", "stop-before-partial");
  Bytes* bytes = bytes_new(s->cell.length / 4 * 3 + 3);
  return decoded_array(bytes->bytes, from_base64(s, url, last, bytes->bytes, 0xffffffffu));
}
//: Uint8Array.prototype.setFromBase64(1) O
static Value uint8_set_from_base64(Function* f, Value self, u32 argc, const Value* argv) {
  const View* v = uint8_of(self);
  const Str* s = string_only(argv[0]);
  const Value options = options_object(argv[1]);
  const bool url = option_of(options, A_alphabet, "base64", "base64url", NULL);
  const u32 last = option_of(options, A_lastChunkHandling, "loose", "strict", "stop-before-partial");
  u32 most;
  u8* out = set_target(v, &most);
  return set_result(from_base64(s, url, last, out, most));
}
//: Uint8Array.fromHex(1) O
static Value uint8_from_hex(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* s = string_only(argv[0]);
  Bytes* bytes = bytes_new(s->cell.length / 2);
  return decoded_array(bytes->bytes, from_hex(s, bytes->bytes, 0xffffffffu));
}
//: Uint8Array.prototype.setFromHex(1) O
static Value uint8_set_from_hex(Function* f, Value self, u32 argc, const Value* argv) {
  const View* v = uint8_of(self);
  const Str* s = string_only(argv[0]);
  u32 most;
  u8* out = set_target(v, &most);
  return set_result(from_hex(s, out, most));
}
//: Uint8Array.prototype.toBase64(0) S
static Value uint8_to_base64(Function* f, Value self, u32 argc, const Value* argv) {
  const View* v = uint8_of(self);
  const Value options = options_object(argv[0]);
  const bool url = option_of(options, A_alphabet, "base64", "base64url", NULL);
  const bool bare = !is_undefined(options) && js_truthy(js_get(options, A_omitPadding));
  u32 length;
  const u8* in = set_target(v, &length);
  Str* made = str_alloc(bare ? (length * 4 + 2) / 3 : (length + 2) / 3 * 4, false);
  u8* out = made->chars;
  for (u32 at = 0; at < length; at += 3) {
    u32 group = 0;
    for (u32 i = 0; i < 3; i++) group = group << 8 | (at + i < length ? in[at + i] : 0);
    for (u32 i = 0; i < 4; i++) {
      if (at + i > length) { if (!bare) *out++ = '='; continue; }
      const char c = base64_digits[group >> (18 - i * 6) & 63];
      *out++ = !url ? c : c == '+' ? '-' : c == '/' ? '_' : c;
    }
  }
  return string(made);
}
//: Uint8Array.prototype.toHex(0) S
static Value uint8_to_hex(Function* f, Value self, u32 argc, const Value* argv) {
  u32 length;
  const u8* in = set_target(uint8_of(self), &length);
  Str* made = str_alloc(length * 2, false);
  for (u32 i = 0; i < length * 2; i++) made->chars[i] = "0123456789abcdef"[i % 2 ? in[i / 2] & 15 : in[i / 2] >> 4];
  return string(made);
}
