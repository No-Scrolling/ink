// The boundary between an app compiled to C and the Rust runtime.
// `src/program.rs` mirrors these declarations.
#ifndef INK_PROGRAM_H
#define INK_PROGRAM_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define INK_PROGRAM_ABI 8

// Borrowed for one call. Text is UTF-8 without a terminator, and messages are values in the binary
// form `README.md` describes.
typedef struct InkBytes {
  const uint8_t *data;
  size_t length;
} InkBytes;

// Text as a program holds it, borrowed for one call: UTF-16 units if `wide`, and otherwise Latin-1.
typedef struct InkText {
  const void *units;
  size_t length;
  bool wide;
} InkText;

// Host calls that can fail return the class of error to throw. Its message comes from `error`.
enum { INK_OK = 0, INK_ERROR = 1, INK_TYPE_ERROR = 2, INK_RANGE_ERROR = 3 };

// Program calls that run JavaScript return INK_FAILED after passing the reason to `fail`.
enum { INK_DONE = 0, INK_PENDING = 1, INK_FAILED = -1 };

// Implemented in Rust. No host call runs JavaScript or unwinds, so a program may
// throw with longjmp as soon as one returns. Each takes the host's `context`.
typedef struct InkHostCalls {
  InkBytes (*error)(void *context);
  void (*fail)(void *context, InkBytes message);
  // A React commit.
  int32_t (*commit)(void *context, InkBytes operations);
  int32_t (*post)(void *context, InkBytes message);
  int32_t (*post_bytes)(void *context, InkBytes message, InkBytes bytes);
  int32_t (*next_id)(void *context, double *id);
  void (*schedule)(void *context, uint32_t id, uint32_t delay);
  void (*cancel)(void *context, uint32_t id);
  double (*now)(void *context);
  // Parses `input` against an optional base when `operation` is 0, and otherwise sets that
  // component of the URL `base`. Null data means the URL or its base is invalid. The result
  // lives until the next host call.
  InkBytes (*url)(void *context, uint32_t operation, InkBytes input, const InkBytes *base);
  // Locale data and formatting, as `README.md` describes. Null data means that the platform has
  // none for this request. The result lives until the next host call.
  InkBytes (*intl)(void *context, uint32_t operation, InkBytes request, const InkBytes *value);
  // Answers a question about the language tag `tag`: for 0 its canonical form, or the default locale
  // if it is empty, and for 1 the tag itself. Null data means there is no such locale. The result
  // lives until the next host call.
  InkBytes (*locale)(void *context, uint32_t question, InkBytes tag);
  // How the locale of `tag` orders text: the case that comes first, or `false`, then whether it ignores
  // punctuation, then its other orders. The result lives until the next host call.
  InkBytes (*orders)(void *context, InkBytes tag);
  // The number of a collator for a language tag, whose `-u-` part holds its options. It lives as
  // long as the instance.
  uint32_t (*collator)(void *context, InkBytes tag);
  // -1, 0 or 1, by the collator with that number. 0 is that of the default locale.
  int32_t (*compare)(void *context, uint32_t collator, const InkText *a, const InkText *b);
} InkHostCalls;

typedef struct InkHost {
  void *context;
  // Becomes 1 when the runtime is stopped, from any thread. Read it atomically.
  const uint8_t *stopped;
  // Null for a program compiled with INK_LINKED, which is in the same library as its host. It calls
  // `ink_host_<name>`, so that the linker leaves out what no program calls.
  const InkHostCalls *calls;
} InkHost;

// The bundles a program may hold. An instance evaluates one of them.
typedef enum InkEntry { INK_APP = 0, INK_WORKER = 1, INK_OVERLAY = 2 } InkEntry;

// One run of a program, with a heap and variables of its own.
typedef struct InkInstance InkInstance;

// Exported by each program as `ink_program_<name>`. Instances share nothing, so any number can run
// at once. Calls on one instance happen on the thread that created it, and never from inside a host
// call. Only `interrupt` comes from other threads.
typedef struct InkProgram {
  uint32_t abi;
  // A bit for each `InkEntry` the program holds.
  uint32_t entries;
  // Returns null if there is no memory for an instance. The host outlives the instance, and `entry`
  // is one the program holds.
  InkInstance *(*create)(const InkHost *host, uint32_t entry);
  // Evaluates the app, once.
  int32_t (*start)(InkInstance *instance);
  // Delivers a message. `bytes` is null when the message has no binary payload.
  int32_t (*receive)(InkInstance *instance, InkBytes message, const InkBytes *bytes);
  // Settles a native call. Null fields are undefined, and so is a negative `retryable`.
  int32_t (*resolve)(InkInstance *instance, double id, const InkBytes *value, const InkBytes *kind,
                     const InkBytes *message, int32_t retryable);
  int32_t (*fire_timer)(InkInstance *instance, uint32_t id);
  // Runs up to `limit` promise jobs. Returns INK_PENDING while more remain, and fails once the
  // queue is empty if a rejection was never handled.
  int32_t (*run_jobs)(InkInstance *instance, uint32_t limit);
  // Collects garbage when that is due and returns unused memory to the system. Returns the
  // milliseconds until it should be called again, or -1 when nothing is waiting.
  int64_t (*idle)(InkInstance *instance);
  // Collects everything now and returns unused memory to the system.
  void (*collect)(InkInstance *instance);
  // Ends the call in progress, even inside a loop that never yields, and fails every later one. The
  // host sets `stopped` first. Any thread may call this until `stop` is called.
  void (*interrupt)(InkInstance *instance);
  // Frees the instance and everything it holds.
  void (*stop)(InkInstance *instance);
} InkProgram;

#endif
