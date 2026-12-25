/// <reference path="../runtime.d.ts" />
export {};

// The bundler keeps this synchronous dependency uninitialised until first access.
declare function require(path: "./web-globals"): typeof import("./web-globals");

// Written as one string: the bundler counts a name written on its own as a use of that API.
const names = ("Blob File FormData ReadableStream WritableStream TransformStream " +
  "ByteLengthQueuingStrategy CountQueuingStrategy WebSocket MessageEvent " +
  "CloseEvent URL URLSearchParams fetch Headers Request Response").split(" ") as (keyof typeof import("./web-globals"))[];

for (const name of names) {
  Object.defineProperty(globalThis, name, {
    configurable: true,
    get() {
      const value = require("./web-globals")[name];
      Object.defineProperty(globalThis, name, { value, writable: true, configurable: true });
      return value;
    },
    set(value) {
      Object.defineProperty(globalThis, name, { value, writable: true, configurable: true });
    },
  });
}
