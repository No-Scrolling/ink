// `normalize` and `localeCompare`, over the tables that `../program/unicode.js` packs.

typedef struct Decomposition { u32 point, start, length; } Decomposition;
typedef struct Composition { u32 first, second, composed; } Composition;
typedef struct Ranks { u32 start, end, rank; } Ranks;

// The tables are unpacked on first use, once in the process: every instance reads the same ones.
static u32 decomposed_points[INK_DECOMPOSED_POINTS];
static Decomposition canonical_rows[INK_CANONICAL_ROWS];
static Decomposition compatible_rows[INK_COMPATIBLE_ROWS + 1];
static Composition composition_rows[INK_COMPOSITION_ROWS];
static Ranks combining_runs[INK_COMBINING_RUNS];

static u32 unpack_number(const u8** at) {
  u32 value = 0, shift = 0;
  do { value |= (u32)(**at & 127) << shift; shift += 7; } while (*(*at)++ & 128);
  return value;
}

static int composition_order(const void* left, const void* right) {
  const Composition *a = left, *b = right;
  if (a->first != b->first) return a->first < b->first ? -1 : 1;
  return (a->second > b->second) - (a->second < b->second);
}

static void unpack_rows(const u8* at, Decomposition* rows, u32 count, u32* used, Composition* composition) {
  u32 point = 0;
  for (u32 i = 0; i < count; i++) {
    point += unpack_number(&at);
    const u32 tail = unpack_number(&at), length = tail >> 1;
    rows[i] = (Decomposition){ point, *used, length };
    for (u32 j = 0; j < length; j++) decomposed_points[(*used)++] = unpack_number(&at);
    if (tail & 1) {
      const u32 first = length > 2 ? unpack_number(&at) : decomposed_points[*used - 2];
      *composition++ = (Composition){ first, decomposed_points[*used - 1], point };
    }
  }
}

static void unpack_tables(void) {
  u32 used = 0;
  unpack_rows(ink_packed_canonical, canonical_rows, INK_CANONICAL_ROWS, &used, composition_rows);
  unpack_rows(ink_packed_compatible, compatible_rows, INK_COMPATIBLE_ROWS, &used, NULL);
  qsort(composition_rows, INK_COMPOSITION_ROWS, sizeof(Composition), composition_order);
  const u8* at = ink_packed_combining;
  u32 end = 0;
  for (u32 i = 0; i < INK_COMBINING_RUNS; i++) {
    const u32 start = end + unpack_number(&at);
    end = start + unpack_number(&at);
    combining_runs[i] = (Ranks){ start, end, unpack_number(&at) };
  }
}

static int point_order(const void* key, const void* row) {
  const u32 point = *(const u32*)key, other = ((const Decomposition*)row)->point;
  return (point > other) - (point < other);
}
static int run_order(const void* key, const void* row) {
  const u32 point = *(const u32*)key;
  const Ranks* run = row;
  return point < run->start ? -1 : point >= run->end;
}
static u32 combining_rank(u32 c) {
  const Ranks* run = bsearch(&c, combining_runs, INK_COMBINING_RUNS, sizeof(Ranks), run_order);
  return run ? run->rank : 0;
}

static u32 compose(u32 a, u32 b) {
  if (a >= 0x1100 && a <= 0x1112 && b >= 0x1161 && b <= 0x1175) return 0xac00 + ((a - 0x1100) * 21 + b - 0x1161) * 28;
  if (a >= 0xac00 && a <= 0xd7a3 && (a - 0xac00) % 28 == 0 && b > 0x11a7 && b <= 0x11c2) return a + b - 0x11a7;
  const Composition key = { a, b, 0 };
  const Composition* row = bsearch(&key, composition_rows, INK_COMPOSITION_ROWS, sizeof key, composition_order);
  return row ? row->composed : 0;
}

// Code points, in the heap so that running out of memory or throwing leaves nothing behind.
typedef struct Points { Bytes* bytes; u32 length; } Points;
#define POINTS(p) ((u32*)(p).bytes->bytes)

// Appends in canonical order: a mark moves back over marks of a higher class.
static void append_point(Points* out, u32 c) {
  if (!out->bytes || out->length == out->bytes->cell.length / 4) {
    const u32 capacity = out->length * 2 + 32;
    Bytes* bytes = gc_alloc(sizeof(Bytes) + (size_t)capacity * 4, K_BYTES);
    bytes->cell.length = capacity * 4;
    if (out->length) memcpy(bytes->bytes, out->bytes->bytes, (size_t)out->length * 4);
    out->bytes = bytes;
  }
  u32* points = POINTS(*out);
  u32 at = out->length++;
  const u32 rank = combining_rank(c);
  for (; rank && at && combining_rank(points[at - 1]) > rank; at--) points[at] = points[at - 1];
  points[at] = c;
}

static void decompose(Points* out, u32 c, bool compatibility) {
  if (c >= 0xac00 && c <= 0xd7a3) {
    const u32 index = c - 0xac00;
    append_point(out, 0x1100 + index / 588);
    append_point(out, 0x1161 + index % 588 / 28);
    if (index % 28) append_point(out, 0x11a7 + index % 28);
    return;
  }
  const Decomposition* row = compatibility ? bsearch(&c, compatible_rows, INK_COMPATIBLE_ROWS, sizeof *row, point_order) : NULL;
  if (!row) row = bsearch(&c, canonical_rows, INK_CANONICAL_ROWS, sizeof *row, point_order);
  if (!row) { append_point(out, c); return; }
  for (u32 i = 0; i < row->length; i++) append_point(out, decomposed_points[row->start + i]);
}

// Forms in order: NFC, NFD, NFKC, NFKD.
static Points normal_form(const Str* s, int form) {
  static pthread_once_t once = PTHREAD_ONCE_INIT;
  pthread_once(&once, unpack_tables);
  Points out = { 0 };
  for (u32 i = 0; i < s->cell.length;) decompose(&out, str_point(s, &i), form >= 2);
  if (form & 1 || !out.length) return out;
  u32* points = POINTS(out);
  u32 starter = 0, kept = 1, previous = combining_rank(points[0]) ? 256 : 0;
  for (u32 i = 1; i < out.length; i++) {
    const u32 c = points[i], rank = combining_rank(c);
    const u32 composed = (previous == 0 ? kept == starter + 1 : previous < rank) ? compose(points[starter], c) : 0;
    if (composed) { points[starter] = composed; continue; }
    if (!rank) starter = kept;
    previous = rank;
    points[kept++] = c;
  }
  out.length = kept;
  return out;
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
  const Points points = normal_form(s, form);
  Builder b = { 0 };
  for (u32 i = 0; i < points.length; i++) build_point(&b, POINTS(points)[i]);
  return string(build_end(&b));
}

//: String.prototype.localeCompare(1) I
static Value string_locale_compare(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* a = this_text(self);
  const Str* b = js_string(argv[0]);
  // Latin-1 has no combining marks, so the first difference between ASCII characters decides.
  if (!((a->cell.flags | b->cell.flags) & STR_WIDE)) {
    const u32 length = a->cell.length < b->cell.length ? a->cell.length : b->cell.length;
    const u8 *x = str_chars(a), *y = str_chars(b);
    u32 i = 0;
    while (i < length && x[i] == y[i]) i++;
    if (i == length) {
      if (a->cell.length == b->cell.length) return integer(0);
      return integer(a->cell.length < b->cell.length ? -1 : 1);
    }
    if (x[i] < 0x80 && y[i] < 0x80) return integer(x[i] < y[i] ? -1 : 1);
  }
  const Points x = normal_form(a, 1), y = normal_form(b, 1);
  int order = 0;
  for (u32 i = 0; !order && i < x.length && i < y.length; i++) order = (POINTS(x)[i] > POINTS(y)[i]) - (POINTS(x)[i] < POINTS(y)[i]);
  if (!order) order = (x.length > y.length) - (x.length < y.length);
  return integer(order);
}
