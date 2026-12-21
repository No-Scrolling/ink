import { __inkSchedule, __inkCancelTimer, __inkNow, __inkPost } from 'node:internal/ink/host';
import { hook, FIRE_TIMER } from 'node:internal/ink/core';

const timers = new Map();
let nextTimer = 1;

function schedule(callback, delay, repeat, args) {
  if (typeof callback !== "function") throw new TypeError("Expected a timer callback");
  const milliseconds = Math.max(0, Math.min(Number(delay) || 0, 2147483647));
  const id = nextTimer++;
  if (nextTimer > 4294967295) nextTimer = 1;
  timers.set(id, { callback, milliseconds, repeat, args });
  __inkSchedule(id, milliseconds);
  return id;
}

export const setTimeout = (callback, delay = 0, ...args) => schedule(callback, delay, false, args);
export const setInterval = (callback, delay = 0, ...args) => schedule(callback, delay, true, args);
export const clearTimeout = id => {
  id = Number(id);
  if (timers.delete(id)) __inkCancelTimer(id);
};
export const clearInterval = clearTimeout;

hook(FIRE_TIMER, id => {
  const timer = timers.get(id);
  if (!timer) return;
  if (!timer.repeat) timers.delete(id);
  try {
    Reflect.apply(timer.callback, timer, timer.args);
  } finally {
    if (timer.repeat && timers.has(id)) __inkSchedule(id, Math.max(1, timer.milliseconds));
  }
});

export const queueMicrotask = callback => {
  if (typeof callback !== "function") throw new TypeError("Expected a microtask callback");
  Promise.resolve().then(callback);
};

export const performance = { now: __inkNow, timeOrigin: Date.now() };

export const console = Object.fromEntries(["log", "info", "warn", "error", "debug"].map(level => [
  level,
  (...values) => __inkPost(JSON.stringify({ type: "log", level, message: values.map(String).join(" ") })),
]));
