// `String` and its prototype. Unicode tables come from `tables.ts`.
#include <pthread.h>

// An object which holds a primitive, as `new String` and its like make.
static Value boxed_new(Value value, Value target, enum Proto proto) {
  Boxed* o = (Boxed*)object_alloc(sizeof(Boxed), K_BOXED, proto);
  o->value = value;
  o->obj.shape = shape_for(target, proto);
  return object(o);
}
static Value unboxed(Value v) { return is_kind(v, K_BOXED) ? ((Boxed*)OBJ(v))->value : v; }

static Str* this_text(Value self) {
  if (likely(is_string(self))) return STR(self);
  if (is_nullish(self)) js_type_error("String.prototype method called on null or undefined");
  return js_string(self);
}

// An index from the start or, when negative, from the end.
static u32 text_index(Value v, u32 length, u32 missing) {
  if (is_undefined(v)) return missing;
  double d = to_integer(v);
  if (d < 0) d += length;
  return d < 0 ? 0 : d > length ? length : d;
}
static u32 clamped_index(Value v, u32 length) {
  const double d = to_integer(v);
  return d < 0 ? 0 : d > length ? length : d;
}

//: new String(1) STRING S
static Value string_construct(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = js_take_new_target();
  Value v = argv[0];
  if (!argc) v = EMPTY_STRING;
  else if (is_symbol(v) && self != HOLE) v = symbol_text(v);
  else v = string(js_string(v));
  return self == HOLE ? boxed_new(v, target, PROTO_STRING) : v;
}

static Value string_this(Value self) {
  const Value v = unboxed(self);
  if (is_string(v)) return v;
  if (self == S->protos[PROTO_STRING]) return EMPTY_STRING;
  js_type_error("Not a string");
}
//: String.prototype.toString(0) S
static Value string_to_string(Function* f, Value self, u32 argc, const Value* argv) { return string_this(self); }
//: String.prototype.valueOf(0) S
static Value string_value_of(Function* f, Value self, u32 argc, const Value* argv) { return string_this(self); }

//: String.fromCharCode(1) S
static Value string_from_char_code(Function* f, Value self, u32 argc, const Value* argv) {
  if (argc == 1) return string(str_char((u16)to_int32(js_number(argv[0]))));
  Builder b = { 0 };
  for (u32 i = 0; i < argc; i++) build_unit(&b, (u16)to_int32(js_number(argv[i])));
  return string(build_end(&b));
}

static void build_point(Builder* b, u32 c) {
  if (c <= 0xffff) { build_unit(b, c); return; }
  build_unit(b, 0xd7c0 + (c >> 10));
  build_unit(b, 0xdc00 | (c & 0x3ff));
}

//: String.fromCodePoint(1) S
static Value string_from_code_point(Function* f, Value self, u32 argc, const Value* argv) {
  Builder b = { 0 };
  for (u32 i = 0; i < argc; i++) {
    const double d = js_number(argv[i]);
    if (!(d >= 0 && d <= 0x10ffff && d == trunc(d))) js_error(PROTO_RANGE_ERROR, "Invalid code point");
    build_point(&b, d);
  }
  return string(build_end(&b));
}

//: String.raw(1) S
static Value string_raw(Function* f, Value self, u32 argc, const Value* argv) {
  const Value literals = js_object_of(js_get(js_object_of(argv[0]), A_raw));
  const double length = to_integer(js_get(literals, A_length));
  Builder b = { 0 };
  for (u32 i = 0; i < length; i++) {
    build_str(&b, js_string(js_elem(literals, number(i))));
    if (i + 1 < length && i + 1 < argc) build_str(&b, js_string(argv[i + 1]));
  }
  return string(build_end(&b));
}

// Characters

//: String.prototype.charCodeAt(1) D
static Value string_char_code_at(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* s = this_text(self);
  const double at = to_integer(argv[0]);
  return at >= 0 && at < s->cell.length ? integer(str_at(s, at)) : number(NAN);
}
//: String.prototype.charAt(1) S
static Value string_char_at(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* s = this_text(self);
  const double at = to_integer(argv[0]);
  return at >= 0 && at < s->cell.length ? string(str_char(str_at(s, at))) : EMPTY_STRING;
}
//: String.prototype.at(1) SU
static Value string_at(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* s = this_text(self);
  double at = to_integer(argv[0]);
  if (at < 0) at += s->cell.length;
  return at >= 0 && at < s->cell.length ? string(str_char(str_at(s, at))) : UNDEFINED;
}
//: String.prototype.codePointAt(1) IU
static Value string_code_point_at(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* s = this_text(self);
  const double d = to_integer(argv[0]);
  if (!(d >= 0 && d < s->cell.length)) return UNDEFINED;
  u32 at = d;
  return integer(str_point(s, &at));
}

// Searching

//: String.prototype.indexOf(1) I
static Value string_index_of(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* s = this_text(self);
  const Str* find = js_string(argv[0]);
  const u32 from = is_undefined(argv[1]) ? 0 : clamped_index(argv[1], s->cell.length);
  return integer(str_find(s, find, from));
}

//: String.prototype.lastIndexOf(1) I
static Value string_last_index_of(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* s = this_text(self);
  const Str* find = js_string(argv[0]);
  const double position = js_number(argv[1]);
  const u32 length = s->cell.length, size = find->cell.length;
  if (size > length) return integer(-1);
  u32 from = length - size;
  if (!isnan(position) && position < from) from = position < 0 ? 0 : position;
  for (i32 i = from; i >= 0; i--) if (units_equal(s, i, find)) return integer(i);
  return integer(-1);
}

static bool is_regexp_like(Value v) {
  if (!is_object(v)) return false;
  const Value matcher = js_get(v, SYM_match);
  return is_undefined(matcher) ? is_kind(v, K_REGEXP) : js_truthy(matcher);
}

// `includes`, `startsWith` and `endsWith`.
enum { FIND_INCLUDES, FIND_STARTS, FIND_ENDS };
static Value string_test(Value self, const Value* argv, int mode) {
  const Str* s = this_text(self);
  if (is_regexp_like(argv[0])) js_type_error("The argument must not be a regular expression");
  const Str* find = js_string(argv[0]);
  const u32 length = s->cell.length, size = find->cell.length;
  if (mode == FIND_ENDS) {
    const u32 end = is_undefined(argv[1]) ? length : clamped_index(argv[1], length);
    return boolean(size <= end && units_equal(s, end - size, find));
  }
  const u32 from = is_undefined(argv[1]) ? 0 : clamped_index(argv[1], length);
  if (mode == FIND_STARTS) return boolean(size <= length - from && units_equal(s, from, find));
  return boolean(str_find(s, find, from) >= 0);
}
//: String.prototype.includes(1) B
static Value string_includes(Function* f, Value self, u32 argc, const Value* argv) { return string_test(self, argv, FIND_INCLUDES); }
//: String.prototype.startsWith(1) B
static Value string_starts_with(Function* f, Value self, u32 argc, const Value* argv) { return string_test(self, argv, FIND_STARTS); }
//: String.prototype.endsWith(1) B
static Value string_ends_with(Function* f, Value self, u32 argc, const Value* argv) { return string_test(self, argv, FIND_ENDS); }

// Parts

//: String.prototype.slice(2) S
static Value string_slice(Function* f, Value self, u32 argc, const Value* argv) {
  Str* s = this_text(self);
  const u32 length = s->cell.length, start = text_index(argv[0], length, 0);
  return string(str_slice(s, start, text_index(argv[1], length, length)));
}
//: String.prototype.substring(2) S
static Value string_substring(Function* f, Value self, u32 argc, const Value* argv) {
  Str* s = this_text(self);
  const u32 length = s->cell.length, a = clamped_index(argv[0], length), b = is_undefined(argv[1]) ? length : clamped_index(argv[1], length);
  return string(a < b ? str_slice(s, a, b) : str_slice(s, b, a));
}
//: String.prototype.substr(2) S
static Value string_substr(Function* f, Value self, u32 argc, const Value* argv) {
  Str* s = this_text(self);
  const u32 length = s->cell.length, start = text_index(argv[0], length, 0);
  const u32 count = is_undefined(argv[1]) ? length : clamped_index(argv[1], length);
  return string(str_slice(s, start, count < length - start ? start + count : length));
}

//: String.prototype.concat(1) S
static Value string_concat(Function* f, Value self, u32 argc, const Value* argv) {
  Str* s = this_text(self);
  for (u32 i = 0; i < argc; i++) s = str_concat(s, js_string(argv[i]));
  return string(s);
}

//: String.prototype.repeat(1) S
static Value string_repeat(Function* f, Value self, u32 argc, const Value* argv) {
  Str* s = this_text(self);
  const double count = to_integer(argv[0]);
  if (count < 0 || count == INFINITY) js_error(PROTO_RANGE_ERROR, "Invalid count value");
  const u32 length = s->cell.length;
  if (!length || !count) return EMPTY_STRING;
  if (count * length > 0x1fffffff) js_error(PROTO_RANGE_ERROR, "Invalid string length");
  const u32 total = length * (u32)count;
  const bool wide = s->cell.flags & STR_WIDE;
  Str* out = str_alloc(total, wide);
  copy_units(out, 0, s, 0, length);
  for (u32 done = length; done < total; done *= 2) memcpy(out->chars + ((size_t)done << wide), out->chars, (size_t)(done < total - done ? done : total - done) << wide);
  return string(out);
}

static Value string_pad(Value self, const Value* argv, bool start) {
  Str* s = this_text(self);
  const double wanted = to_integer(argv[0]);
  if (!(wanted > s->cell.length)) return string(s);
  const Str* filler = is_undefined(argv[1]) ? str_char(' ') : js_string(argv[1]);
  const u32 size = filler->cell.length;
  if (!size) return string(s);
  if (wanted > 0x1fffffff) js_error(PROTO_RANGE_ERROR, "Invalid string length");
  u32 pad = (u32)wanted - s->cell.length;
  Builder b = { 0 };
  if (!start) build_str(&b, s);
  for (; pad >= size; pad -= size) build_str(&b, filler);
  build_part(&b, filler, 0, pad);
  if (start) build_str(&b, s);
  return string(build_end(&b));
}
//: String.prototype.padStart(1) S
static Value string_pad_start(Function* f, Value self, u32 argc, const Value* argv) { return string_pad(self, argv, true); }
//: String.prototype.padEnd(1) S
static Value string_pad_end(Function* f, Value self, u32 argc, const Value* argv) { return string_pad(self, argv, false); }

static Value string_trimmed(Value self, int ends) {
  Str* s = this_text(self);
  u32 start = 0, end = s->cell.length;
  if (ends & 1) while (start < end && is_space(str_at(s, start))) start++;
  if (ends & 2) while (end > start && is_space(str_at(s, end - 1))) end--;
  return string(str_slice(s, start, end));
}
//: String.prototype.trim(0) S
static Value string_trim(Function* f, Value self, u32 argc, const Value* argv) { return string_trimmed(self, 3); }
//: String.prototype.trimStart(0) S
//: String.prototype.trimLeft(0) S
static Value string_trim_start(Function* f, Value self, u32 argc, const Value* argv) { return string_trimmed(self, 1); }
//: String.prototype.trimEnd(0) S
//: String.prototype.trimRight(0) S
static Value string_trim_end(Function* f, Value self, u32 argc, const Value* argv) { return string_trimmed(self, 2); }

// The first half of a pair which has no other at or after `at`, or the length.
static u32 lone_surrogate(const Str* s, u32 at) {
  if (!(s->cell.flags & STR_WIDE)) return s->cell.length;
  while (at < s->cell.length) {
    const u32 from = at, c = str_point(s, &at);
    if ((c & 0xfffff800) == 0xd800) return from;
  }
  return at;
}
//: String.prototype.isWellFormed(0) B
static Value string_is_well_formed(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* s = this_text(self);
  return boolean(lone_surrogate(s, 0) == s->cell.length);
}
//: String.prototype.toWellFormed(0) S
static Value string_to_well_formed(Function* f, Value self, u32 argc, const Value* argv) {
  Str* s = this_text(self);
  u32 at = lone_surrogate(s, 0);
  if (at == s->cell.length) return string(s);
  Str* out = str_alloc(s->cell.length, true);
  copy_units(out, 0, s, 0, s->cell.length);
  for (; at < s->cell.length; at = lone_surrogate(s, at + 1)) ((u16*)out->chars)[at] = 0xfffd;
  return string(out);
}

// Case

// What `c` maps to in the runs of a table, or `c` itself.
static u32 run_map(const u8* at, const u8* stop, u32 c) {
  u32 end = 0;
  while (at < stop) {
    u32 part[3];
    for (int i = 0; i < 3; i++) {
      u32 value = 0, shift = 0;
      do { value |= (u32)(*at & 127) << shift; shift += 7; } while (*at++ & 128);
      part[i] = value;
    }
    const u32 start = end + part[0], step = 1 + (part[1] & 1);
    if (c < start) break;
    end = start + ((part[1] >> 1) - 1) * step + 1;
    if (c < end) return (c - start) % step ? c : c + (part[2] & 1 ? ~(part[2] >> 1) : part[2] >> 1);
  }
  return c;
}
#define RUN_MAP(table, c) run_map(table, table + sizeof table, c)

static void build_upper(Builder* b, u32 c) {
  if (c == 0xdf) { build_text(b, "SS"); return; }
  if (c == 0xb5) { build_unit(b, 0x39c); return; }
  if (c == 0xff) { build_unit(b, 0x178); return; }
  if (c < 0x100) { build_unit(b, (c - 'a' < 26 || (c >= 0xe0 && c != 0xf7)) ? c - 32 : c); return; }
  for (u32 i = 0; i < sizeof case_upper_special / 2; i += 2 + case_upper_special[i + 1]) {
    if (case_upper_special[i] != c) continue;
    for (u32 j = 0; j < case_upper_special[i + 1]; j++) build_unit(b, case_upper_special[i + 2 + j]);
    return;
  }
  build_point(b, RUN_MAP(case_upper_runs, c));
}

// Whether the nearest character on one side, passing over those which do not count, has case.
static bool cased_beside(const Str* s, u32 at, int way) {
  for (;;) {
    if (way < 0 ? !at : at >= s->cell.length) return false;
    if (way < 0) {
      at--;
      if (at && (str_at(s, at) & 0xfc00) == 0xdc00 && (str_at(s, at - 1) & 0xfc00) == 0xd800) at--;
    }
    u32 next = at;
    u32 c = str_point(s, &next);
    const bool ignored = c < 0x100 ? c == '\'' || c == '.' || c == ':' || c == '^' || c == '`' || c == 0xa8 || c == 0xad || c == 0xaf || c == 0xb4 || c == 0xb7 || c == 0xb8
      : RUN_MAP(case_ignorable_runs, c) != c;
    if (!ignored) return c < 0x100 ? (c | 32) - 'a' < 26 || c == 0xaa || c == 0xb5 || c == 0xba || (c >= 0xc0 && c != 0xd7 && c != 0xf7) : RUN_MAP(cased_runs, c) != c;
    if (way > 0) at = next;
  }
}

static void build_lower(Builder* b, const Str* s, u32 from, u32 to, u32 c) {
  if (c < 0x100) build_unit(b, (c - 'A' < 26 || (c >= 0xc0 && c <= 0xde && c != 0xd7)) ? c + 32 : c);
  else if (c == 0x130) { build_unit(b, 'i'); build_unit(b, 0x307); }
  else if (c == 0x3a3) build_unit(b, cased_beside(s, from, -1) && !cased_beside(s, to, 1) ? 0x3c2 : 0x3c3);
  else build_point(b, RUN_MAP(case_lower_runs, c));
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

// ASCII changes in place. Anything else goes a code point at a time.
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

//: String.prototype.toUpperCase(0) S
//: String.prototype.toLocaleUpperCase(0) S
static Value string_upper(Function* f, Value self, u32 argc, const Value* argv) {
  Str* s = this_text(self);
  const u32 kept = unchanged_case(s, 'a');
  if (kept == s->cell.length) return string(s);
  Str* out = ascii_case(s, kept, 'a');
  if (out) return string(out);
  Builder b = { 0 };
  build_part(&b, s, 0, kept);
  for (u32 at = kept; at < s->cell.length;) build_upper(&b, str_point(s, &at));
  return string(build_end(&b));
}

//: String.prototype.toLowerCase(0) S
//: String.prototype.toLocaleLowerCase(0) S
static Value string_lower(Function* f, Value self, u32 argc, const Value* argv) {
  Str* s = this_text(self);
  const u32 kept = unchanged_case(s, 'A');
  if (kept == s->cell.length) return string(s);
  Str* out = ascii_case(s, kept, 'A');
  if (out) return string(out);
  Builder b = { 0 };
  build_part(&b, s, 0, kept);
  for (u32 at = kept; at < s->cell.length;) {
    const u32 from = at, c = str_point(s, &at);
    build_lower(&b, s, from, at, c);
  }
  return string(build_end(&b));
}

// Replacing and splitting

// Appends a replacement, expanding `$&`, `$1`, `$<name>` and the rest (GetSubstitution). `captures`
// holds `count` strings or undefined, and `groups` is an object or undefined.
static void string_expand(Builder* b, const Str* replacement, const Str* matched, const Str* text, u32 position, const Value* captures, u32 count, Value groups) {
  const u32 length = replacement->cell.length;
  u32 from = 0;
  for (u32 i = 0; i + 1 < length; i++) {
    if (str_at(replacement, i) != '$') continue;
    const u32 next = str_at(replacement, i + 1);
    u32 end = i + 2;
    const Str* part = NULL;
    u32 start = 0, stop = 0;
    if (next == '$') { part = replacement; start = i; stop = i + 1; }
    else if (next == '&') { part = matched; stop = matched->cell.length; }
    else if (next == '`') { part = text; stop = position < text->cell.length ? position : text->cell.length; }
    else if (next == '\'') {
      part = text;
      start = position + matched->cell.length;
      stop = text->cell.length;
    } else if (next - '0' < 10) {
      u32 n = next - '0';
      const u32 second = i + 2 < length ? str_at(replacement, i + 2) - '0' : 10;
      if (second < 10 && n * 10 + second >= 1 && n * 10 + second <= count) { n = n * 10 + second; end++; }
      if (n < 1 || n > count) continue;
      if (!is_undefined(captures[n - 1])) { part = STR(captures[n - 1]); stop = part->cell.length; }
    } else if (next == '<' && !is_undefined(groups)) {
      u32 close = i + 2;
      while (close < length && str_at(replacement, close) != '>') close++;
      if (close == length) continue;
      const Value capture = js_get(groups, js_key(string(str_slice((Str*)replacement, i + 2, close))));
      if (!is_undefined(capture)) { part = js_string(capture); stop = part->cell.length; }
      end = close + 1;
    } else continue;
    build_part(b, replacement, from, i);
    if (part) build_part(b, part, start, stop);
    from = end;
    i = end - 1;
  }
  build_part(b, replacement, from, length);
}

// The method through which an object takes over one of these.
static Value method_of(Value v, Key symbol) {
  if (!is_object(v)) return UNDEFINED;
  const Value method = js_get(v, symbol);
  return is_nullish(method) ? UNDEFINED : method;
}

// RequireObjectCoercible(this), before anything looks at the arguments.
static void check_this(Value self) { if (is_nullish(self)) js_type_error("String.prototype method called on null or undefined"); }

static void require_global(Value regexp) {
  const Value flags = js_get(regexp, A_flags);
  if (is_nullish(flags)) js_type_error("RegExp flags must not be null or undefined");
  if (str_find(js_string(flags), str_char('g'), 0) < 0) js_type_error("A regular expression without the g flag cannot be used here");
}

static Value string_replaced(Value self, const Value* argv, bool all) {
  check_this(self);
  const Value search = argv[0];
  Value replace = argv[1];
  if (is_object(search)) {
    if (all && is_regexp_like(search)) require_global(search);
    const Value method = method_of(search, SYM_replace);
    if (!is_undefined(method)) return js_call(method, search, 2, (Value[4]){ self, replace });
  }
  Str* s = this_text(self);
  Str* find = js_string(search);
  const bool function = is_callable(replace);
  if (!function) replace = string(js_string(replace));
  i32 at = str_find(s, find, 0);
  if (at < 0) return string(s);
  Builder b = { 0 };
  u32 done = 0;
  const u32 size = find->cell.length;
  do {
    build_part(&b, s, done, at);
    if (function) build_str(&b, js_string(js_call(replace, UNDEFINED, 3, (Value[4]){ string(find), integer(at), string(s) })));
    else string_expand(&b, STR(replace), find, s, at, NULL, 0, UNDEFINED);
    done = at + size;
    const u32 next = at + (size ? size : 1);
    at = all && next <= s->cell.length ? str_find(s, find, next) : -1;
    if (!size && at < (i32)done) at = -1;
  } while (at >= 0);
  build_part(&b, s, done, s->cell.length);
  return string(build_end(&b));
}
//: String.prototype.replace(2) S*
static Value string_replace(Function* f, Value self, u32 argc, const Value* argv) { return string_replaced(self, argv, false); }
//: String.prototype.replaceAll(2) S*
static Value string_replace_all(Function* f, Value self, u32 argc, const Value* argv) { return string_replaced(self, argv, true); }

//: String.prototype.split(2) A*
static Value string_split(Function* f, Value self, u32 argc, const Value* argv) {
  check_this(self);
  const Value separator = argv[0], limit = argv[1];
  const Value method = method_of(separator, SYM_split);
  if (!is_undefined(method)) return js_call(method, separator, 2, (Value[4]){ self, limit });
  Str* s = this_text(self);
  const u32 most = is_undefined(limit) ? 0xffffffffu : (u32)to_int32(js_number(limit));
  const Str* find = js_string(separator);
  const Value list = js_array(0, NULL);
  if (!most) return list;
  if (is_undefined(separator)) { array_push(ARR(list), string(s)); return list; }
  const u32 length = s->cell.length, size = find->cell.length;
  if (!size) {
    for (u32 i = 0; i < length && i < most; i++) array_push(ARR(list), string(str_char(str_at(s, i))));
    return list;
  }
  u32 from = 0;
  for (i32 at; (at = str_find(s, find, from)) >= 0; from = at + size) {
    array_push(ARR(list), string(str_slice(s, from, at)));
    if (ARR(list)->obj.cell.length >= most) return list;
  }
  array_push(ARR(list), string(str_slice(s, from, length)));
  return list;
}

// `match`, `matchAll` and `search`, which make a regular expression of anything else.
static Value string_matched(Value self, Value regexp, Key symbol, Value flags) {
  check_this(self);
  if (is_object(regexp)) {
    if (symbol == SYM_matchAll && is_regexp_like(regexp)) require_global(regexp);
    const Value method = method_of(regexp, symbol);
    if (!is_undefined(method)) return js_call1(method, regexp, self);
  }
  Str* s = this_text(self);
  const Value made = js_construct(BUILTIN(B_regexp_construct), 2, (Value[4]){ regexp, flags }, BUILTIN(B_regexp_construct));
  return js_call1(js_get(made, symbol), made, string(s));
}
//: String.prototype.match(1) *
static Value string_match(Function* f, Value self, u32 argc, const Value* argv) { return string_matched(self, argv[0], SYM_match, UNDEFINED); }
//: String.prototype.matchAll(1) *
static Value string_match_all(Function* f, Value self, u32 argc, const Value* argv) { return string_matched(self, argv[0], SYM_matchAll, TEXT(g)); }
//: String.prototype.search(1) *
static Value string_search(Function* f, Value self, u32 argc, const Value* argv) { return string_matched(self, argv[0], SYM_search, UNDEFINED); }

// Iterating by code point

//= STRING_ITERATOR.@toStringTag "String Iterator"
//: String.prototype[Symbol.iterator](0) O
static Value string_iterator(Function* f, Value self, u32 argc, const Value* argv) {
  check_this(self);
  Iter* it = iter_new(IT_STRING, 1, PROTO_STRING_ITERATOR);
  it->values[0] = string(this_text(self));
  return object(it);
}

// The next character, as a string, or HOLE.
static Value string_next(Iter* it) {
  if (is_undefined(it->values[0])) return HOLE;
  Str* s = STR(it->values[0]);
  const u32 from = it->at;
  if (from >= s->cell.length) { it->values[0] = UNDEFINED; return HOLE; }
  const u32 c = str_point(s, &it->at);
  return string(it->at - from == 1 ? str_char(c) : str_slice(s, from, it->at));
}

//: STRING_ITERATOR.next(0) O
static Value string_iterator_next(Function* f, Value self, u32 argc, const Value* argv) {
  const Value v = string_next(iter_of(self, IT_STRING));
  return iterator_result(v == HOLE ? UNDEFINED : v, v == HOLE);
}
