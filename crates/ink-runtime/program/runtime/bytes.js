// Byte payloads. Only a program that posts them can receive any, in the reply.
import { check } from 'node:internal/ink/host';
import { write, discard } from 'node:internal/ink/values';
import { hook, ALLOCATE } from 'node:internal/ink/core';

hook(ALLOCATE, length => new Uint8Array(length));

export const __inkPostBytes = (message, bytes) => {
  if (!(bytes instanceof Uint8Array)) throw new TypeError("Expected Uint8Array");
  let status = 0;
  const length = bytes.length;
  const mark = write(message);
  Porffor.c`${status} = ink_post_bytes((size_t)porf_jv_val(${mark}), porf_jv_ptr(${bytes}), (u32)porf_jv_val(${length}));`;
  discard(mark);
  check(status);
};
