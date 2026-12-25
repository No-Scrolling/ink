// The least a compiled program needs of its host: prints each message it posts. Given a length, it also sends the
// program texts that long: an answer to call 1, one to call 2, some news, and a short message to end with. Given
// a second number, it starts and stops the program that many times.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "ink_program.h"

extern const InkProgram ink_program_test;

static const uint8_t stopped;
static InkBytes error(void *context) { return (InkBytes){ 0 }; }
static void fail(void *context, InkBytes message) { fprintf(stderr, "%.*s\n", (int)message.length, message.data); }
static int32_t post(void *context, InkBytes message) { fwrite(message.data, 1, message.length, stdout); return INK_OK; }
static double now(void *context) { return 0; }

// An object with a `type`, perhaps an `id`, and perhaps a `value`, as ../../crates/ink-runtime/program/README.md describes.
static InkBytes object(const char *type, int id, InkBytes value) {
  uint8_t *data = malloc(value.length + 64), *at = data;
  at += sprintf((char *)at, "\x09\x05type\x07%c%s", (char)strlen(type), type);
  if (id) at += sprintf((char *)at, "\x03id\x04%c", (char)id);
  if (value.length) {
    at += sprintf((char *)at, "\x06value\x07");
    for (size_t left = value.length; left; left >>= 7) *at++ = (left & 127) | (left > 127 ? 128 : 0);
    memcpy(at, value.data, value.length);
    at += value.length;
  }
  *at++ = 0;
  return (InkBytes){ data, at - data };
}

static int send(InkInstance *instance, size_t length) {
  uint8_t *data = malloc(length);
  memset(data, 'a', length);
  const InkBytes text = { data, length };
  return ink_program_test.resolve(instance, 1, &text, NULL, NULL, -1) == INK_FAILED
    || ink_program_test.receive(instance, object("result", 2, text), &text) == INK_FAILED
    || ink_program_test.receive(instance, object("news", 0, text), NULL) == INK_FAILED
    || ink_program_test.receive(instance, object("end", 0, (InkBytes){ 0 }), NULL) == INK_FAILED;
}

static int run(const InkHost *host, size_t length) {
  InkInstance *instance = ink_program_test.create(host, INK_APP);
  if (ink_program_test.start(instance) == INK_FAILED) return 1;
  if (length && send(instance, length)) return 1;
  for (int32_t state = INK_PENDING; state != INK_DONE;) if ((state = ink_program_test.run_jobs(instance, 1000)) == INK_FAILED) return 1;
  ink_program_test.stop(instance);
  return 0;
}

int main(int argc, char **argv) {
  const InkHostCalls calls = { .error = error, .fail = fail, .post = post, .now = now };
  const InkHost host = { .stopped = &stopped, .calls = &calls };
  for (int left = argc > 2 ? atoi(argv[2]) : 1; left; left--) if (run(&host, argc > 1 ? atol(argv[1]) : 0)) return 1;
  return 0;
}
