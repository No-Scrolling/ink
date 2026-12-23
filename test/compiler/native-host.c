// The least a compiled program needs of its host: prints the first message it posts.
#include <stdio.h>
#include <stdlib.h>
#include "ink_program.h"

extern const InkProgram ink_program_test;

static const uint8_t stopped;
static InkBytes error(void *context) { return (InkBytes){ 0 }; }
static void fail(void *context, InkBytes message) { fprintf(stderr, "%.*s\n", (int)message.length, message.data); }
static int32_t post(void *context, InkBytes message) { fwrite(message.data, 1, message.length, stdout); return INK_OK; }
static double now(void *context) { return 0; }

int main(void) {
  const InkHostCalls calls = { .error = error, .fail = fail, .post = post, .now = now };
  const InkHost host = { .stopped = &stopped, .calls = &calls };
  InkInstance *instance = ink_program_test.create(&host, INK_APP);
  if (ink_program_test.start(instance) == INK_FAILED) return 1;
  for (int32_t state = INK_PENDING; state != INK_DONE;) if ((state = ink_program_test.run_jobs(instance, 1000)) == INK_FAILED) return 1;
  ink_program_test.stop(instance);
  return 0;
}
