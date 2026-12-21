// Unicode normalisation, over the tables unicode.js generates.

#define INK_ROWS(table) (sizeof(table) / sizeof(table[0]))

static const uint32_t* ink_row(const uint32_t (*table)[3], size_t rows, uint32_t first, uint32_t second, int pair) {
  size_t low = 0, high = rows;
  while (low < high) {
    const size_t middle = (low + high) / 2;
    const uint32_t* row = table[middle];
    if (row[0] == first && (!pair || row[1] == second)) return row;
    if (row[0] < first || (row[0] == first && row[1] < second)) low = middle + 1;
    else high = middle;
  }
  return NULL;
}

static uint32_t ink_rank(uint32_t c) {
  const uint32_t* row = ink_row(ink_combining, INK_ROWS(ink_combining), c, 0, 0);
  return row ? row[1] : 0;
}

static uint32_t ink_compose(uint32_t a, uint32_t b) {
  if (a >= 0x1100 && a <= 0x1112 && b >= 0x1161 && b <= 0x1175) return 0xac00 + ((a - 0x1100) * 21 + b - 0x1161) * 28;
  if (a >= 0xac00 && a <= 0xd7a3 && (a - 0xac00) % 28 == 0 && b > 0x11a7 && b <= 0x11c2) return a + b - 0x11a7;
  const uint32_t* row = ink_row(ink_compositions, INK_ROWS(ink_compositions), a, b, 1);
  return row ? row[2] : 0;
}

typedef struct {
  uint32_t* points;
  size_t length, capacity;
} InkScalars;

// Appends in canonical order: a mark moves back over marks of a higher class.
static void ink_append(InkScalars* out, uint32_t c) {
  if (out->length == out->capacity) {
    out->capacity = out->capacity ? out->capacity * 2 : 64;
    out->points = realloc(out->points, out->capacity * 4);
    if (!out->points) ink_die();
  }
  size_t at = out->length++;
  const uint32_t rank = ink_rank(c);
  while (rank && at && ink_rank(out->points[at - 1]) > rank) {
    out->points[at] = out->points[at - 1];
    at--;
  }
  out->points[at] = c;
}

static void ink_decompose(InkScalars* out, uint32_t c, int compatibility) {
  if (c >= 0xac00 && c <= 0xd7a3) {
    const uint32_t index = c - 0xac00;
    ink_append(out, 0x1100 + index / 588);
    ink_append(out, 0x1161 + index % 588 / 28);
    if (index % 28) ink_append(out, 0x11a7 + index % 28);
    return;
  }
  const uint32_t* row = compatibility ? ink_row(ink_compatible, INK_ROWS(ink_compatible), c, 0, 0) : NULL;
  if (!row) row = ink_row(ink_canonical, INK_ROWS(ink_canonical), c, 0, 0);
  if (!row) {
    ink_append(out, c);
    return;
  }
  for (uint32_t i = 0; i < row[2]; i++) ink_append(out, ink_decomposed[row[1] + i]);
}

// Forms in order: NFC, NFD, NFKC, NFKD. The caller frees the points.
static InkScalars ink_normal_form(uint32_t text, int type, int form) {
  InkScalars out = {0};
  const uint32_t units = *(u32*)(MEM + text);
  const u8* at = MEM + text + 4;
  for (uint32_t i = 0; i < units; i++) {
    uint32_t c = type == 195 ? at[i] : porf_load_un_u16(at + i * 2);
    if (c >= 0xd800 && c <= 0xdbff && i + 1 < units) {
      const uint32_t next = porf_load_un_u16(at + (i + 1) * 2);
      if (next >= 0xdc00 && next <= 0xdfff) {
        c = 0x10000 + ((c - 0xd800) << 10) + next - 0xdc00;
        i++;
      }
    }
    ink_decompose(&out, c, form >= 2);
  }
  if (form & 1 || !out.length) return out;

  size_t starter = 0, kept = 1;
  uint32_t previous = ink_rank(out.points[0]) ? 256 : 0;
  for (size_t i = 1; i < out.length; i++) {
    const uint32_t c = out.points[i];
    const uint32_t rank = ink_rank(c);
    const uint32_t composed = previous == 0 ? (kept == starter + 1 ? ink_compose(out.points[starter], c) : 0)
                                            : (previous < rank ? ink_compose(out.points[starter], c) : 0);
    if (composed) {
      out.points[starter] = composed;
      continue;
    }
    if (!rank) starter = kept;
    previous = rank;
    out.points[kept++] = c;
  }
  out.length = kept;
  return out;
}

static int ink_locale_compare(uint32_t a, int a_type, uint32_t b, int b_type) {
  InkScalars x = ink_normal_form(a, a_type, 0);
  InkScalars y = ink_normal_form(b, b_type, 0);
  int order = 0;
  for (size_t i = 0; !order && i < x.length && i < y.length; i++) order = (x.points[i] > y.points[i]) - (x.points[i] < y.points[i]);
  if (!order) order = (x.length > y.length) - (x.length < y.length);
  free(x.points);
  free(y.points);
  return order;
}

static jsval ink_normalize(uint32_t text, int type, int form) {
  InkScalars points = ink_normal_form(text, type, form);
  size_t units = 0;
  uint32_t largest = 0;
  for (size_t i = 0; i < points.length; i++) {
    units += points.points[i] > 0xffff ? 2 : 1;
    if (points.points[i] > largest) largest = points.points[i];
  }
  const int wide = largest > 0xff;
  const u32 out = porf_alloc(4 + units * (wide ? 2 : 1) + 2, wide ? 67 : 195);
  *(u32*)(MEM + out) = units;
  u8* to = MEM + out + 4;
  for (size_t i = 0; i < points.length; i++) {
    const uint32_t c = points.points[i];
    if (!wide) *to++ = c;
    else if (c <= 0xffff) { porf_store_un_u16(to, c); to += 2; }
    else {
      porf_store_un_u16(to, 0xd800 + ((c - 0x10000) >> 10));
      porf_store_un_u16(to + 2, 0xdc00 + (c & 0x3ff));
      to += 4;
    }
  }
  free(points.points);
  return porf_box(out, wide ? 67 : 195);
}
