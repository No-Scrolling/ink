// `atob` and `btoa`: https://html.spec.whatwg.org/#atob

COLD __attribute__((noreturn)) static void invalid_character(const char* message) {
  const Value e = error_new(PROTO_ERROR, str_latin(message, strlen(message)));
  js_define(e, A_name, TEXT(InvalidCharacterError), P_WRITABLE | P_CONFIGURABLE);
  js_throw(e);
}

//: btoa(1) S
static Value global_btoa(Function* f, Value self, u32 argc, const Value* argv) {
  static const char digits[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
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
    for (u32 i = 0; i < 4; i++) *out++ = at + i > length ? '=' : digits[group >> (18 - i * 6) & 63];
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
    const int digit = c >= 'A' && c <= 'Z' ? c - 'A' : c >= 'a' && c <= 'z' ? c - 'a' + 26 : c >= '0' && c <= '9' ? c - '0' + 52 : c == '+' ? 62 : c == '/' ? 63 : -1;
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
