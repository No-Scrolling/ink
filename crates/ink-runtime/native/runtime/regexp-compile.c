// Compiles a pattern which is only known when the app runs. This is ../regexp.ts again, step for step:
// both must give the same words. See there for the form of a program.

#include <pthread.h>

// Growing lists of words. A thrown error leaves them for the collector.
typedef struct ReList { u32* at; u32 length, capacity; } ReList;
// A set of characters, as sorted pairs of first and last, and of strings which are not one character,
// each as its length and then its characters.
typedef struct ReSet { ReList ranges, strings; } ReSet;
typedef struct RePattern {
  ReList source, code, names;  // Each name is its group, its length and its units.
  u64 taken;                   // Names which a group in the current alternative may already have.
  u32 at, groups, registers, total;
  bool unicode, sets, ignore_case, multiline, dot_all, named;
} RePattern;

#define RE_LAST 0x10ffff

COLD __attribute__((noreturn)) static void re_fail(const char* why) {
  Builder b = { 0 };
  build_text(&b, "Invalid regular expression: ");
  build_text(&b, why);
  throw_text(PROTO_SYNTAX_ERROR, build_end(&b));
}

static void re_splice(ReList* list, u32 where, u32 remove, const u32* words, u32 count) {
  const u32 length = list->length - remove + count;
  if (length > list->capacity) {
    if (length > 1u << 20) re_fail("Regular expression too large");
    u32* larger = (u32*)((Bytes*)gc_alloc(sizeof(Bytes) + (size_t)(length * 2 + 16) * 4, K_BYTES))->bytes;
    if (list->length) memcpy(larger, list->at, list->length * 4);
    list->at = larger;
    list->capacity = length * 2 + 16;
  }
  if (count != remove) memmove(list->at + where + count, list->at + where + remove, (list->length - where - remove) * 4);
  if (count) memcpy(list->at + where, words, count * 4);
  list->length = length;
}

static void re_add(ReList* list, u32 word) { re_splice(list, list->length, 0, &word, 1); }
static void re_add_all(ReList* list, const u32* words, u32 count) { re_splice(list, list->length, 0, words, count); }
static void re_range(ReList* list, u32 first, u32 last) { re_add(list, first); re_add(list, last); }

static int re_by_first(const void* a, const void* b) {
  const u32 x = *(const u32*)a, y = *(const u32*)b;
  return x < y ? -1 : x > y;
}

static void re_normalise(ReList* ranges) {
  if (ranges->length < 4) return;
  qsort(ranges->at, ranges->length / 2, 8, re_by_first);
  u32 out = 2;
  for (u32 i = 2; i < ranges->length; i += 2) {
    const u32 from = ranges->at[i], to = ranges->at[i + 1];
    if (from <= ranges->at[out - 1] + 1) { if (to > ranges->at[out - 1]) ranges->at[out - 1] = to; }
    else { ranges->at[out++] = from; ranges->at[out++] = to; }
  }
  ranges->length = out;
}

static ReList re_complement(ReList ranges) {
  ReList out = { 0 };
  u32 next = 0;
  for (u32 i = 0; i < ranges.length; i += 2) {
    if (ranges.at[i] > next) re_range(&out, next, ranges.at[i] - 1);
    next = ranges.at[i + 1] + 1;
  }
  if (next <= RE_LAST) re_range(&out, next, RE_LAST);
  return out;
}

static void re_unite(ReList* into, ReList more) {
  re_add_all(into, more.at, more.length);
  re_normalise(into);
}

static ReList re_intersect(ReList a, ReList b) {
  ReList out = re_complement(a);
  re_unite(&out, re_complement(b));
  return re_complement(out);
}

static bool re_contains(ReList ranges, u32 c) {
  u32 low = 0, high = ranges.length / 2;
  while (low < high) {
    const u32 middle = (low + high) / 2;
    if (c > ranges.at[middle * 2 + 1]) low = middle + 1;
    else if (c < ranges.at[middle * 2]) high = middle;
    else return true;
  }
  return false;
}

// What matches a character without regard to case has the same form as it: Canonicalize in ECMA-262.
static u32 re_fold(u32 c, bool unicode) {
  if (unicode) return u_foldCase(c, 0);
  const u32 upper = c > 0xffff ? c : u_toupper(c);
  if (upper == c || (c >= 0x80 && upper < 0x80)) return c;
  // A character which becomes several matches only itself.
  u16 units[4];
  int error = 0;
  return u_strToUpper(units, 4, (const u16*)&(u16){ c }, 1, "", &error) == 1 ? upper : c;
}

// The characters with another form, each before that form.
enum { RE_FORMS = 4096 };
static u32 re_forms[2][RE_FORMS], re_form_count[2];
static void re_list_forms(void) {
  for (int unicode = 0; unicode < 2; unicode++) {
    for (u32 c = 0; c < 0x20000 && re_form_count[unicode] < RE_FORMS; c++) {
      const u32 form = re_fold(c, unicode);
      if (form == c) continue;
      re_forms[unicode][re_form_count[unicode]++] = c;
      re_forms[unicode][re_form_count[unicode]++] = form;
    }
  }
}

// The set and every character which matches one of its members without regard to case.
static void re_close(ReList* ranges, bool unicode) {
  ReList more = { 0 };
  if (!unicode && (!ranges->length || ranges->at[ranges->length - 1] < 0x80)) {
    for (u32 c = 'a'; c <= 'z'; c++) {
      if (re_contains(*ranges, c)) re_range(&more, c - 32, c - 32);
      else if (re_contains(*ranges, c - 32)) re_range(&more, c, c);
    }
    if (more.length) re_unite(ranges, more);
    return;
  }
  static pthread_once_t once = PTHREAD_ONCE_INIT;
  pthread_once(&once, re_list_forms);
  // The form itself comes first, and then all that share it.
  for (int again = 0; again < 2; again++) {
    more.length = 0;
    for (u32 i = 0; i < re_form_count[unicode]; i += 2) {
      const u32 c = re_forms[unicode][i], form = re_forms[unicode][i + 1];
      if (re_contains(*ranges, c)) re_range(&more, form, form);
      else if (re_contains(*ranges, form)) re_range(&more, c, c);
    }
    if (more.length) re_unite(ranges, more);
  }
}

// Properties

enum { ICU_ID_CONTINUE = 15, ICU_ID_START, ICU_SCRIPT = 0x100a, ICU_CATEGORIES = 0x2000 };
#define BIT(n) (1ull << (n))
// Those of ICU's first 64 properties that patterns cannot name.
#define ICU_OTHERS (BIT(9) | BIT(12) | BIT(14) | BIT(34) | 0x1full << 37 | 0x1full << 44 | BIT(63))

// ICU also accepts names in other cases or with other separators, which are errors in a pattern.
static bool re_is_name(const char* name, int property, i32 value) {
  for (int choice = 0; choice < 5; choice++) {
    const char* other = property < ICU_SCRIPT ? u_getPropertyName(property, choice) : u_getPropertyValueName(property, value, choice);
    if (other && !strcmp(name, other)) return true;
  }
  return false;
}

static bool re_property(const char* name, ReList* ranges) {
  if (!strcmp(name, "Any")) { re_range(ranges, 0, RE_LAST); return true; }
  if (!strcmp(name, "ASCII")) { re_range(ranges, 0, 0x7f); return true; }
  const bool extended = !strncmp(name, "Script_Extensions=", 18) || !strncmp(name, "scx=", 4);
  const bool script = extended || !strncmp(name, "Script=", 7) || !strncmp(name, "sc=", 3);
  const char* after = strchr(name, '=');
  if (after && !script && strncmp(name, "General_Category=", 17) && strncmp(name, "gc=", 3)) return false;
  int property = script ? ICU_SCRIPT : ICU_CATEGORIES;
  i32 value = !strcmp(name, "Assigned") ? ~1 : u_getPropertyValueEnum(property, after ? after + 1 : name);
  if (value == -1 && !after) {
    property = u_getPropertyEnum(name);
    if (property < 0 || property > 64 || (property < 64 && ICU_OTHERS >> property & 1)) return false;
  }
  if (value != ~1 && !re_is_name(after ? after + 1 : name, property, value)) return false;
  bool in = false;
  for (u32 c = 0; c <= RE_LAST + 1; c++) {
    int error = 0;
    const bool has = c > RE_LAST ? false : property == ICU_CATEGORIES ? value >> u_charType(c) & 1 : property < ICU_SCRIPT ? u_hasBinaryProperty(c, property)
      : extended ? uscript_hasScript(c, value) : uscript_getScript(c, &error) == value;
    if (has != in) re_add(ranges, has ? c : c - 1);
    in = has;
    // Characters differ in the first four planes, at the start of the fifteenth, and in each plane's last two.
    if (c >= 0x40000 && (c & 0xffff) == (c >> 16 == 14 ? 0x1000 : 0)) c = (c | 0xffff) - 2;
  }
  return true;
}

// Reading

static i32 re_peek(const RePattern* p, u32 ahead) { return p->at + ahead < p->source.length ? (i32)p->source.at[p->at + ahead] : -1; }
static u32 re_take(RePattern* p) { return p->source.at[p->at++]; }
static bool re_eat(RePattern* p, char c) { return re_peek(p, 0) == c ? (p->at++, true) : false; }
static bool re_starts(RePattern* p, const char* text) {
  u32 i = 0;
  for (; text[i]; i++) if (re_peek(p, i) != text[i]) return false;
  p->at += i;
  return true;
}

static bool re_digit(i32 c) { return c >= '0' && c <= '9'; }
static bool re_letter(i32 c) { return (c | 32) >= 'a' && (c | 32) <= 'z'; }
static bool re_among(const char* text, i32 c) { return c > 0 && c < 128 && strchr(text, c); }

static i32 re_hex_value(i32 c) { return re_digit(c) ? c - '0' : (c | 32) >= 'a' && (c | 32) <= 'f' ? (c | 32) - 'a' + 10 : -1; }

static i32 re_hex(RePattern* p, u32 count) {
  i32 value = 0;
  for (u32 i = 0; i < count; i++) {
    const i32 digit = re_hex_value(re_peek(p, i));
    if (digit < 0) return -1;
    value = value * 16 + digit;
  }
  p->at += count;
  return value;
}

// What follows `\u`, or -1. `wide` also reads a pair of escapes and braces.
static i32 re_unicode_escape(RePattern* p, bool wide) {
  if (wide && re_eat(p, '{')) {
    u32 value = 0, count = 0;
    for (; re_hex_value(re_peek(p, 0)) >= 0; p->at++, count++) {
      value = value * 16 + re_hex_value(re_peek(p, 0));
      if (value > RE_LAST) value = RE_LAST + 1;
    }
    if (!count || !re_eat(p, '}') || value > RE_LAST) re_fail("Invalid Unicode escape");
    return value;
  }
  const i32 unit = re_hex(p, 4);
  if (unit >= 0 && wide && unit >= 0xd800 && unit < 0xdc00 && re_peek(p, 0) == '\\' && re_peek(p, 1) == 'u') {
    const u32 back = p->at;
    p->at += 2;
    const i32 low = re_hex(p, 4);
    if (low >= 0xdc00 && low < 0xe000) return 0x10000 + ((unit - 0xd800) << 10) + low - 0xdc00;
    p->at = back;
  }
  return unit;
}

// A group's name and the `>` after it, as UTF-16.
static ReList re_group_name(RePattern* p) {
  ReList name = { 0 };
  for (;;) {
    i32 c = re_peek(p, 0);
    p->at++;
    if (c == '>' && name.length) return name;
    if (c == '\\') {
      if (!re_eat(p, 'u')) re_fail("Invalid capture group name");
      c = re_unicode_escape(p, true);
    } else if (c >= 0xd800 && c < 0xdc00 && re_peek(p, 0) >= 0xdc00 && re_peek(p, 0) < 0xe000) c = 0x10000 + ((c - 0xd800) << 10) + re_take(p) - 0xdc00;
    bool fine = c >= 0 && (c == '$' || c == '_' || (c < 128 && (re_letter(c) || (name.length && re_digit(c)))));
    if (!fine && c >= 128) fine = u_hasBinaryProperty(c, name.length ? ICU_ID_CONTINUE : ICU_ID_START) || (name.length && (c == 0x200c || c == 0x200d));
    if (!fine) re_fail("Invalid capture group name");
    if (c > 0xffff) { re_add(&name, 0xd7c0 + (c >> 10)); re_add(&name, 0xdc00 | (c & 0x3ff)); }
    else re_add(&name, c);
  }
}

// The index in `names` of the first group at or after `from` with this name, or -1.
static i32 re_find_name(const RePattern* p, ReList name, u32 from) {
  for (u32 at = from; at < p->names.length; at += 2 + p->names.at[at + 1]) {
    if (p->names.at[at + 1] == name.length && !memcmp(p->names.at + at + 2, name.at, name.length * 4)) return at;
  }
  return -1;
}

// A character escape, after the backslash.
static u32 re_character_escape(RePattern* p, bool in_class) {
  const i32 c = re_peek(p, 0);
  if (c < 0) re_fail("\\ at end of pattern");
  p->at++;
  switch (c) {
    case 't': return 9;
    case 'n': return 10;
    case 'v': return 11;
    case 'f': return 12;
    case 'r': return 13;
    case 'c': {
      const i32 letter = re_peek(p, 0);
      if (re_letter(letter) || (!p->unicode && in_class && (re_digit(letter) || letter == '_'))) { p->at++; return letter % 32; }
      if (p->unicode) re_fail("Invalid control escape");
      // The backslash stands for itself, and the `c` is read again.
      p->at--;
      return '\\';
    }
    case 'x': case 'u': {
      const i32 value = c == 'x' ? re_hex(p, 2) : re_unicode_escape(p, p->unicode);
      if (value >= 0) return value;
      if (p->unicode) re_fail("Invalid escape");
      return c;
    }
  }
  if (c == '0' && !re_digit(re_peek(p, 0))) return 0;
  if (p->unicode) {
    if (re_among("^$\\.*+?()[]{}|/", c) || (in_class && c == '-')) return c;
    re_fail("Invalid escape");
  }
  if (c >= '0' && c <= '7') {
    u32 value = c - '0';
    if (re_peek(p, 0) >= '0' && re_peek(p, 0) <= '7') value = value * 8 + re_take(p) - '0';
    if (value < 32 && re_peek(p, 0) >= '0' && re_peek(p, 0) <= '7') value = value * 8 + re_take(p) - '0';
    return value;
  }
  if (c == 'k' && p->named) re_fail("Invalid named reference");
  return c;
}

static const u32 re_digits[] = { '0', '9' };
static const u32 re_word_characters[] = { '0', '9', 'A', 'Z', '_', '_', 'a', 'z' };
static const u32 re_spaces[] = { 9, 13, 32, 32, 160, 160, 0x1680, 0x1680, 0x2000, 0x200a, 0x2028, 0x2029, 0x202f, 0x202f, 0x205f, 0x205f, 0x3000, 0x3000, 0xfeff, 0xfeff };
static const u32 re_newlines[] = { 10, 10, 13, 13, 0x2028, 0x2029 };

// `\d`, `\p{…}` and the like, after the backslash, as a set which is already closed over case.
static bool re_class_escape(RePattern* p, ReList* ranges) {
  const i32 c = re_peek(p, 0), lower = c | 32;
  ReList found = { 0 };
  if (c >= 0 && lower == 'd') re_add_all(&found, re_digits, 2);
  else if (c >= 0 && lower == 's') re_add_all(&found, re_spaces, sizeof re_spaces / 4);
  else if (c >= 0 && lower == 'w') {
    re_add_all(&found, re_word_characters, 8);
    if (p->ignore_case && p->unicode) re_close(&found, true);
  } else if (c >= 0 && lower == 'p' && p->unicode) {
    p->at++;
    char name[64];
    u32 length = 0;
    if (!re_eat(p, '{')) re_fail("Invalid property name");
    while (re_peek(p, 0) >= 0 && re_peek(p, 0) != '}') {
      const u32 unit = re_take(p);
      if (unit > 126 || length >= sizeof name - 1) re_fail("Invalid property name");
      name[length++] = unit;
    }
    name[length] = 0;
    if (!re_eat(p, '}') || !re_property(name, &found)) re_fail("Invalid property name");
    if (p->sets && p->ignore_case) re_close(&found, true);
    p->at--;
  } else return false;
  p->at++;
  *ranges = c != lower ? re_complement(found) : found;
  return true;
}

static void re_leaf(const RePattern* p, ReList* ranges) { if (p->sets && p->ignore_case) re_close(ranges, true); }

// Classes

// One end of a range, or -1 with a whole set in `set`.
static i32 re_class_atom(RePattern* p, ReList* set) {
  const u32 c = re_take(p);
  if (c != '\\') return c;
  if (re_class_escape(p, set)) return -1;
  if (re_eat(p, 'b')) return 8;
  if (!p->unicode && re_peek(p, 0) == 'k') { p->at++; return 'k'; }
  return re_character_escape(p, true);
}

static ReList re_class_ranges(RePattern* p) {
  const bool negate = re_eat(p, '^');
  ReList ranges = { 0 };
  for (;;) {
    if (re_peek(p, 0) < 0) re_fail("Unterminated character class");
    if (re_eat(p, ']')) break;
    ReList a = { 0 }, b = { 0 };
    const i32 first = re_class_atom(p, &a);
    if (first >= 0) re_range(&a, first, first);
    if (re_peek(p, 0) == '-' && re_peek(p, 1) != ']' && re_peek(p, 1) >= 0) {
      p->at++;
      const i32 second = re_class_atom(p, &b);
      if (first >= 0 && second >= 0) {
        if (first > second) re_fail("Range out of order in character class");
        re_range(&ranges, first, second);
        continue;
      }
      if (p->unicode) re_fail("Invalid character class");
      if (second >= 0) re_range(&b, second, second);
      re_range(&ranges, '-', '-');
      re_add_all(&ranges, b.at, b.length);
    }
    re_add_all(&ranges, a.at, a.length);
  }
  re_normalise(&ranges);
  if (p->ignore_case) re_close(&ranges, p->unicode);
  return negate ? re_complement(ranges) : ranges;
}

static bool re_has_string(const ReList* strings, const u32* string) {
  for (u32 at = 0; at < strings->length; at += 1 + strings->at[at]) {
    if (strings->at[at] == string[0] && !memcmp(strings->at + at + 1, string + 1, string[0] * 4)) return true;
  }
  return false;
}

static u32 re_set_character(RePattern* p) {
  const u32 c = re_take(p);
  if (c == '\\') {
    if (re_eat(p, 'b')) return 8;
    if (re_among("&-!#%,:;<=>@`~", re_peek(p, 0))) return re_take(p);
    return re_character_escape(p, true);
  }
  if (re_among("()[]{}/-|", c) || (re_among("&!#$%*+,.:;<=>?@^`~", c) && re_peek(p, 0) == (i32)c)) re_fail("Invalid character in class");
  return c;
}

// Adds a string of `\q{…}`, which is given as its length and characters.
static void re_string(RePattern* p, ReSet* set, ReList* string) {
  if (p->ignore_case) for (u32 i = 1; i < string->length; i++) string->at[i] = re_fold(string->at[i], true);
  if (string->at[0] == 1) re_range(&set->ranges, string->at[1], string->at[1]);
  else if (!re_has_string(&set->strings, string->at)) re_add_all(&set->strings, string->at, string->length);
}

// One character, or -1 with a nested class or an escape for a set or for strings in `set`.
static i32 re_operand(RePattern* p, ReSet* set) {
  if (re_eat(p, '[')) { *set = re_class_set(p); return -1; }
  if (re_peek(p, 0) == '\\') {
    p->at++;
    if (re_class_escape(p, &set->ranges)) return -1;
    if (re_eat(p, 'q')) {
      if (!re_eat(p, '{')) re_fail("Invalid escape");
      ReList string = { 0 };
      re_add(&string, 0);
      for (;;) {
        if (re_peek(p, 0) < 0) re_fail("Unterminated class string");
        const bool end = re_eat(p, '}');
        if (end || re_eat(p, '|')) {
          re_string(p, set, &string);
          if (end) break;
          string.length = 1;
          string.at[0] = 0;
        } else {
          re_add(&string, re_set_character(p));
          string.at[0]++;
        }
      }
      re_normalise(&set->ranges);
      re_leaf(p, &set->ranges);
      return -1;
    }
    p->at--;
  }
  return re_set_character(p);
}

static void re_single(const RePattern* p, ReSet* set, u32 c) {
  re_range(&set->ranges, c, c);
  re_leaf(p, &set->ranges);
}

// A class with the `v` flag, after its `[`.
static ReSet re_class_set(RePattern* p) {
  js_enter();
  const bool negate = re_eat(p, '^');
  ReSet result = { 0 };
  i32 operator = 0;
  for (bool first = true;; first = false) {
    if (re_peek(p, 0) < 0) re_fail("Unterminated character class");
    if (re_eat(p, ']')) break;
    if (!first && (re_starts(p, "&&") || re_starts(p, "--"))) {
      const i32 c = p->source.at[p->at - 1];
      if (operator && operator != c) re_fail("Invalid set operation");
      if (c == '&' && re_peek(p, 0) == '&') re_fail("Invalid set operation");
      operator = c;
      if (re_peek(p, 0) == ']' || re_peek(p, 0) < 0) re_fail("Invalid set operation");
      ReSet next = { 0 };
      const i32 one = re_operand(p, &next);
      if (one >= 0) re_single(p, &next, one);
      result.ranges = re_intersect(result.ranges, c == '&' ? next.ranges : re_complement(next.ranges));
      ReList kept = { 0 };
      for (u32 at = 0; at < result.strings.length; at += 1 + result.strings.at[at]) {
        if (re_has_string(&next.strings, result.strings.at + at) == (c == '&')) re_add_all(&kept, result.strings.at + at, 1 + result.strings.at[at]);
      }
      result.strings = kept;
      continue;
    }
    if (operator > 0) re_fail("Invalid set operation");
    ReSet set = { 0 };
    const i32 one = re_operand(p, &set);
    if (one >= 0 && re_peek(p, 0) == '-' && re_peek(p, 1) != '-') {
      p->at++;
      if (re_peek(p, 0) < 0 || re_peek(p, 0) == ']' || re_peek(p, 0) == '[') re_fail("Invalid character class range");
      ReSet other = { 0 };
      const i32 last = re_operand(p, &other);
      if (last < 0 || one > last) re_fail("Invalid character class range");
      re_range(&set.ranges, one, last);
      re_leaf(p, &set.ranges);
      operator = -1;
    } else if (one >= 0) re_single(p, &set, one);
    // After one operand, `&&` and `--` may follow. After more, only more may.
    if (!first) operator = -1;
    re_unite(&result.ranges, set.ranges);
    for (u32 at = 0; at < set.strings.length; at += 1 + set.strings.at[at]) {
      if (!re_has_string(&result.strings, set.strings.at + at)) re_add_all(&result.strings, set.strings.at + at, 1 + set.strings.at[at]);
    }
  }
  if (negate) {
    if (result.strings.length) re_fail("Negated class may contain strings");
    result.ranges = re_complement(result.ranges);
  }
  return result;
}

// Code

static void re_emit(RePattern* p, u32 word) { re_add(&p->code, word); }
static void re_emit2(RePattern* p, u32 word, u32 operand) { re_add(&p->code, word); re_add(&p->code, operand); }

static void re_emit_set(RePattern* p, ReList ranges, u32 back) {
  if (ranges.length == 2 && ranges.at[0] == ranges.at[1]) re_emit2(p, RE_CHAR | back, ranges.at[0]);
  else {
    re_emit2(p, RE_SET | back, ranges.length / 2);
    re_add_all(&p->code, ranges.at, ranges.length);
  }
}

static void re_emit_character(RePattern* p, u32 c, u32 back) {
  ReList ranges = { 0 };
  re_range(&ranges, c, c);
  if (p->ignore_case) re_close(&ranges, p->unicode);
  re_emit_set(p, ranges, back);
}

// Points each jump of a chain, linked through their operands, at the end.
static void re_patch(RePattern* p, u32 jumps) {
  while (jumps) {
    const u32 next = p->code.at[jumps + 1];
    p->code.at[jumps + 1] = p->code.length - jumps;
    jumps = next;
  }
}

static void re_emit_class(RePattern* p, ReSet set, u32 back) {
  if (!set.strings.length) { re_emit_set(p, set.ranges, back); return; }
  // The longest string which fits is tried first, then the single characters, and the empty one last.
  u32 longest = 0;
  bool empty = false;
  for (u32 at = 0; at < set.strings.length; at += 1 + set.strings.at[at]) {
    if (set.strings.at[at] > longest) longest = set.strings.at[at];
    empty |= !set.strings.at[at];
  }
  u32 jumps = 0, left = set.strings.length;
  for (u32 size = longest;; size--) {
    for (u32 at = 0; size && at < set.strings.length; at += 1 + set.strings.at[at]) {
      if (set.strings.at[at] != size) continue;
      left -= 1 + size;
      const u32 start = p->code.length;
      const bool last = !left && !set.ranges.length;
      if (!last) re_emit2(p, RE_SPLIT, 0);
      for (u32 j = 0; j < size; j++) re_emit_character(p, set.strings.at[at + 1 + (back ? size - 1 - j : j)], back);
      if (!last) {
        re_emit2(p, RE_JMP, jumps);
        jumps = p->code.length - 2;
        p->code.at[start + 1] = p->code.length - start;
      }
    }
    if (size == 1 || (!size && !longest)) break;
  }
  if (set.ranges.length) {
    const u32 start = p->code.length;
    if (empty) re_emit2(p, RE_SPLIT, 0);
    re_emit_set(p, set.ranges, back);
    if (empty) {
      re_emit2(p, RE_JMP, jumps);
      jumps = p->code.length - 2;
      p->code.at[start + 1] = p->code.length - start;
    }
  }
  re_patch(p, jumps);
}

static void re_alternative(RePattern* p, u32 back) {
  const u32 start = p->code.length;
  while (re_peek(p, 0) >= 0 && re_peek(p, 0) != '|' && re_peek(p, 0) != ')') {
    const u32 from = p->code.length;
    re_term(p, back);
    // Backwards, the last term is matched first.
    if (back && from != start) {
      ReList term = { 0 };
      re_add_all(&term, p->code.at + from, p->code.length - from);
      p->code.length = from;
      re_splice(&p->code, start, 0, term.at, term.length);
    }
  }
}

static void re_disjunction(RePattern* p, u32 back) {
  js_enter();
  u32 start = p->code.length, jumps = 0;
  const u64 before = p->taken;
  u64 after = before;
  for (;;) {
    p->taken = before;
    re_alternative(p, back);
    after |= p->taken;
    if (!re_eat(p, '|')) break;
    re_splice(&p->code, start, 0, (const u32[]){ RE_SPLIT, 0 }, 2);
    re_emit2(p, RE_JMP, jumps);
    jumps = p->code.length - 2;
    p->code.at[start + 1] = p->code.length - start;
    start = p->code.length;
  }
  p->taken = after;
  re_patch(p, jumps);
}

static i32 re_decimal(RePattern* p) {
  i64 value = -1;
  while (re_digit(re_peek(p, 0))) {
    value = (value < 0 ? 0 : value) * 10 + re_take(p) - '0';
    if (value > 0x7fffffff) value = 0x7fffffff;
  }
  return value;
}

// The counts of `{…}` if that is what is here.
static bool re_braces(RePattern* p, u32* min, u32* max) {
  const u32 from = p->at;
  if (!re_eat(p, '{')) return false;
  const i32 first = re_decimal(p);
  *min = *max = first;
  if (first >= 0 && re_eat(p, ',')) {
    const i32 second = re_decimal(p);
    *max = second < 0 ? 0xffffffffu : (u32)second;
  }
  if (first < 0 || !re_eat(p, '}')) { p->at = from; return false; }
  return true;
}

static void re_group_body(RePattern* p, u32 back) {
  re_disjunction(p, back);
  if (!re_eat(p, ')')) re_fail("Unterminated group");
}

static void re_look(RePattern* p, bool behind, bool negate) {
  const u32 start = p->code.length;
  re_emit2(p, RE_LOOK | (negate ? RE_NEGATE : 0), 0);
  re_group_body(p, behind ? RE_BACK : 0);
  re_emit(p, RE_MATCH);
  p->code.at[start + 1] = p->code.length - start;
}

static void re_capture(RePattern* p, u32 back) {
  const u32 index = p->groups++;
  re_emit2(p, RE_SAVE, index * 2 + (back ? 1 : 0));
  re_group_body(p, back);
  re_emit2(p, RE_SAVE, index * 2 + (back ? 0 : 1));
}

static void re_modifiers(RePattern* p, u32 back) {
  const bool before[] = { p->ignore_case, p->multiline, p->dot_all };
  bool on = true;
  u32 seen = 0;
  for (;;) {
    if (re_eat(p, ':')) break;
    if (on && re_eat(p, '-')) { on = false; continue; }
    const i32 flag = re_peek(p, 0);
    const u32 bit = flag == 'i' ? 1 : flag == 'm' ? 2 : flag == 's' ? 4 : 0;
    if (!bit || seen & bit) re_fail("Invalid group");
    p->at++;
    seen |= bit;
    if (flag == 'i') p->ignore_case = on;
    else if (flag == 'm') p->multiline = on;
    else p->dot_all = on;
  }
  if (!on && !seen) re_fail("Invalid group");
  re_group_body(p, back);
  p->ignore_case = before[0]; p->multiline = before[1]; p->dot_all = before[2];
}

static void re_backreference_to(RePattern* p, ReList groups, u32 back) {
  re_emit2(p, RE_BACKREF | back | (p->ignore_case ? RE_ICASE : 0), groups.length);
  re_add_all(&p->code, groups.at, groups.length);
}

static void re_repeat(RePattern* p, u32 start, u32 min, u32 max, u32 lazy, u32 first_group) {
  const u32 length = p->code.length - start, op = p->code.at[start] & 0xff;
  // One character or set needs no state for each turn.
  if ((op == RE_CHAR && length == 2) || (op == RE_SET && length == 2 + p->code.at[start + 1] * 2)) {
    re_splice(&p->code, start, 0, (const u32[]){ RE_RUN | lazy, min, max }, 3);
    return;
  }
  const u32 counter = p->registers++, mark = p->registers++;
  ReList body = { 0 };
  re_add_all(&body, p->code.at + start, length);
  p->code.length = start;
  re_emit2(p, RE_ZERO, counter);
  const u32 loop = p->code.length;
  re_add_all(&p->code, (const u32[]){ RE_LOOP | lazy, counter, min, max, 0, RE_MARK, mark }, 7);
  if (p->groups > first_group) re_add_all(&p->code, (const u32[]){ RE_RESET, first_group * 2, (p->groups - first_group) * 2 }, 3);
  re_add_all(&p->code, body.at, body.length);
  re_add_all(&p->code, (const u32[]){ RE_CHECK, mark, counter, min, RE_INC, counter }, 6);
  re_emit2(p, RE_JMP, loop - p->code.length);
  p->code.at[loop + 4] = p->code.length - loop;
}

static void re_term(RePattern* p, u32 back) {
  const u32 start = p->code.length, first_group = p->groups, c = re_take(p);
  bool quantifiable = true;
  switch (c) {
    case '^': re_emit(p, RE_BOL | (p->multiline ? RE_LINES : 0)); quantifiable = false; break;
    case '$': re_emit(p, RE_EOL | (p->multiline ? RE_LINES : 0)); quantifiable = false; break;
    case '.': {
      ReList ranges = { 0 };
      if (p->dot_all) re_range(&ranges, 0, RE_LAST);
      else { re_add_all(&ranges, re_newlines, 6); ranges = re_complement(ranges); }
      re_emit_set(p, ranges, back);
      break;
    }
    case '[':
      if (p->sets) re_emit_class(p, re_class_set(p), back);
      else re_emit_set(p, re_class_ranges(p), back);
      break;
    case '(':
      if (!re_eat(p, '?')) re_capture(p, back);
      else if (re_eat(p, ':')) re_group_body(p, back);
      else if (re_eat(p, '=')) { re_look(p, false, false); quantifiable = !p->unicode; }
      else if (re_eat(p, '!')) { re_look(p, false, true); quantifiable = !p->unicode; }
      else if (re_starts(p, "<=")) { re_look(p, true, false); quantifiable = false; }
      else if (re_starts(p, "<!")) { re_look(p, true, true); quantifiable = false; }
      else if (re_eat(p, '<')) {
        const i32 named = re_find_name(p, re_group_name(p), 0);
        // Names are told apart by the first group which has each.
        u32 number = 0;
        for (u32 at = 0; (i32)at < named; at += 2 + p->names.at[at + 1]) number++;
        if (number < 64) {
          if (p->taken >> number & 1) re_fail("Duplicate capture group name");
          p->taken |= 1ull << number;
        }
        re_capture(p, back);
      } else re_modifiers(p, back);
      break;
    case '*': case '+': case '?': re_fail("Nothing to repeat");
    case '{': {
      u32 min, max;
      p->at--;
      if (p->unicode || re_braces(p, &min, &max)) re_fail("Nothing to repeat");
      p->at++;
      re_emit_character(p, c, back);
      break;
    }
    case ']': case '}':
      if (p->unicode) re_fail("Lone quantifier brackets");
      re_emit_character(p, c, back);
      break;
    case '\\':
      if (re_peek(p, 0) == 'b' || re_peek(p, 0) == 'B') {
        re_emit(p, (re_take(p) == 'b' ? RE_WORD : RE_NOT_WORD) | (p->ignore_case && p->unicode ? RE_WIDE_WORD : 0));
        quantifiable = false;
      } else if (re_peek(p, 0) >= '1' && re_peek(p, 0) <= '9') {
        const u32 from = p->at, wanted = re_decimal(p);
        if (wanted < p->total) {
          ReList groups = { 0 };
          re_add(&groups, wanted);
          re_backreference_to(p, groups, back);
        } else {
          if (p->unicode) re_fail("Invalid escape");
          p->at = from;
          if (re_peek(p, 0) >= '8') re_emit_character(p, re_take(p), back);
          else re_emit_character(p, re_character_escape(p, false), back);
        }
      } else if (re_peek(p, 0) == 'k' && (p->unicode || p->named)) {
        p->at++;
        if (!re_eat(p, '<')) re_fail("Invalid named reference");
        const ReList name = re_group_name(p);
        ReList groups = { 0 };
        for (i32 at = re_find_name(p, name, 0); at >= 0; at = re_find_name(p, name, at + 2 + p->names.at[at + 1])) re_add(&groups, p->names.at[at]);
        if (!groups.length) re_fail("Invalid named capture referenced");
        re_backreference_to(p, groups, back);
      } else {
        ReList ranges = { 0 };
        if (!re_class_escape(p, &ranges)) re_emit_character(p, re_character_escape(p, false), back);
        else {
          if (p->ignore_case) re_close(&ranges, p->unicode);
          re_emit_set(p, ranges, back);
        }
      }
      break;
    default: re_emit_character(p, c, back);
  }

  u32 min = 0, max = 0xffffffffu;
  if (re_eat(p, '*')) { /* any number */ }
  else if (re_eat(p, '+')) min = 1;
  else if (re_eat(p, '?')) max = 1;
  else if (re_braces(p, &min, &max)) {
    if (min > max) re_fail("Numbers out of order in {} quantifier");
  } else {
    if (p->unicode && re_peek(p, 0) == '{') re_fail("Incomplete quantifier");
    return;
  }
  if (!quantifiable) re_fail("Nothing to repeat");
  re_repeat(p, start, min, max, re_eat(p, '?') ? RE_LAZY : 0, first_group);
}

static Bytes* re_compile(const Str* pattern, const Str* flags) {
  u32 bits = 0;
  for (u32 i = 0; i < flags->cell.length; i++) {
    const u32 c = str_at(flags, i);
    const char* found = c && c < 128 ? strchr("dgimsuvy", c) : NULL;
    if (!found || bits >> (found - "dgimsuvy") & 1) re_fail("Invalid flags");
    bits |= 1 << (found - "dgimsuvy");
  }
  if ((bits & (RE_UNICODE | RE_UNICODE_SETS)) == (RE_UNICODE | RE_UNICODE_SETS)) re_fail("Invalid flags");
  RePattern p = { .groups = 1, .total = 1, .unicode = bits & (RE_UNICODE | RE_UNICODE_SETS), .sets = bits & RE_UNICODE_SETS,
    .ignore_case = bits & RE_IGNORE_CASE, .multiline = bits & RE_MULTILINE, .dot_all = bits & RE_DOT_ALL };
  for (u32 at = 0; at < pattern->cell.length;) re_add(&p.source, p.unicode ? str_point(pattern, &at) : str_at(pattern, at++));

  // A first pass over the groups, as references may come before what they name.
  for (u32 i = 0, in_class = 0; i < p.source.length; i++) {
    const u32 c = p.source.at[i];
    if (c == '\\') i++;
    else if (c == '[') in_class = p.sets ? in_class + 1 : 1;
    else if (c == ']') in_class = in_class ? in_class - 1 : 0;
    else if (c == '(' && !in_class) {
      p.at = i + 1;
      if (re_peek(&p, 0) != '?') p.total++;
      else if (re_peek(&p, 1) == '<' && re_peek(&p, 2) != '=' && re_peek(&p, 2) != '!') {
        p.at = i + 3;
        const ReList name = re_group_name(&p);
        re_add(&p.names, p.total++);
        re_add(&p.names, name.length);
        re_add_all(&p.names, name.at, name.length);
        p.named = true;
      }
    }
  }
  p.at = 0;

  re_emit2(&p, RE_SAVE, 0);
  re_disjunction(&p, 0);
  if (p.at < p.source.length) re_fail("Unmatched ')'");
  re_emit2(&p, RE_SAVE, 1);
  re_emit(&p, RE_MATCH);

  u32 count = 0;
  for (u32 at = 0; at < p.names.length; at += 2 + p.names.at[at + 1]) count++;
  ReList out = { 0 };
  re_add_all(&out, (const u32[]){ bits, p.groups, p.registers, 5 + p.names.length, count }, 5);
  re_add_all(&out, p.names.at, p.names.length);
  re_add_all(&out, p.code.at, p.code.length);
  Bytes* program = gc_alloc(sizeof(Bytes) + (size_t)out.length * 4, K_BYTES);
  program->cell.length = out.length * 4;
  memcpy(program->bytes, out.at, out.length * 4);
  return program;
}
