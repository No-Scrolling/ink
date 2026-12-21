// Precedes Porffor's output. INK_PROGRAM is the program's name.
#include <math.h>
#include <setjmp.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <dirent.h>
#include <sys/mman.h>
#include <sys/random.h>
#include <sys/stat.h>
#include <sys/wait.h>
#ifdef __ANDROID__
#include <malloc.h>
#endif
#ifdef __APPLE__
#include <mach-o/dyld.h>
#include <mach-o/loader.h>
#endif

// The most a program's heap may hold, so a runaway app fails instead of exhausting the phone.
#define PORF_LIBRARY
#define PORF_HEAP_LIMIT (128ull << 20)
#define INK_STACK_BYTES (1024u * 1024u)

static char* ink_stack_limit;
static void ink_stack_overflow(void);
#ifdef INK_INTERRUPTIBLE
// The host sets this from another thread. Loops and function calls end the program once it is set.
static const uint8_t* ink_stopped;
__attribute__((noreturn)) static void ink_interrupt(void);
__attribute__((always_inline)) static inline void porf_interrupt_check(void) {
  if (__builtin_expect(__atomic_load_n(ink_stopped, __ATOMIC_RELAXED), 0)) ink_interrupt();
}
#endif
// Every function starts with this, so a call would cost more than the check.
__attribute__((always_inline)) static inline void porf_stack_check(void) {
#ifdef INK_INTERRUPTIBLE
  porf_interrupt_check();
#endif
  if (__builtin_expect((char*)__builtin_frame_address(0) < ink_stack_limit, 0)) ink_stack_overflow();
}

// Porffor reports what it cannot recover from on stderr, then ends the process. A program
// instead fails the call in progress.
static char ink_message[512];
__attribute__((noreturn)) static void ink_die(void);
#define exit(status) ink_die()
#define abort() ink_die()
#undef fprintf
#define fprintf(stream, ...) ((void)snprintf(ink_message, sizeof ink_message, __VA_ARGS__))
