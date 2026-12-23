// `normalize`, `localeCompare` and changes of case.

enum { FORM_C, FORM_D, FORM_KC, FORM_KD, UPPER_CASE, LOWER_CASE };

static i32 converted(int how, u16* to, i32 room, const u16* from, i32 length, int* error) {
  if (how == UPPER_CASE) return u_strToUpper(to, room, from, length, "", error);
  if (how == LOWER_CASE) return u_strToLower(to, room, from, length, "", error);
  const void* form = (how == FORM_C ? unorm2_getNFCInstance : how == FORM_D ? unorm2_getNFDInstance : how == FORM_KC ? unorm2_getNFKCInstance : unorm2_getNFKDInstance)(error);
  return unorm2_normalize(form, from, length, to, room, error);
}

static Str* str_convert(const Str* s, int how) {
  const u32 length = s->cell.length;
  Str* from = str_alloc(length, true);
  copy_units(from, 0, s, 0, length);
  for (i32 room = length + 8;;) {
    Str* to = str_alloc(room, true);
    int error = 0;
    const i32 size = converted(how, (u16*)to->chars, room, (u16*)from->chars, length, &error);
    if (size > room) { room = size; continue; }
    // Only text beyond Latin-1 is kept wide.
    Builder b = { 0 };
    for (i32 i = 0; i < size; i++) build_unit(&b, ((u16*)to->chars)[i]);
    return build_end(&b);
  }
}

//: String.prototype.normalize(0) S
static Value string_normalize(Function* f, Value self, u32 argc, const Value* argv) {
  Str* s = this_text(self);
  int form = 0;
  if (!is_undefined(argv[0])) {
    static const char* const forms[] = { "NFC", "NFD", "NFKC", "NFKD" };
    const Str* name = js_string(argv[0]);
    for (form = 0;; form++) {
      if (form == 4) js_error(PROTO_RANGE_ERROR, "The normalization form should be one of NFC, NFD, NFKC, NFKD");
      u32 i = 0;
      while (i < name->cell.length && forms[form][i] && str_at(name, i) == (u8)forms[form][i]) i++;
      if (i == name->cell.length && !forms[form][i]) break;
    }
  }
  return string(str_convert(s, form));
}

//: String.prototype.localeCompare(1) I
static Value string_locale_compare(Function* f, Value self, u32 argc, const Value* argv) {
  const Str *a = this_text(self), *b = js_string(argv[0]);
  // Latin-1 has nothing to compose.
  if (a->cell.flags & STR_WIDE) a = str_convert(a, FORM_C);
  if (b->cell.flags & STR_WIDE) b = str_convert(b, FORM_C);
  for (u32 i = 0, j = 0;;) {
    if (i == a->cell.length || j == b->cell.length) return integer((i < a->cell.length) - (j < b->cell.length));
    const u32 x = str_point(a, &i), y = str_point(b, &j);
    if (x != y) return integer(x < y ? -1 : 1);
  }
}

// The text which changes nothing before `*at`, which most text is to its end or nearly.
INLINE u32 unchanged_case(const Str* s, u8 first) {
  u32 at = 0;
  if (!(s->cell.flags & STR_WIDE)) {
    const u8* chars = str_chars(s);
    while (at < s->cell.length && chars[at] < 0x80 && (u8)(chars[at] - first) >= 26) at++;
  }
  return at;
}

// ASCII changes in place.
static Str* ascii_case(const Str* s, u32 at, u8 first) {
  if (s->cell.flags & STR_WIDE) return NULL;
  const u8* chars = str_chars(s);
  Str* out = str_alloc(s->cell.length, false);
  memcpy(out->chars, chars, at);
  for (; at < s->cell.length; at++) {
    const u8 c = chars[at];
    if (c >= 0x80) return NULL;
    out->chars[at] = (u8)(c - first) < 26 ? c ^ 32 : c;
  }
  return out;
}

static Value string_cased(Value self, u8 first, int how) {
  Str* s = this_text(self);
  const u32 kept = unchanged_case(s, first);
  if (kept == s->cell.length) return string(s);
  Str* out = ascii_case(s, kept, first);
  return string(out ? out : str_convert(s, how));
}

//: String.prototype.toUpperCase(0) S
//: String.prototype.toLocaleUpperCase(0) S
static Value string_upper(Function* f, Value self, u32 argc, const Value* argv) { return string_cased(self, 'a', UPPER_CASE); }
//: String.prototype.toLowerCase(0) S
//: String.prototype.toLocaleLowerCase(0) S
static Value string_lower(Function* f, Value self, u32 argc, const Value* argv) { return string_cased(self, 'A', LOWER_CASE); }
