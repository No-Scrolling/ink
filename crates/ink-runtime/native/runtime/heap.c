// A heap that does not move its cells. Marking reads heap cells exactly and the stack as if every
// word were a pointer, so compiled code keeps values in registers without telling anyone.

#define HEAP_BYTES (512ull << 20)
#define HEAP_LIMIT (128u << 20)
// The part of that which large cells leave, so that a program can go on after it catches that one does not fit.
#define HEAP_SPARE (4u << 20)
// How much a program allocates between collections.
#define LEAST_BETWEEN (8u << 20)
#define MOST_BETWEEN (64u << 20)
// Idle time is worth using once this much has been allocated.
#define IDLE_LIMIT (4u << 20)
// A quiet program collects once it has been given this much, and as much as is alive.
#define QUIET_LEAST (512u << 10)
#define BLOCK_BYTES 65536u
#define BLOCKS (HEAP_BYTES / BLOCK_BYTES)
#define SMALL_CLASSES 32
#define CLASSES 40
#define LARGE 8192

// `inverse` divides an offset by `cell` with a multiplication.
typedef struct Block { u32 cell, count, class, next; u64 marks[64]; u32 inverse; } Block;
#define BLOCK_HEADER ((sizeof(Block) + 15) & ~15u)

// The free cells being handed out. `full` is set once the class has none left until the next collection:
// cells made since the last one are not marked, so its blocks must not be searched again.
typedef struct Run { u8 *next, *end; u32 block, cell; bool full; } Run;

typedef struct Heap {
  u8* base;
  Run runs[CLASSES];
  u32 first[CLASSES];     // First block of each class, or 0.
  // Every block from `used` on is free, and none before `lowest` is. Block 0 stays empty, so 0 means none.
  u32 used, lowest;
  u32 touched;            // Blocks from here on hold no memory.
  size_t allocated, limit, live;
  // What the cell which the next one takes the place of holds, and by how much the two may exceed the limit.
  size_t replaced, lent;
  // What `allocated` was when the host was last idle, and when it became that.
  size_t seen;
  double quiet_since;
  // For each block: 0 free, 1 small cells, 2 the start of a large cell, 3 the rest of one.
  u8 state[BLOCKS];
  u32 span[BLOCKS];       // Blocks of a large cell, or how far back it starts.
  Cell** stack;
  size_t depth, capacity;
} Heap;

static const u16 cell_sizes[CLASSES - SMALL_CLASSES] = { 640, 768, 1024, 1360, 2048, 3264, 4320, 8128 };
#define H (S->heap)

INLINE Block* block_at(u32 index) { return (Block*)(H->base + (size_t)index * BLOCK_BYTES); }
INLINE u32 cell_at(const Block* block, u32 offset) { return (u64)(offset - BLOCK_HEADER) * block->inverse >> 32; }
INLINE Cell* cell_start(const Block* block, u32 cell) { return (Cell*)((u8*)block + BLOCK_HEADER + (size_t)cell * block->cell); }
INLINE u32 class_of(size_t bytes) {
  if (bytes <= 512) return bytes ? (bytes - 1) / 16 : 0;
  u32 c = 0;
  while (cell_sizes[c] < bytes) c++;
  return SMALL_CLASSES + c;
}

// The first gap that is wide enough, so that blocks already in memory serve again. 0 if there is none.
static u32 take_blocks(u32 count) {
  u32 gap = 0;
  for (u32 i = H->lowest; i < H->used; i++) {
    gap = H->state[i] ? 0 : gap + 1;
    if (gap < count) continue;
    if (count == 1) H->lowest = i + 1;
    return i + 1 - count;
  }
  const u32 start = H->used - gap;
  if (start + count > BLOCKS) return 0;
  H->used = start + count;
  if (H->touched < H->used) H->touched = H->used;
  if (count == 1) H->lowest = H->used;
  return start;
}

// The first cell from `at` that is marked, or that is not.
static u32 next_cell(const Block* block, u32 at, bool marked) {
  while (at < block->count) {
    const u64 bits = (marked ? block->marks[at >> 6] : ~block->marks[at >> 6]) >> (at & 63);
    if (bits) { at += __builtin_ctzll(bits); break; }
    at = (at | 63) + 1;
  }
  return at < block->count ? at : block->count;
}

// Finds the next free cells of a class: unmarked ones in blocks it has, or a new block.
COLD static void next_run(u32 class) {
  Run* run = &H->runs[class];
  u32 index = run->full ? 0 : run->block ? run->block : H->first[class];
  u32 cell = run->cell;
  for (; index; index = block_at(index)->next, cell = 0) {
    Block* block = block_at(index);
    const u32 start = next_cell(block, cell, false);
    if (start == block->count) continue;
    cell = next_cell(block, start, true);
    run->next = (u8*)cell_start(block, start);
    run->end = (u8*)cell_start(block, cell);
    run->block = index;
    run->cell = cell;
    ALLOW(run->next, run->end - run->next);
    memset(run->next, 0, run->end - run->next);
    FORBID(run->next, run->end - run->next);
    return;
  }
  index = take_blocks(1);
  if (!index) out_of_memory();
  Block* block = block_at(index);
  ALLOW(block, BLOCK_BYTES);
  memset(block, 0, BLOCK_BYTES);
  block->cell = class < SMALL_CLASSES ? (class + 1) * 16 : cell_sizes[class - SMALL_CLASSES];
  block->count = (BLOCK_BYTES - BLOCK_HEADER) / block->cell;
  block->inverse = 0xffffffff / block->cell + 1;
  block->class = class;
  block->next = H->first[class];
  H->first[class] = index;
  H->state[index] = 1;
  run->next = (u8*)block + BLOCK_HEADER;
  run->end = run->next + (size_t)block->count * block->cell;
  FORBID(run->next, BLOCK_BYTES - BLOCK_HEADER);
  run->block = index;
  run->full = true;
}

// Whether a large cell fits beside what is alive, which is found again if that could help.
static bool has_room(size_t bytes) {
  const size_t most = HEAP_LIMIT - HEAP_SPARE + H->replaced;
  if (bytes > HEAP_LIMIT) return false;
  if (H->live + H->allocated + bytes > most && (H->live + bytes > most || H->allocated + bytes > HEAP_SPARE / 2)) {
    gc_collect();
    if (H->live + bytes > most) return false;
  }
  if (H->replaced > H->lent) H->lent = H->replaced;
  return true;
}

static u32 take_room(u32 count) {
  if (!has_room((size_t)count * BLOCK_BYTES)) return 0;
  const u32 index = take_blocks(count);
  if (index) return index;
  gc_collect();
  return take_blocks(count);
}

COLD static void* alloc_slow(size_t bytes) {
  if (H->allocated >= H->limit) gc_collect();
  if (bytes > cell_sizes[CLASSES - SMALL_CLASSES - 1]) {
    const u32 count = (bytes + BLOCK_HEADER + BLOCK_BYTES - 1) / BLOCK_BYTES;
    const u32 index = take_room(count);
    H->replaced = 0;
    if (!index) js_error(PROTO_RANGE_ERROR, "Out of memory");
    Block* block = block_at(index);
    ALLOW(block, BLOCK_HEADER + bytes);
    memset(block, 0, BLOCK_HEADER + bytes);
    FORBID((u8*)block + BLOCK_HEADER + bytes, (size_t)count * BLOCK_BYTES - BLOCK_HEADER - bytes);
    H->state[index] = 2;
    H->span[index] = count;
    for (u32 i = 1; i < count; i++) { H->state[index + i] = 3; H->span[index + i] = i; }
    H->allocated += (size_t)count * BLOCK_BYTES;
    return (u8*)block + BLOCK_HEADER;
  }
  const u32 class = class_of(bytes);
  Run* run = &H->runs[class];
  if (run->next == run->end) {
    next_run(class);
    H->allocated += run->end - run->next;
  }
  void* cell = run->next;
  run->next += block_at(run->block)->cell;
  return cell;
}

// Zeroed memory for a cell. Collecting happens only here.
static void* gc_alloc(size_t bytes, enum Kind kind) {
  Cell* cell;
  bytes += GAP;
#ifdef COLLECT_EVERY
  // For tests: collecting this often finds the values that marking misses. A program with much alive does it less
  // often, or it would do nothing else.
  static u32 count;
  if (S->started && ++count >= COLLECT_EVERY && H->allocated >= H->live / 64) { count = 0; gc_collect(); }
#endif
  if (likely(bytes <= 512)) {
    Run* run = &H->runs[(bytes - 1) / 16];
    const size_t rounded = (bytes + 15) & ~15ull;
    if (likely(run->next != run->end)) { cell = (Cell*)run->next; run->next += rounded; }
    else cell = alloc_slow(bytes);
  } else cell = alloc_slow(bytes);
  ALLOW(cell, bytes - GAP);
  if (GAP) FORBID((u8*)cell + bytes - GAP, GAP);
  cell->kind = kind;
  return cell;
}

// Memory for a cell that takes the place of `old`, which is garbage once its contents are copied. A program can
// then fill the heap with one text or list, though both are alive for a moment.
static void* gc_replace(size_t bytes, enum Kind kind, const void* old) {
  if (old && in_heap(old)) {
    u32 index = ((u8*)old - H->base) / BLOCK_BYTES;
    if (H->state[index] == 3) index -= H->span[index];
    if (H->state[index] == 2) H->replaced = (size_t)H->span[index] * BLOCK_BYTES;
  }
  void* cell = gc_alloc(bytes, kind);
  H->replaced = 0;
  return cell;
}

// Marking

static void push_cell(Cell* cell) {
  if (H->depth == H->capacity) {
    H->capacity = H->capacity ? H->capacity * 2 : 1024;
    H->stack = realloc(H->stack, H->capacity * sizeof *H->stack);
    if (!H->stack) out_of_memory();
  }
  H->stack[H->depth++] = cell;
}

// Constant strings are part of the program, outside the heap.
INLINE bool in_heap(const void* p) { return (size_t)((u8*)p - H->base) < HEAP_BYTES; }

// Keeps a name that a program got as the app runs. Those written in the program always stay.
INLINE void mark_name(Key key) { if (key >= ATOM_COUNT && key < S->atom_count) mark(S->atoms[key].value); }

// Either half of a word can be a key.
UNCHECKED static void mark_stack(uintptr_t from, uintptr_t to) {
  for (const u64* word = (const u64*)((from + 7) & ~7ull); (uintptr_t)word < to; word++) {
    mark_word(*word);
    mark_name((Key)*word);
    mark_name(*word >> 32);
  }
}

static void mark_cell(const void* p) {
  if (!p || !in_heap(p)) return;
  u32 index = ((u8*)p - H->base) / BLOCK_BYTES;
  Block* block = block_at(index);
  const u32 cell = H->state[index] == 1 ? cell_at(block, (u8*)p - (u8*)block) : 0;
#ifdef COLLECT_EVERY
  // Only cells in use can be reached, and by where they start.
  if (H->state[index] - 1u > 1 || p != cell_start(block, cell) || !((Cell*)p)->kind) __builtin_trap();
#endif
  const u64 bit = 1ull << (cell & 63);
  if (block->marks[cell >> 6] & bit) return;
  block->marks[cell >> 6] |= bit;
  push_cell((Cell*)p);
}

INLINE void mark(Value v) {
  if (tag(v) >= T_BIGINT) mark_cell(pointer(v));
}

// Marks the cell that a word from the stack may point at, or into.
UNCHECKED static void mark_word(u64 word) {
  u8* p = pointer(word);
  if (!in_heap(p)) return;
  u32 index = (p - H->base) / BLOCK_BYTES;
  if (index >= H->used) return;
  const u8 state = H->state[index];
  if (!state) return;
  if (state >= 2) {
    if (state == 3) index -= H->span[index];
    mark_cell((u8*)block_at(index) + BLOCK_HEADER);
    return;
  }
  Block* block = block_at(index);
  const size_t offset = p - (u8*)block;
  if (offset < BLOCK_HEADER) return;
  const u32 cell = cell_at(block, offset);
  if (cell >= block->count) return;
  Cell* start = cell_start(block, cell);
  if (start->kind) mark_cell(start);
}

static void mark_values(const Value* values, size_t count) { for (size_t i = 0; i < count; i++) mark(values[i]); }

static void mark_children(Cell* cell) {
  switch (cell->kind) {
    case K_STRING: mark_name(((Str*)cell)->atom); if (cell->flags & STR_SLICE) mark_cell(((Str*)cell)->slice.owner); return;
    case K_CELL: mark(((Box*)cell)->value); return;
    case K_VECTOR: mark_values(((Vector*)cell)->items, cell->length); return;
    case K_SHAPE: {
      Shape* s = (Shape*)cell;
      mark(s->proto); mark_cell(s->props); mark_cell(s->index);
      // Shapes that nothing uses any more are dropped from their parent before marking.
      return;
    }
    case K_PROPS: for (u32 i = 0; i < cell->length; i++) mark_name(((Props*)cell)->items[i].key); return;
    case K_FREE: case K_BIGINT: case K_BYTES: return;
    case K_COROUTINE: mark_coroutine((Coroutine*)cell); return;
    default: break;
  }
  Obj* o = (Obj*)cell;
  mark_cell(o->shape); mark_cell(o->more);
  switch (cell->kind) {
    case K_OBJECT: case K_ERROR: mark_values(((Plain*)o)->slots, cell->aux); return;
    case K_ARRAY:
      if (cell->flags & ARRAY_TRIMMED) mark_word((uintptr_t)((Array*)o)->items);
      else mark_cell(((Array*)o)->items);
      return;
    case K_FUNCTION: mark_values(((Function*)o)->captured, cell->length); return;
    // Each file with kinds of its own marks what they hold.
    default: mark_kind(o);
  }
}

// Kinds that not every program has. A line ending in `//?` is left out of programs without them.
static void mark_kind(Obj* o) {
  switch (o->cell.kind) {
    case K_BOXED: mark(((Boxed*)o)->value); return;
    case K_GENERATOR: mark_generator(o); return;  //? GENERATOR ASYNC_GENERATOR
    case K_PROXY: mark(((Proxy*)o)->target); mark(((Proxy*)o)->handler); return;  //? PROXY
    case K_ITERATOR: mark_values(((Iter*)o)->values, o->cell.length); return;
    case K_REGEXP: mark_regexp(o); return;  //? REGEXP
    case K_PROMISE: mark_promise(o); return;  //? PROMISE
    case K_MAP: mark_collection(o); return;  //? MAP
    case K_SET: mark_collection(o); return;  //? SET
    case K_WEAKMAP: mark_weakly(o); return;  //? WEAKMAP
    case K_WEAKSET: mark_weakly(o); return;  //? WEAKSET FINALIZATION
    case K_WEAKREF: mark_weakly(o); return;  //? WEAKREF
    case K_REGISTRY: mark(((Registry*)o)->tokens); return;  //? FINALIZATION
    case K_BUFFER: mark_buffer(o); return;  //? BUFFER
    case K_TYPED: mark_view(o); return;  //? TYPED
    case K_VIEW: mark_view(o); return;  //? VIEW
    default: return;
  }
}

// Cells wait here between asking for their memory and reading it, so that it has arrived.
#define WAITING 16
static void trace(void) {
  Cell* waiting[WAITING] = { 0 };
  for (u32 at = 0, held = 0; H->depth || held; at = (at + 1) % WAITING) {
    Cell* const cell = waiting[at];
    waiting[at] = NULL;
    if (H->depth) { __builtin_prefetch(waiting[at] = H->stack[--H->depth]); held++; }
    if (cell) { held--; mark_children(cell); }
  }
}

static bool is_marked(const void* p) {
  if (!in_heap(p)) return true;
  const u32 index = ((u8*)p - H->base) / BLOCK_BYTES;
  Block* block = block_at(index);
  const u32 cell = H->state[index] == 1 ? cell_at(block, (u8*)p - (u8*)block) : 0;
  return block->marks[cell >> 6] >> (cell & 63) & 1;
}

// Drops the shapes that no object uses, but keeps the way to those that one does.
static bool prune(Shape* shape) {
  bool used = is_marked(shape);
  shape->steps = NULL;
  for (Shape** link = &shape->children; *link;) {
    if (prune(*link)) { used = true; link = &(*link)->sibling; }
    else *link = (*link)->sibling;
  }
  if (used) { mark_cell(shape); trace(); }
  return used;
}

// Clears the kind of each cell that the last collection found dead and nobody has been given since. What it
// points at may belong to others by now, so an old pointer to it on the stack must not bring it back.
UNCHECKED ONCE static void forget_dead(void) {
  for (u32 class = 0; class < CLASSES; class++) {
    const Run* run = &H->runs[class];
    if (run->full) continue;
    u32 cell = run->cell;
    for (u32 index = run->block ? run->block : H->first[class]; index; index = block_at(index)->next, cell = 0) {
      const Block* block = block_at(index);
      while ((cell = next_cell(block, cell, false)) < block->count) {
        for (const u32 end = next_cell(block, cell, true); cell < end; cell++) cell_start(block, cell)->kind = K_FREE;
      }
    }
  }
}

// For tests: fills what a collection found dead, so that nothing can go on using it unnoticed.
static void spoil_dead(void) {
#if defined(COLLECT_EVERY) || __has_feature(address_sanitizer)
  for (u32 i = 1; i < H->used; i++) {
    Block* block = block_at(i);
    if (!H->state[i]) { FORBID(block, BLOCK_BYTES); continue; }
    if (H->state[i] != 1) continue;
    for (u32 cell = 0; (cell = next_cell(block, cell, false)) < block->count; cell++) {
      Cell* dead = cell_start(block, cell);
      ALLOW(dead, block->cell);
      memset(dead, 0xdb, block->cell);
      dead->kind = K_FREE;
      FORBID(dead, block->cell);
    }
  }
#endif
}

__attribute__((noinline)) static void collect_from(uintptr_t stack) {
  forget_dead();
  for (u32 i = 1; i < H->used; i++) if (H->state[i] == 1 || H->state[i] == 2) memset(block_at(i)->marks, 0, sizeof block_at(i)->marks);
  mark_stacks(stack);
  mark_program();
  trace();
  collect_weak();  //? WEAKMAP WEAKSET WEAKREF FINALIZATION
  sweep_coroutines();
  mark_cell(S->empty); mark_cell(S->nothing);
  prune(S->empty);
  trace();
  forget_names();
  memset((u8*)S - CACHE_BYTES, 0, CACHE_BYTES);

  size_t live = 0;
  memset(H->runs, 0, sizeof H->runs);
  for (u32 class = 0; class < CLASSES; class++) {
    for (u32* link = &H->first[class]; *link;) {
      const u32 index = *link;
      Block* block = block_at(index);
      u32 marked = 0;
      for (u32 i = 0; i < 64; i++) marked += __builtin_popcountll(block->marks[i]);
      live += (size_t)marked * (block->cell - GAP);
      if (marked) { link = &block->next; continue; }
      *link = block->next;
      H->state[index] = 0;
    }
  }
  u32 used = 1;
  for (u32 i = 1; i < H->used; i++) {
    const u32 count = H->state[i] == 2 ? H->span[i] : 1;
    if (H->state[i] == 2) {
      if (block_at(i)->marks[0] & 1) live += (size_t)count * BLOCK_BYTES;
      else memset(H->state + i, 0, count);
    }
    if (H->state[i]) used = i + count;
    i += count - 1;
  }
  spoil_dead();
  H->used = used;
  H->lowest = 1;
  H->live = live;
  H->allocated = 0;
  // Collecting less often as more is alive keeps its cost for each new object the same.
  H->limit = live * 2 < LEAST_BETWEEN ? LEAST_BETWEEN : live * 2 > MOST_BETWEEN ? MOST_BETWEEN : live * 2;
  if (live <= HEAP_LIMIT) H->lent = 0;
  else if (live > HEAP_LIMIT + H->lent) out_of_memory();
}

__attribute__((noinline)) static void gc_collect(void) {
  // Every register that a caller may keep a value in.
  u64 kept[20];
  __asm__ volatile("stp x19, x20, [%0]\n stp x21, x22, [%0, 16]\n stp x23, x24, [%0, 32]\n stp x25, x26, [%0, 48]\n stp x27, x28, [%0, 64]\n str x29, [%0, 80]\n"
    "stp d8, d9, [%0, 96]\n stp d10, d11, [%0, 112]\n stp d12, d13, [%0, 128]\n stp d14, d15, [%0, 144]" : : "r"(kept) : "memory");
  collect_from((uintptr_t)kept);
}

// Whether the program has been given too little since the last collection for another to be worth its work.
static bool little_to_free(void) {
  const size_t enough = H->live > QUIET_LEAST ? H->live : QUIET_LEAST;
  size_t given = H->allocated;
  if (S->stacks > S->stacks_kept) given += (size_t)(S->stacks - S->stacks_kept) * STACK_LEAST;
  if (given < enough) return true;
  // Cells that wait to be handed out hold nothing.
  for (u32 class = 0; class < CLASSES; class++) given -= H->runs[class].end - H->runs[class].next;
  return given < enough;
}

static void release_free_blocks(void) {
  for (u32 i = 1; i < H->touched; i++) {
    if (H->state[i]) continue;
    const u32 start = i;
    while (i < H->touched && !H->state[i]) i++;
    madvise(block_at(start), (size_t)(i - start) * BLOCK_BYTES, MADV_DONTNEED);
  }
  H->touched = H->used;
}

static Heap* heap_create(void) {
  Heap* heap = calloc(1, sizeof(Heap));
  if (!heap) return NULL;
  heap->base = mmap(NULL, HEAP_BYTES, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON | MAP_NORESERVE, -1, 0);
  if (heap->base == MAP_FAILED) return NULL;
  heap->used = heap->lowest = 1;
  heap->limit = LEAST_BETWEEN;
  return heap;
}

static void heap_destroy(Heap* heap) {
  ALLOW(heap->base, HEAP_BYTES);
  munmap(heap->base, HEAP_BYTES);
  free(heap->stack);
  free(heap);
}
