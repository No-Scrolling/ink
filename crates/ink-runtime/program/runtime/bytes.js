// Byte payloads. Only a program that posts them can receive any, in the reply.
import { check, string } from 'node:internal/ink/host';
import { hook, ALLOCATE } from 'node:internal/ink/core';

hook(ALLOCATE, length => new Uint8Array(length));

export const __inkPostBytes = (message, bytes) => {
  string(message);
  if (!(bytes instanceof Uint8Array)) throw new TypeError("Expected Uint8Array");
  let status = 0;
  const length = bytes.length;
  Porffor.c`${status} = ink_post_bytes(porf_jv_ptr(${message}), porf_jv_type(${message}), porf_jv_ptr(${bytes}), (u32)porf_jv_val(${length}));`;
  check(status);
};
