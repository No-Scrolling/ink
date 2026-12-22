// Precedes Porffor's output. INK_PROGRAM is the program's name.
#include <math.h>
#include <pthread.h>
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

// The running instance. Its variables are offsets from `ink_state`, and `porf_mem` is its heap. The
// host's C is compiled with these registers reserved, and calls into it keep them.
#if defined(__aarch64__)
register char* ink_state __asm__("x28");
register uint8_t* porf_mem __asm__("x27");
// For an assignment which must outlast its function. See `ink_bound`.
#define INK_SET_MEM(mem) __asm__ volatile("mov x27, %0" : : "r"(mem) : "memory")
#else
static __thread char* ink_state;
static __thread uint8_t* porf_mem;
#define INK_SET_MEM(mem) (porf_mem = (mem))
#endif
#define INK_STATE ink_state
static size_t ink_state_size(void);
static void ink_state_initialise(void);

// A call may not use the stack below this. The host ends a program from another thread by raising
// it above every address, so one check in each function and loop covers both.
static uintptr_t ink_stack_limit;
// The instance's heap, kept while no call has it in `porf_mem`.
static uint8_t* ink_mem;
#define PORF_MAP(mem) do { ink_mem = (mem); INK_SET_MEM(ink_mem); } while (0)
// Which bundle the instance evaluates.
static uint32_t ink_entry;
// Becomes 1 when the host stops the program.
static const uint8_t* ink_stopped;

__attribute__((noreturn)) static void ink_stack_overflow(void);
// Every function starts with this, so a call would cost more than the check.
__attribute__((always_inline)) static inline void porf_stack_check(void) {
  if (__builtin_expect((uintptr_t)__builtin_frame_address(0) < __atomic_load_n(&ink_stack_limit, __ATOMIC_RELAXED), 0)) ink_stack_overflow();
}
__attribute__((always_inline)) static inline void porf_interrupt_check(void) { porf_stack_check(); }

// Porffor reports what it cannot recover from on stderr, then ends the process. A program
// instead fails the call in progress.
static char ink_message[512];
__attribute__((noreturn)) static void ink_die(void);
#define exit(status) ink_die()
#define abort() ink_die()
#undef fprintf
#define fprintf(stream, ...) ((void)snprintf(ink_message, sizeof ink_message, __VA_ARGS__))
