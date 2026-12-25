// Strings.
#define EMPTY_STRING TEXT_OF(EMPTY)

static Str* str_alloc(u32 length, bool wide) {
  if (length > 0x1fffffff) js_error(PROTO_RANGE_ERROR, "Invalid string length");
  Str* s = gc_alloc(offsetof(Str, chars) + ((size_t)length << wide), K_STRING);
  s->cell.length = length;
  s->cell.flags = wide;
  return s;
}

static Str* str_replace(u32 length, bool wide, const void* old) {
  if (length > 0x1fffffff) js_error(PROTO_RANGE_ERROR, "Invalid string length");
  Str* s = gc_replace(offsetof(Str, chars) + ((size_t)length << wide), K_STRING, old);
  s->cell.length = length;
  s->cell.flags = wide;
  return s;
}

static Str* str_latin(const char* text, size_t length) {
  Str* s = str_alloc(length, false);
  memcpy(s->chars, text, length);
  return s;
}

// Reads one code point. An invalid sequence gives U+FFFD for its longest valid start.
static u32 utf8_next(const u8* text, size_t length, size_t* at) {
  const u8 first = text[(*at)++];
  if (first < 0x80) return first;
  if (first < 0xc2 || first > 0xf4) return 0xfffd;
  const u32 more = first < 0xe0 ? 1 : first < 0xf0 ? 2 : 3;
  u32 c = first & (0x3f >> more);
  for (u32 i = 0; i < more; i++) {
    const u8 low = i ? 0x80 : first == 0xe0 ? 0xa0 : first == 0xf0 ? 0x90 : 0x80;
    const u8 high = i ? 0xbf : first == 0xed ? 0x9f : first == 0xf4 ? 0x8f : 0xbf;
    if (*at >= length || text[*at] < low || text[*at] > high) return 0xfffd;
    c = c << 6 | (text[(*at)++] & 0x3f);
  }
  return c;
}

// How much of the start of a text is ASCII.
static size_t ascii_length(const u8* text, size_t length) {
  size_t at = 0;
  for (u64 word; at + 8 <= length; at += 8) {
    memcpy(&word, text + at, 8);
    if (word & 0x8080808080808080) break;
  }
  while (at < length && text[at] < 0x80) at++;
  return at;
}

static void widen(u16* to, const u8* from, size_t length) {
  typedef u8 Narrow __attribute__((vector_size(8), aligned(1), may_alias));
  typedef u16 Wide __attribute__((vector_size(16), aligned(2), may_alias));
  size_t at = 0;
  for (; at + 8 <= length; at += 8) *(Wide*)(to + at) = __builtin_convertvector(*(const Narrow*)(from + at), Wide);
  for (; at < length; at++) to[at] = from[at];
}

static Str* str_utf8(const u8* text, size_t length) {
  const size_t plain = ascii_length(text, length);
  if (plain == length) return str_latin((const char*)text, length);
  size_t units = plain;
  u32 largest = 0;
  for (size_t at = plain; at < length;) {
    const u32 c = utf8_next(text, length, &at);
    if (c > largest) largest = c;
    const size_t run = ascii_length(text + at, length - at);
    units += (c > 0xffff ? 2 : 1) + run;
    at += run;
  }
  Str* s = str_alloc(units, largest > 0xff);
  u16* wide = (u16*)s->chars;
  size_t to = 0;
  for (size_t at = 0; at < length;) {
    const size_t run = ascii_length(text + at, length - at);
    if (largest <= 0xff) memcpy(s->chars + to, text + at, run);
    else widen(wide + to, text + at, run);
    to += run;
    if ((at += run) == length) break;
    const u32 c = utf8_next(text, length, &at);
    if (largest <= 0xff) s->chars[to++] = c;
    else if (c <= 0xffff) wide[to++] = c;
    else { wide[to++] = 0xd7c0 + (c >> 10); wide[to++] = 0xdc00 | (c & 0x3ff); }
  }
  return s;
}

// The code point at an index, moving the index past it. Half a pair stands for itself.
static u32 str_point(const Str* s, u32* at) {
  const u32 unit = str_at(s, (*at)++);
  if ((unit & 0xfc00) != 0xd800 || *at >= s->cell.length) return unit;
  const u32 low = str_at(s, *at);
  if ((low & 0xfc00) != 0xdc00) return unit;
  (*at)++;
  return 0x10000 + ((unit & 0x3ff) << 10) + (low & 0x3ff);
}

// Writes UTF-8 and returns its length. With a null `out` it only measures.
static size_t str_to_utf8(const Str* s, u8* out) {
  size_t size = s->cell.flags & STR_WIDE ? 0 : ascii_length(str_chars(s), s->cell.length);
  if (out) memcpy(out, str_chars(s), size);
  for (u32 at = size; at < s->cell.length;) {
    u32 c = str_point(s, &at);
    if ((c & 0xfffff800) == 0xd800) c = 0xfffd;
    const u32 more = c < 0x80 ? 0 : c < 0x800 ? 1 : c < 0x10000 ? 2 : 3;
    if (out) {
      static const u8 marks[] = { 0, 0xc0, 0xe0, 0xf0 };
      for (u32 i = more; i; i--, c >>= 6) out[size + i] = 0x80 | (c & 0x3f);
      out[size] = marks[more] | c;
    }
    size += more + 1;
  }
  return size;
}

// Single characters come up often enough to keep the first ones.
static Str* str_char(u32 unit) {
  Str* s = str_alloc(1, unit > 0xff);
  if (unit > 0xff) ((u16*)s->chars)[0] = unit;
  else s->chars[0] = unit;
  return s;
}

static u32 str_hash(Str* s) {
  if (s->hash) return s->hash;
  u32 hash = 2166136261u;
  const u32 length = s->cell.length;
  for (u32 i = 0; i < length; i++) hash = (hash ^ str_at(s, i)) * 16777619u;
  hash ^= hash >> 15;
  return s->hash = hash ? hash : 1;
}

static bool units_equal(const Str* a, u32 from, const Str* b) {
  const u32 length = b->cell.length;
  const u8 *x = str_chars(a), *y = str_chars(b);
  const bool wide = a->cell.flags & STR_WIDE;
  if (wide == (b->cell.flags & STR_WIDE)) return !memcmp(x + ((size_t)from << wide), y, (size_t)length << wide);
  for (u32 i = 0; i < length; i++) if (str_at(a, from + i) != str_at(b, i)) return false;
  return true;
}

static bool str_equal(const Str* a, const Str* b) {
  return a == b || (a->cell.length == b->cell.length && !(a->hash && b->hash && a->hash != b->hash) && units_equal(a, 0, b));
}

static int str_compare(const Str* a, const Str* b) {
  const u32 length = a->cell.length < b->cell.length ? a->cell.length : b->cell.length;
  for (u32 i = 0; i < length; i++) {
    const i32 difference = (i32)str_at(a, i) - (i32)str_at(b, i);
    if (difference) return difference;
  }
  return a->cell.length < b->cell.length ? -1 : a->cell.length > b->cell.length;
}

// The index of `find` in `s` at or after `from`, or -1.
static i32 str_find(const Str* s, const Str* find, u32 from) {
  const u32 length = s->cell.length, size = find->cell.length;
  if (size > length) return -1;
  if (!size) return from <= length ? (i32)from : (i32)length;
  const u32 first = str_at(find, 0);
  if (!((s->cell.flags | find->cell.flags) & STR_WIDE)) {
    const u8 *chars = str_chars(s), *wanted = str_chars(find);
    for (u32 i = from; i + size <= length; i++) {
      const u8* found = memchr(chars + i, first, length - size + 1 - i);
      if (!found) break;
      i = found - chars;
      if (!memcmp(found, wanted, size)) return i;
    }
    return -1;
  }
  for (u32 i = from; i + size <= length; i++) if (str_at(s, i) == first && units_equal(s, i, find)) return i;
  return -1;
}

static void copy_units(Str* to, u32 at, const Str* from, u32 start, u32 count) {
  const u8* chars = str_chars(from);
  const bool wide = to->cell.flags & STR_WIDE;
  if (wide == (from->cell.flags & STR_WIDE)) { memcpy(to->chars + ((size_t)at << wide), chars + ((size_t)start << wide), (size_t)count << wide); return; }
  widen((u16*)to->chars + at, chars + start, count);
}

// Text that grows by `+=` would copy itself each time, so a long result keeps room to grow in place, at the
// end where the shorter text went. Only slices of a string with room are ever seen, and its `hash` place
// holds where the room starts or, before the text, where it ends.
static Str* str_concat(Str* a, Str* b) {
  if (!a->cell.length) return b;
  if (!b->cell.length) return a;
  const u32 length = a->cell.length + b->cell.length;
  const bool wide = (a->cell.flags | b->cell.flags) & STR_WIDE;
  if (length >= 256) {
    const bool before = a->cell.length < b->cell.length;
    const Str *const text = before ? b : a, *const added = before ? a : b;
    const u32 size = text->cell.length, flags = (before ? STR_ROOM_BEFORE : STR_ROOM_AFTER) | wide;
    Str* owner = text->cell.flags & STR_SLICE ? text->slice.owner : NULL;
    u32 start = owner ? (text->slice.data - owner->chars) >> wide : 0;
    if (!owner || owner->cell.flags != flags || owner->hash != (before ? start : start + size) || added->cell.length > (before ? start : owner->cell.length - owner->hash)) {
      owner = str_replace(length * 2, wide, owner ? owner : text);
      owner->cell.flags = flags;
      start = before ? length * 2 - size : 0;
      copy_units(owner, start, text, 0, size);
    }
    copy_units(owner, before ? start - added->cell.length : start + size, added, 0, added->cell.length);
    if (before) start -= added->cell.length;
    owner->hash = before ? start : start + length;
    Str* s = gc_alloc(sizeof(Str), K_STRING);
    s->cell.flags = STR_SLICE | wide;
    s->cell.length = length;
    s->slice.data = owner->chars + ((size_t)start << wide);
    s->slice.owner = owner;
    return s;
  }
  Str* s = str_alloc(length, wide);
  copy_units(s, 0, a, 0, a->cell.length);
  copy_units(s, a->cell.length, b, 0, b->cell.length);
  return s;
}

// How much `str_slice` copies out of one string, in 1024ths of it.
#define MOST_COPIED 8192

// A part of a text, which shares its characters if it can. Sharing keeps the whole of the owner alive, so a part
// that is little of it is a copy, unless so much has been copied that sharing is what makes slicing cheap.
static Str* str_slice(Str* s, u32 start, u32 end) {
  if (start >= end) return STR(EMPTY_STRING);
  const u32 length = end - start;
  if (length == s->cell.length) return s;
  Str* owner = s->cell.flags & STR_SLICE ? s->slice.owner : s;
  bool shares = length >= 64 && length >= owner->cell.length / 8;
  if (!shares && length > 1024) {
    shares = owner->cell.aux >= MOST_COPIED;
    if (!shares) owner->cell.aux += length / (owner->cell.length / 1024) + 1;
  }
  if (!shares) return str_copy(s, start, end);
  const bool wide = s->cell.flags & STR_WIDE;
  Str* slice = gc_alloc(sizeof(Str), K_STRING);
  slice->cell.flags = STR_SLICE | wide;
  slice->cell.length = length;
  slice->slice.data = str_chars(s) + ((size_t)start << wide);
  slice->slice.owner = owner;
  return slice;
}

static Str* str_copy(const Str* s, u32 start, u32 end) {
  if (start >= end) return STR(EMPTY_STRING);
  const u32 length = end - start;
  const bool wide = s->cell.flags & STR_WIDE;
  bool narrow = !wide;
  if (wide && length < 64) {
    narrow = true;
    for (u32 i = start; i < end && narrow; i++) narrow = str_at(s, i) < 256;
  }
  Str* copy = str_alloc(length, !narrow);
  if (narrow == !wide) copy_units(copy, 0, s, start, length);
  else for (u32 i = 0; i < length; i++) copy->chars[i] = str_at(s, start + i);
  return copy;
}

// Builder

static void build_reserve(Builder* b, u32 more, bool wide) {
  const u32 capacity = b->bytes ? b->bytes->cell.length >> b->wide : 0;
  if (b->bytes && b->length + more <= capacity && b->wide >= wide) return;
  const bool wider = b->wide || wide;
  const u32 units = b->length + more <= capacity ? capacity : (b->length + more) * 2 + 24;
  if (units > 0x3fffffff) js_error(PROTO_RANGE_ERROR, "Invalid string length");
  Bytes* bytes = gc_replace(sizeof(Bytes) + ((size_t)units << wider), K_BYTES, b->bytes);
  bytes->cell.length = units << wider;
  if (b->bytes) {
    if (b->wide == wider) memcpy(bytes->bytes, b->bytes->bytes, (size_t)b->length << wider);
    else for (u32 i = 0; i < b->length; i++) ((u16*)bytes->bytes)[i] = b->bytes->bytes[i];
  }
  b->bytes = bytes;
  b->wide = wider;
}

static void build_unit(Builder* b, u32 unit) {
  build_reserve(b, 1, unit > 0xff);
  if (b->wide) ((u16*)b->bytes->bytes)[b->length++] = unit;
  else b->bytes->bytes[b->length++] = unit;
}

static void build_part(Builder* b, const Str* s, u32 start, u32 end) {
  if (start >= end) return;
  const bool wide = s->cell.flags & STR_WIDE;
  build_reserve(b, end - start, wide);
  const u8* chars = str_chars(s);
  if (b->wide == wide) memcpy(b->bytes->bytes + ((size_t)b->length << wide), chars + ((size_t)start << wide), (size_t)(end - start) << wide);
  else for (u32 i = start; i < end; i++) ((u16*)b->bytes->bytes)[b->length + i - start] = chars[i];
  b->length += end - start;
}

static void build_str(Builder* b, const Str* s) { build_part(b, s, 0, s->cell.length); }

static void build_text(Builder* b, const char* text) {
  const u32 length = strlen(text);
  build_reserve(b, length, false);
  for (u32 i = 0; i < length; i++) {
    if (b->wide) ((u16*)b->bytes->bytes)[b->length++] = text[i];
    else b->bytes->bytes[b->length++] = text[i];
  }
}

static Str* build_end(Builder* b) {
  if (!b->length) return STR(EMPTY_STRING);
  Str* s = b->length < LARGE ? str_alloc(b->length, b->wide) : str_replace(b->length, b->wide, b->bytes);
  memcpy(s->chars, b->bytes->bytes, (size_t)b->length << b->wide);
  return s;
}
