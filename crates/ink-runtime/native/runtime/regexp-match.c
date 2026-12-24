// Runs the programs which ../regexp.ts and regexp-compile.c make. Where to go back to is on a stack
// of its own, so long input cannot overflow the C stack.

enum { RE_HAS_INDICES = 1, RE_GLOBAL = 2, RE_IGNORE_CASE = 4, RE_MULTILINE = 8, RE_DOT_ALL = 16, RE_UNICODE = 32, RE_UNICODE_SETS = 64, RE_STICKY = 128 };
enum { RE_MATCH, RE_CHAR, RE_SET, RE_JMP, RE_SPLIT, RE_SAVE, RE_RESET, RE_BOL, RE_EOL, RE_WORD, RE_NOT_WORD, RE_BACKREF, RE_LOOK, RE_ZERO, RE_LOOP, RE_MARK, RE_CHECK, RE_INC, RE_RUN };
enum { RE_BACK = 0x100, RE_LAZY = 0x200, RE_ICASE = 0x400, RE_LINES = 0x800, RE_NEGATE = 0x1000, RE_WIDE_WORD = 0x2000 };

enum { GO_CHOICE, GO_SLOT, GO_GREEDY, GO_LAZY };
typedef struct ReBack { u32 kind, pc; i32 pos, other; } ReBack;

typedef struct ReState { u64 low, high; } ReState;

typedef struct ReMatch {
  const u32 *program, *code;
  const u8* chars;
  i32 length;
  bool wide, unicode;
  i32* slots;  // The bounds of each group, then the registers.
  ReBack *stack, small[32];
  u32 depth, capacity;
  u64 turns, patience;
  u32 look, looks;  // The number of the assertion being tried, or 0, and how many there have been.
  // Once a search has lost its patience: a table of the states it has been in, and the places of the loops and
  // back references in the code.
  ReState* seen;
  u32 *notable, notables, code_bits, seen_count, seen_mask;
  bool full;        // Whether the table cannot grow.
} ReMatch;

INLINE u32 re_unit(const ReMatch* m, i32 at) { return m->wide ? ((const u16*)m->chars)[at] : m->chars[at]; }

// Reads the character after or before `*pos`, or returns false at that end of the text.
INLINE bool re_read(const ReMatch* m, i32* pos, bool back, u32* c) {
  i32 at = *pos;
  if (back) {
    if (at <= 0) return false;
    *c = re_unit(m, --at);
    if (m->unicode && (*c & 0xfc00) == 0xdc00 && at > 0 && (re_unit(m, at - 1) & 0xfc00) == 0xd800) *c = 0x10000 + ((re_unit(m, --at) & 0x3ff) << 10) + (*c & 0x3ff);
  } else {
    if (at >= m->length) return false;
    *c = re_unit(m, at++);
    if (m->unicode && (*c & 0xfc00) == 0xd800 && at < m->length && (re_unit(m, at) & 0xfc00) == 0xdc00) *c = 0x10000 + ((*c & 0x3ff) << 10) + (re_unit(m, at++) & 0x3ff);
  }
  *pos = at;
  return true;
}

INLINE bool re_in_set(const u32* set, u32 c) {
  u32 low = 0, high = set[1];
  const u32* ranges = set + 2;
  while (high - low > 4) {
    const u32 middle = (low + high) / 2;
    if (c > ranges[middle * 2 + 1]) low = middle + 1;
    else high = middle + 1;
  }
  for (; low < high; low++) if (c <= ranges[low * 2 + 1]) return c >= ranges[low * 2];
  return false;
}

// Consumes one character if the instruction at `code`, a CHAR or a SET, accepts it.
INLINE bool re_one(const ReMatch* m, const u32* code, i32* pos) {
  u32 c;
  i32 at = *pos;
  if (!re_read(m, &at, code[0] & RE_BACK, &c)) return false;
  if ((code[0] & 0xff) == RE_CHAR ? c != code[1] : !re_in_set(code, c)) return false;
  *pos = at;
  return true;
}

static bool re_backreference(const ReMatch* m, const u32* code, i32* pos) {
  i32 from = -1, to = -1;
  for (u32 i = 0; i < code[1]; i++) {
    const u32 group = code[2 + i];
    if (m->slots[group * 2] >= 0 && m->slots[group * 2 + 1] >= 0) { from = m->slots[group * 2]; to = m->slots[group * 2 + 1]; }
  }
  if (from < 0) return true;
  const bool back = code[0] & RE_BACK;
  i32 at = back ? *pos - (to - from) : *pos;
  if (at < 0 || at + (to - from) > m->length) return false;
  if (!(code[0] & RE_ICASE)) {
    for (i32 i = 0; i < to - from; i++) if (re_unit(m, from + i) != re_unit(m, at + i)) return false;
  } else {
    for (i32 a = from, b = at; a < to;) {
      u32 x, y;
      re_read(m, &a, false, &x);
      re_read(m, &b, false, &y);
      if (x != y && re_fold(x, m->unicode) != re_fold(y, m->unicode)) return false;
    }
  }
  *pos = back ? at : at + (to - from);
  return true;
}

static void re_grow(ReMatch* m) {
  const size_t size = (size_t)m->capacity * 2 * sizeof(ReBack);
  Bytes* bytes = gc_replace(sizeof(Bytes) + size, K_BYTES, m->stack);
  bytes->cell.length = size;
  memcpy(bytes->bytes, m->stack, m->depth * sizeof(ReBack));
  m->stack = (ReBack*)bytes->bytes;
  m->capacity *= 2;
}

INLINE void re_push(ReMatch* m, u32 kind, u32 pc, i32 pos, i32 other) {
  if (unlikely(m->depth == m->capacity)) re_grow(m);
  m->stack[m->depth++] = (ReBack){ kind, pc, pos, other };
}

static void re_set_slot(ReMatch* m, u32 index, i32 value) {
  if (m->slots[index] == value) return;
  re_push(m, GO_SLOT, index, m->slots[index], 0);
  m->slots[index] = value;
}

INLINE u32 re_size(const u32* code) { return (code[0] & 0xff) == RE_CHAR ? 2 : 2 + code[1] * 2; }

static bool re_word(const ReMatch* m, i32 at, bool wide) {
  if (at < 0 || at >= m->length) return false;
  const u32 c = re_unit(m, at);
  return (c | 32) - 'a' < 26 || c - '0' < 10 || c == '_' || (wide && (c == 0x17f || c == 0x212a));
}

static bool re_newline(u32 c) { return c == '\n' || c == '\r' || c == 0x2028 || c == 0x2029; }

// Some patterns can reach one place in a text in more ways than could ever be tried, such as /(a+)+$/. What
// follows from a state is always the same, so a search that is in one again need not go on: the first time either
// failed, or would have ended the search. A state is a place in the code and in the text, and what the registers
// and groups say that can still matter. Keeping them all takes time and memory, so a search only starts to when it
// has gone back far more often than its text is long.

#define RE_PATIENCE 4096
#define MOST_SEEN (1u << 20)

INLINE u32 bits_of(u32 most) { return most ? 32 - __builtin_clz(most) : 0; }

// Lists where the loops and back references are, if there is a list, and returns how many there are.
static u32 re_notable(ReMatch* m, u32* list) {
  u32 count = 0;
  for (u32 pc = 0, look_end = 0;;) {
    static const u8 sizes[] = { 1, 2, 2, 2, 2, 2, 3, 1, 1, 1, 1, 2, 2, 2, 5, 2, 4, 2, 3 };
    const u32 *at = m->code + pc, op = at[0] & 0xff;
    if (op == RE_LOOP || op == RE_BACKREF) { if (list) list[count] = pc; count++; }
    if (op == RE_LOOK && pc + at[1] > look_end) look_end = pc + at[1];
    // Assertions end with one of these too.
    if (op == RE_MATCH && pc >= look_end) { m->code_bits = bits_of(pc); return count; }
    pc += sizes[op] + (op == RE_SET ? at[1] * 2 : op == RE_BACKREF ? at[1] : 0);
  }
}

static ReState* re_place(const ReMatch* m, ReState state) {
  u32 at = (state.low ^ state.high * 0x9e3779b97f4a7c15ull) * 0xff51afd7ed558ccdull >> 32 & m->seen_mask;
  while (m->seen[at].low && (m->seen[at].low != state.low || m->seen[at].high != state.high)) at = (at + 1) & m->seen_mask;
  return &m->seen[at];
}

// Makes the table twice as large, or the first one. Without room for that, the search goes on with what it has.
static void re_remember(ReMatch* m) {
  const u32 size = m->seen ? (m->seen_mask + 1) * 2 : 1024;
  if (m->full) return;
  if (size > MOST_SEEN || !has_room(size * sizeof(ReState) + BLOCK_BYTES)) { m->full = true; return; }
  if (!m->seen) {
    m->notables = re_notable(m, NULL);
    m->notable = (u32*)((Bytes*)gc_alloc(sizeof(Bytes) + (size_t)m->notables * 4, K_BYTES))->bytes;
    re_notable(m, m->notable);
  }
  const ReState* old = m->seen;
  const u32 count = old ? m->seen_mask + 1 : 0;
  m->seen = (ReState*)((Bytes*)gc_alloc(sizeof(Bytes) + (size_t)size * sizeof(ReState), K_BYTES))->bytes;
  m->seen_mask = size - 1;
  for (u32 i = 0; i < count; i++) if (old[i].low) *re_place(m, old[i]) = old[i];
}

// Whether the search has been in this state before. One that does not fit in 128 bits counts as new.
__attribute__((noinline)) static bool re_been(ReMatch* m, u32 pc, i32 pos) {
  unsigned __int128 state = 1;
  u32 room = 126;
  #define ADD(value, bits) ({ const u32 wide = bits; if (wide > room) return false; room -= wide; state = state << wide | (u32)(value); })
  const u32 place = bits_of(m->length + 1), *registers = (const u32*)m->slots + m->program[1] * 2;
  ADD(pc, m->code_bits);
  ADD(pos, place);
  // What an assertion found is only known to fail within the same try, as it can also have succeeded.
  if (m->looks) ADD(m->look, 32);
  for (u32 i = 0; i < m->notables; i++) {
    const u32 at = m->notable[i], *code = m->code + at;
    if ((code[0] & 0xff) == RE_BACKREF) {
      for (u32 j = 0; j < code[1] * 2; j++) ADD(m->slots[code[2 + j / 2] * 2 + j % 2] + 1, place);
    } else if (at <= pc && pc < at + code[4]) {
      // A loop without an end only asks whether there have been enough turns, and each whether this one is empty so far.
      const u32 turns = registers[code[1]], most = code[3] == 0xffffffff ? code[2] : code[3];
      ADD(turns < most ? turns : most, bits_of(most));
      if (at < pc) ADD(registers[code[6]] == pos, 1);
    }
  }
  #undef ADD
  // Never 0, which is an empty place in the table.
  const ReState key = { state << 1 | 1, state >> 63 };
  ReState* found = re_place(m, key);
  if (found->low) return true;
  if (m->seen_count * 2 > m->seen_mask) {
    re_remember(m);
    if (m->seen_count * 4 > m->seen_mask * 3ull) return false;
    found = re_place(m, key);
  }
  *found = key;
  m->seen_count++;
  return false;
}

COLD static void re_pause(ReMatch* m) {
  js_poll();
  if (!m->seen && m->turns > m->patience) re_remember(m);
}

// Matches from `pc` at `*end`. On success the stack keeps what undoes the captures; on failure it is
// as it was, and so are they.
static bool re_run(ReMatch* m, u32 pc, i32* end) {
  const u32 base = m->depth;
  i32 pos = *end;
  for (;;) {
    const u32* at = m->code + pc;
    const u32 op = at[0];
    switch (op & 0xff) {
      case RE_MATCH: *end = pos; return true;
      case RE_CHAR: case RE_SET:
        if (!re_one(m, at, &pos)) goto fail;
        pc += re_size(at);
        continue;
      case RE_JMP:
        if (unlikely(!(++m->turns & 1023))) re_pause(m);
        pc += (i32)at[1];
        continue;
      case RE_SPLIT:
        if (unlikely(m->seen) && re_been(m, pc, pos)) goto fail;
        re_push(m, GO_CHOICE, pc + at[1], pos, 0);
        pc += 2;
        continue;
      case RE_SAVE: re_set_slot(m, at[1], pos); pc += 2; continue;
      case RE_RESET:
        for (u32 i = 0; i < at[2]; i++) re_set_slot(m, at[1] + i, -1);
        pc += 3;
        continue;
      case RE_BOL:
        if (pos > 0 && !(op & RE_LINES && re_newline(re_unit(m, pos - 1)))) goto fail;
        pc++;
        continue;
      case RE_EOL:
        if (pos < m->length && !(op & RE_LINES && re_newline(re_unit(m, pos)))) goto fail;
        pc++;
        continue;
      case RE_WORD: case RE_NOT_WORD: {
        const bool edge = re_word(m, pos - 1, op & RE_WIDE_WORD) != re_word(m, pos, op & RE_WIDE_WORD);
        if (edge != ((op & 0xff) == RE_WORD)) goto fail;
        pc++;
        continue;
      }
      case RE_BACKREF:
        if (!re_backreference(m, at, &pos)) goto fail;
        pc += 2 + at[1];
        continue;
      case RE_LOOK: {
        const u32 mark = m->depth, look = m->look;
        i32 inner = pos;
        m->look = ++m->looks;
        const bool found = re_run(m, pc + 2, &inner), negate = op & RE_NEGATE;
        m->look = look;
        if (found && negate) {
          while (m->depth > mark) {
            const ReBack* back = &m->stack[--m->depth];
            if (back->kind == GO_SLOT) m->slots[back->pc] = back->pos;
          }
        } else if (found) {
          // Nothing goes back into an assertion, but what it captured can still be undone.
          u32 kept = mark;
          for (u32 i = mark; i < m->depth; i++) if (m->stack[i].kind == GO_SLOT) m->stack[kept++] = m->stack[i];
          m->depth = kept;
        }
        if (found == negate) goto fail;
        pc += at[1];
        continue;
      }
      case RE_ZERO: re_set_slot(m, m->program[1] * 2 + at[1], 0); pc += 2; continue;
      case RE_INC: re_set_slot(m, m->program[1] * 2 + at[1], m->slots[m->program[1] * 2 + at[1]] + 1); pc += 2; continue;
      case RE_MARK: re_set_slot(m, m->program[1] * 2 + at[1], pos); pc += 2; continue;
      case RE_CHECK:
        // A turn which matches nothing does not count, once there have been enough.
        if (pos == m->slots[m->program[1] * 2 + at[1]] && (u32)m->slots[m->program[1] * 2 + at[2]] >= at[3]) goto fail;
        pc += 4;
        continue;
      case RE_LOOP: {
        if (unlikely(m->seen) && re_been(m, pc, pos)) goto fail;
        const u32 count = m->slots[m->program[1] * 2 + at[1]], out = pc + at[4];
        if (count < at[2]) pc += 5;
        else if (count >= at[3]) pc = out;
        else if (op & RE_LAZY) { re_push(m, GO_CHOICE, pc + 5, pos, 0); pc = out; }
        else { re_push(m, GO_CHOICE, out, pos, 0); pc += 5; }
        continue;
      }
      case RE_RUN: {
        if (unlikely(m->seen) && re_been(m, pc, pos)) goto fail;
        const u32 min = at[1], max = at[2], *one = at + 3;
        const u32 next = pc + 3 + re_size(one);
        u32 count = 0;
        if (op & RE_LAZY) {
          while (count < min && re_one(m, one, &pos)) count++;
          if (count < min) goto fail;
          if (count < max) re_push(m, GO_LAZY, pc, pos, count);
        } else {
          while (count < min && re_one(m, one, &pos)) count++;
          if (count < min) goto fail;
          const i32 least = pos;
          while (count < max && re_one(m, one, &pos)) count++;
          if (pos != least) re_push(m, GO_GREEDY, next, pos, least);
        }
        pc = next;
        continue;
      }
      default: __builtin_unreachable();
    }
  fail:
    if (unlikely(!(++m->turns & 1023))) re_pause(m);
    for (;;) {
      if (m->depth == base) return false;
      ReBack* back = &m->stack[m->depth - 1];
      if (back->kind == GO_SLOT) { m->slots[back->pc] = back->pos; m->depth--; continue; }
      pc = back->pc;
      pos = back->pos;
      if (back->kind == GO_CHOICE) m->depth--;
      else if (back->kind == GO_GREEDY) {
        // One character fewer. A run goes back to where it started, so this is the way it came.
        u32 c;
        re_read(m, &pos, back->other < back->pos, &c);
        if (pos == back->other) m->depth--;
        else back->pos = pos;
      } else {
        const u32* run = m->code + pc;
        if (!re_one(m, run + 3, &pos)) { m->depth--; continue; }
        const u32 count = back->other + 1;
        if (count < run[2]) { back->pos = pos; back->other = count; }
        else m->depth--;
        pc += 3 + re_size(run + 3);
      }
      break;
    }
  }
}

// The first match at or after `from`, or with `sticky` only there. `slots` gets two places for each
// group, followed by room for the registers.
static bool re_search(const u32* program, const Str* s, u32 from, bool sticky, i32* slots) {
  ReMatch m = { .program = program, .code = program + program[3], .chars = str_chars(s), .length = s->cell.length, .wide = s->cell.flags & STR_WIDE,
    .unicode = program[0] & (RE_UNICODE | RE_UNICODE_SETS), .slots = slots, .capacity = 32,
    .patience = RE_PATIENCE + (u64)s->cell.length * 16 };
  m.stack = m.small;
  // Most patterns start with a character or a set, which says where it is worth trying.
  const u32* first = m.code + 2;
  const u32 op = first[0] & 0xff;
  // With Unicode, the positions between the halves of a pair must not be tried.
  const bool scan = !sticky && (op == RE_CHAR ? !m.unicode || (first[1] & 0xfc00) != 0xdc00 : op == RE_SET && !m.unicode);
  memset(slots, -1, (program[1] * 2 + program[2]) * sizeof *slots);
  for (i32 at = from; at <= m.length; at++) {
    if (scan) {
      if (op == RE_CHAR && !m.wide && first[1] < 256) {
        const u8* found = memchr(m.chars + at, first[1], m.length - at);
        if (!found) return false;
        at = found - m.chars;
      } else {
        for (;; at++) {
          if (at >= m.length) return false;
          i32 next = at;
          if (re_one(&m, first, &next)) break;
        }
      }
    }
    i32 end = at;
    if (re_run(&m, 0, &end)) return true;
    if (sticky) return false;
    if (unlikely(!(++m.turns & 1023))) js_poll();
    // With Unicode, a match does not start between the halves of a pair.
    if (m.unicode && at + 1 < m.length && (re_unit(&m, at) & 0xfc00) == 0xd800 && (re_unit(&m, at + 1) & 0xfc00) == 0xdc00) at++;
  }
  return false;
}
