// Runs a program from a library for Android on an Apple computer, whose processors are alike. It prints what the
// program posts, and how it failed.
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include "ink_program.h"

typedef struct Segment { uint32_t type, flags; uint64_t offset, address, physical, in_file, in_memory, align; } Segment;
typedef struct Dynamic { uint64_t tag, value; } Dynamic;
typedef struct Symbol { uint32_t name; uint8_t info, other; uint16_t section; uint64_t value, size; } Symbol;
typedef struct Relocation { uint64_t offset; uint32_t type, symbol; int64_t addend; } Relocation;

static void stop(const char *why, const char *what) { fprintf(stderr, "%s%s\n", why, what); exit(1); }

// Android passes what follows the format in registers, and Apple on the stack. The runtime prints no more than this.
static int android_snprintf(char *to, size_t size, const char *format, uint64_t a, uint64_t b, uint64_t c, uint64_t d, uint64_t e, uint64_t f, uint64_t g, uint64_t h, double x, double y) {
  int floats = 0;
  for (const char *at = format; *at; at++) if (*at == '%' && strchr("efg", at[strspn(at + 1, "0123456789.*+-") + 1])) floats++;
  return floats ? snprintf(to, size, format, x, y) : snprintf(to, size, format, a, b, c, d, e, f, g, h);
}
// The flags have other numbers on Android.
static void *android_mmap(void *at, size_t length, int protection, int flags, int file, off_t offset) {
  return mmap(at, length, protection, (flags & 0x0f) | (flags & 0x20 ? MAP_ANON : 0) | (flags & 0x4000 ? MAP_NORESERVE : 0) | (flags & 0x10 ? MAP_FIXED : 0), file, offset);
}
static void *imported(const char *name) {
  if (!strcmp(name, "snprintf")) return android_snprintf;
  if (!strcmp(name, "mmap")) return android_mmap;
  void *found = dlsym(RTLD_DEFAULT, name);
  return found ? found : dlsym(dlopen("/usr/lib/libicucore.dylib", RTLD_NOW), name);
}
static void missing(void) { stop("the program called a function that this computer does not have", ""); }

static const InkProgram *load(const char *path) {
  const int file = open(path, O_RDONLY);
  struct stat info;
  if (file < 0 || fstat(file, &info)) stop("cannot read ", path);
  const uint8_t *bytes = mmap(NULL, info.st_size, PROT_READ, MAP_PRIVATE, file, 0);
  const Segment *segments = (const Segment *)(bytes + *(const uint64_t *)(bytes + 32));
  const uint16_t count = *(const uint16_t *)(bytes + 56);
  const uint64_t page = 16384;
  uint64_t size = 0;
  for (int i = 0; i < count; i++) if (segments[i].type == 1 && segments[i].address + segments[i].in_memory > size) size = segments[i].address + segments[i].in_memory;
  size = (size + page - 1) / page * page;
  uint8_t *base = mmap(NULL, size, PROT_READ | PROT_WRITE | PROT_EXEC, MAP_PRIVATE | MAP_ANON | MAP_JIT, -1, 0);
  if (base == MAP_FAILED) stop("cannot make memory for code", "");
  pthread_jit_write_protect_np(0);
  for (int i = 0; i < count; i++) {
    const Segment s = segments[i];
    if (s.type != 1) continue;
    const uint64_t start = s.address / page * page, end = (s.address + s.in_memory + page - 1) / page * page;
    // Memory for code cannot be written to while it runs.
    if (s.flags & 2 && mmap(base + start, end - start, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON | MAP_FIXED, -1, 0) == MAP_FAILED) stop("cannot make memory for data", "");
    memcpy(base + s.address, bytes + s.offset, s.in_file);
  }
  const Dynamic *dynamic = NULL;
  for (int i = 0; i < count; i++) if (segments[i].type == 2) dynamic = (const Dynamic *)(base + segments[i].address);
  uint64_t tags[64] = { 0 };
  for (; dynamic->tag; dynamic++) if (dynamic->tag < 64) tags[dynamic->tag] = dynamic->value;
  const Symbol *symbols = (const Symbol *)(base + tags[6]);
  const char *names = (const char *)(base + tags[5]);
  const uint64_t tables[2][2] = { { tags[7], tags[8] }, { tags[23], tags[2] } };
  for (int table = 0; table < 2; table++) for (const Relocation *r = (const Relocation *)(base + tables[table][0]), *end = (const Relocation *)((const uint8_t *)r + tables[table][1]); r < end; r++) {
    const Symbol *symbol = &symbols[r->symbol];
    uint64_t target = (uint64_t)base + r->addend;
    if (r->type != 1027) {
      if (symbol->section) target += symbol->value;
      else { void *found = imported(names + symbol->name); target = (uint64_t)(found ? found : (void *)missing); }
    }
    *(uint64_t *)(base + r->offset) = target;
  }
  pthread_jit_write_protect_np(1);
  __builtin___clear_cache((char *)base, (char *)base + size);
  // The table of symbols ends where that of their names starts, or anything else.
  for (const Symbol *symbol = symbols + 1; (const char *)symbol < names; symbol++) if (!strcmp(names + symbol->name, "ink_program_test")) return (const InkProgram *)(base + symbol->value);
  stop("no program in ", path);
  return NULL;
}

static const uint8_t stopped;
static InkBytes error(void *context) { return (InkBytes){ 0 }; }
static void print(InkBytes text) { fwrite(text.data, 1, text.length, stdout); putchar('\n'); }
static void fail(void *context, InkBytes message) { print(message); }
// Programs here only post text, which comes after a byte for its type and its length in groups of 7 bits.
static int32_t post(void *context, InkBytes message) {
  uint32_t start = 1;
  while (message.data[start++] & 0x80);
  print((InkBytes){ message.data + start, message.length - start });
  return INK_OK;
}
static double now(void *context) { return 0; }

int main(int argc, char **argv) {
  const InkProgram *program = load(argv[1]);
  const InkHostCalls calls = { .error = error, .fail = fail, .post = post, .now = now };
  const InkHost host = { .stopped = &stopped, .calls = &calls };
  // Each entry runs, as the app, its worker and its overlay do.
  for (uint32_t entry = INK_APP; entry <= INK_OVERLAY; entry++) if (program->entries >> entry & 1) {
    InkInstance *instance = program->create(&host, entry);
    if (program->start(instance) != INK_FAILED) while (program->run_jobs(instance, 1000) == INK_PENDING);
    program->stop(instance);
  }
  return 0;
}
