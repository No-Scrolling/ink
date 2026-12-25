// Runs the pattern compiler of the native runtime on its own, for native-regexp.test.ts. Each line of
// input is the flags, a tab and the pattern's UTF-16 units in hexadecimal.
#include <setjmp.h>
// The compiler writes these for each program.
#define GLOBAL_COUNT 0
#define STRING_COUNT 0
#define SITE_COUNT 0
#include "ink.h"

static jmp_buf rejected;
#define BLOCK_BYTES 65536u
static bool has_room(size_t bytes) { return true; }
static void* gc_alloc(size_t bytes, enum Kind kind) { return calloc(1, bytes); }
static void* gc_replace(size_t bytes, enum Kind kind, const void* old) { return calloc(1, bytes); }
static void die(const char* message) { puts(message); exit(1); }
static void js_poll(void) {}
static void js_enter(void) {}
static void build_text(Builder* b, const char* text) {}
static Str* build_end(Builder* b) { return NULL; }
static _Noreturn void throw_text(enum Proto type, Str* message) { longjmp(rejected, 1); }
static _Noreturn void js_error(enum Proto type, const char* message) { longjmp(rejected, 1); }
static u32 str_point(const Str* s, u32* at) {
  const u32 unit = str_at(s, (*at)++);
  if ((unit & 0xfc00) != 0xd800 || *at >= s->cell.length || (str_at(s, *at) & 0xfc00) != 0xdc00) return unit;
  return 0x10000 + ((unit & 0x3ff) << 10) + (str_at(s, (*at)++) & 0x3ff);
}

static u32 re_fold(u32 c, bool unicode);
#include "regexp-match.c"
#include "regexp-compile.c"

static Str* units(const char* hex) {
  const size_t length = strlen(hex) / 4;
  Str* s = calloc(1, sizeof(Str) + length * 2);
  s->cell.length = length;
  s->cell.flags = STR_WIDE;
  for (size_t i = 0; i < length; i++) { unsigned unit; sscanf(hex + i * 4, "%4x", &unit); ((u16*)s->chars)[i] = unit; }
  return s;
}

int main(void) {
  static char line[1 << 20];
  while (fgets(line, sizeof line, stdin)) {
    line[strcspn(line, "\n")] = 0;
    char* pattern = strchr(line, '\t');
    *pattern++ = 0;
    Str* flags = calloc(1, sizeof(Str) + 16);
    flags->cell.length = strlen(line);
    memcpy(flags->chars, line, flags->cell.length);
    if (setjmp(rejected)) { puts("rejected"); continue; }
    const Bytes* program = re_compile(units(pattern), flags);
    for (u32 i = 0; i < program->cell.length / 4; i++) printf("%u ", ((const u32*)program->bytes)[i]);
    puts("");
  }
}
