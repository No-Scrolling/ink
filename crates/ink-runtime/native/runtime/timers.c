// Timers, `queueMicrotask`, `performance` and `console`.

// Timers are arrays of these, and then the arguments for the callback, in the array `S->timers`.
enum { TIMER_CALLBACK, TIMER_ID, TIMER_DELAY, TIMER_REPEATS, TIMER_ARGUMENTS };

static i32 timer_find(double id) {
  if (is_undefined(S->timers)) return -1;
  const Array* timers = ARR(S->timers);
  for (u32 i = 0; i < timers->obj.cell.length; i++) if (to_double(ARR(timers->items->items[i])->items->items[TIMER_ID]) == id) return i;
  return -1;
}
static void timer_remove(u32 index) {
  Array* timers = ARR(S->timers);
  timers->items->items[index] = timers->items->items[timers->obj.cell.length - 1];
  array_truncate(timers, timers->obj.cell.length - 1);
}

static Value timer_start(u32 argc, const Value* argv, bool repeats) {
  if (!is_callable(argv[0])) js_type_error("Expected a timer callback");
  const double wanted = is_undefined(argv[1]) ? 0 : js_number(argv[1]);
  const double delay = wanted >= 1 ? floor(js_min(wanted, 2147483647)) : 0;
  const Value timer = js_array(TIMER_ARGUMENTS, ((Value[]){ argv[0], number(++S->last_timer), number(delay), boolean(repeats) }));
  for (u32 i = 2; i < argc; i++) array_push(ARR(timer), argv[i]);
  if (is_undefined(S->timers)) S->timers = js_array(0, NULL);
  array_push(ARR(S->timers), timer);
  HOST(schedule, (u32)S->last_timer, (u32)delay);
  return number(S->last_timer);
}
static Value timer_stop(Value v) {
  const double id = js_number(v);
  const i32 index = timer_find(id);
  if (index < 0) return UNDEFINED;
  timer_remove(index);
  HOST(cancel, (u32)id);
  return UNDEFINED;
}
//: setTimeout(2) D
static Value set_timeout(Function* f, Value self, u32 argc, const Value* argv) { return timer_start(argc, argv, false); }
//: setInterval(2) D
static Value set_interval(Function* f, Value self, u32 argc, const Value* argv) { return timer_start(argc, argv, true); }
//: clearTimeout(1) U
static Value clear_timeout(Function* f, Value self, u32 argc, const Value* argv) { return timer_stop(argv[0]); }
//: clearInterval(1) U
static Value clear_interval(Function* f, Value self, u32 argc, const Value* argv) { return timer_stop(argv[0]); }

static void timer_fire(u32 id) {
  i32 index = timer_find(id);
  if (index < 0) return;
  const Value timer = ARR(S->timers)->items->items[index];
  const Array* a = ARR(timer);
  const bool repeats = a->items->items[TIMER_REPEATS] == JS_TRUE;
  if (!repeats) timer_remove(index);
  Try frame;
  const bool failed = js_try(&frame);
  if (!failed) { js_call(a->items->items[TIMER_CALLBACK], S->global, a->obj.cell.length - TIMER_ARGUMENTS, a->items->items + TIMER_ARGUMENTS); js_leave(&frame); }
  if (repeats && timer_find(id) >= 0) HOST(schedule, id, (u32)js_max(1, to_double(a->items->items[TIMER_DELAY])));
  if (failed) js_throw(S->exception);
}

//: queueMicrotask(1) U
static Value queue_microtask(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_callable(argv[0])) js_type_error("Expected a microtask callback");
  promise_react(promise_of(UNDEFINED), promise_new(), UNDEFINED, UNDEFINED, argv[0], UNDEFINED);
  return UNDEFINED;
}

//: performance.now(0) D
static Value performance_now(Function* f, Value self, u32 argc, const Value* argv) { return number(HOST_CALL(now)(S->host->context)); }
//: get performance.timeOrigin(0) D
static Value performance_origin(Function* f, Value self, u32 argc, const Value* argv) { return number(date_now_ms() - HOST_CALL(now)(S->host->context)); }

static Value console_write(Value level, u32 argc, const Value* argv) {
  Builder b = { 0 };
  for (u32 i = 0; i < argc; i++) { if (i) build_text(&b, " "); build_str(&b, js_string(argv[i])); }
  const Value message = js_plain();
  js_define(message, A_type, TEXT(log), P_PLAIN);
  js_define(message, A_level, level, P_PLAIN);
  js_define(message, A_message, string(build_end(&b)), P_PLAIN);
  host_check(HOST(post, take_message(write_message(message, write_sent))));
  return UNDEFINED;
}
//: console.log(0) U
static Value console_log(Function* f, Value self, u32 argc, const Value* argv) { return console_write(TEXT(log), argc, argv); }
//: console.info(0) U
static Value console_info(Function* f, Value self, u32 argc, const Value* argv) { return console_write(TEXT(info), argc, argv); }
//: console.warn(0) U
static Value console_warn(Function* f, Value self, u32 argc, const Value* argv) { return console_write(TEXT(warn), argc, argv); }
//: console.error(0) U
static Value console_error(Function* f, Value self, u32 argc, const Value* argv) { return console_write(TEXT(error), argc, argv); }
//: console.debug(0) U
static Value console_debug(Function* f, Value self, u32 argc, const Value* argv) { return console_write(TEXT(debug), argc, argv); }
