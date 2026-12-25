// Async generators, and loops that wait for each value.

//= ASYNC_GENERATOR_FUNCTION.prototype PROTO_ASYNC_GENERATOR
//= ASYNC_GENERATOR_FUNCTION[Symbol.toStringTag] "AsyncGeneratorFunction"
//= ASYNC_GENERATOR[Symbol.toStringTag] "AsyncGenerator"

// For a coroutine of an async generator: whether it stopped at a `yield`, not at an `await`, and whether
// `return` was called after its end, whose value is still being waited for.
enum { CO_ASYNC_GENERATOR = 1, CO_YIELDED = 2, CO_RETURNING = 4 };

// A call of `next`, `throw` or `return` that has no answer yet: a vector, in a list that starts at the
// coroutine's `promise`.
typedef struct Request { Cell cell; Value next, promise, sent, mode; } Request;
#define REQUEST_VALUES 4

static Value start_async_generator(Function* f, Value self, u32 argc, const Value* argv) {
  return generator_new(f, self, argc, argv, PROTO_ASYNC_GENERATOR, CO_ASYNC_GENERATOR);
}

static void answer_request(Coroutine* co, bool reject, Value v, bool done) {
  const Request* r = pointer(co->promise);
  co->promise = r->next;
  if (reject) promise_reject(r->promise, v); else promise_resolve(r->promise, iterator_result(v, done));
}

static Value generator_returned(Function* f, Value self, u32 argc, const Value* argv) {
  Coroutine* co = pointer(f->captured[0]);
  co->cell.flags &= ~CO_RETURNING;
  answer_request(co, f->captured[1] == JS_TRUE, argv[0], true);
  next_request(co);
  return UNDEFINED;
}
static const FunctionInfo returned_info = { generator_returned, 0, 1, 1, 0 };

// Takes the next request if the generator can. Returns whether its body ran.
static bool next_request(Coroutine* co) {
  while (!is_undefined(co->promise) && !(co->cell.flags & CO_RETURNING) && (co->state != CO_SUSPENDED || co->cell.flags & CO_YIELDED) && co->state != CO_RUNNING) {
    const Request* r = pointer(co->promise);
    const u32 mode = to_double(r->mode);
    if (co->state == CO_NEW && mode != MODE_NEXT) co->state = CO_DONE;
    if (co->state < CO_DONE) {
      co->cell.flags &= ~CO_YIELDED;
      coroutine_resume(co, r->sent, mode);
      return true;
    }
    if (mode == MODE_RETURN) {
      Try frame;
      if (js_try(&frame) == 0) {
        const Value promise = promise_of(r->sent);
        Value both[2];
        for (int i = 0; i < 2; i++) { both[i] = closure_new(&returned_info, 2); FUNCTION(both[i])->captured[0] = object(co); FUNCTION(both[i])->captured[1] = boolean(i); }
        co->cell.flags |= CO_RETURNING;
        promise_react(promise, UNDEFINED, UNDEFINED, UNDEFINED, both[0], both[1]);
        js_leave(&frame);
      } else answer_request(co, true, S->exception, true);
    } else answer_request(co, mode == MODE_THROW, mode == MODE_THROW ? r->sent : UNDEFINED, true);
  }
  return false;
}

// Goes on after the body stopped.
static void async_generator_step(Coroutine* co) {
  do {
    if (co->state == CO_SUSPENDED) {
      if (!(co->cell.flags & CO_YIELDED)) return;
      answer_request(co, false, co->sent, false);
    } else {
      const bool failed = co->state == CO_FAILED;
      co->state = CO_DONE;
      answer_request(co, failed, co->sent, true);
    }
  } while (next_request(co));
}

static Value async_generator_call(Value self, Value sent, enum Mode mode) {
  const Value promise = promise_new();
  Coroutine* co = is_kind(self, K_GENERATOR) ? ((Generator*)OBJ(self))->co : NULL;
  if (!co || !(co->cell.flags & CO_ASYNC_GENERATOR)) {
    promise_reject(promise, error_new(PROTO_TYPE_ERROR, str_latin("next method called on incompatible receiver", 43)));
    return promise;
  }
  Request* r = (Request*)vector_new(REQUEST_VALUES);
  r->next = UNDEFINED;
  r->promise = promise; r->sent = sent; r->mode = integer(mode);
  Value* link = &co->promise;
  while (!is_undefined(*link)) link = &((Request*)pointer(*link))->next;
  *link = object(r);
  if (next_request(co)) async_generator_step(co);
  return promise;
}
//: ASYNC_GENERATOR.next(1) O
static Value async_generator_next(Function* f, Value self, u32 argc, const Value* argv) { return async_generator_call(self, argv[0], MODE_NEXT); }
//: ASYNC_GENERATOR.throw(1) O
static Value async_generator_throw(Function* f, Value self, u32 argc, const Value* argv) { return async_generator_call(self, argv[0], MODE_THROW); }
//: ASYNC_GENERATOR.return(1) O
static Value async_generator_return(Function* f, Value self, u32 argc, const Value* argv) { return async_generator_call(self, argv[0], MODE_RETURN); }

//: ASYNC_ITERATOR[Symbol.asyncIterator](0) O
static Value async_iterator_self(Function* f, Value self, u32 argc, const Value* argv) { return self; }

// Gives out `*v`, then sets it to what the generator is resumed with.
static enum Mode give_out(Value* v) {
  Coroutine* co = S->running;
  co->cell.flags |= CO_YIELDED;
  co->sent = *v;
  co->state = CO_SUSPENDED;
  suspend(co);
  *v = co->sent;
  if (co->mode != MODE_RETURN) return co->mode;
  Try frame;
  if (js_try(&frame)) { *v = S->exception; return MODE_THROW; }
  *v = js_await(*v);
  js_leave(&frame);
  return MODE_RETURN;
}
__attribute__((noreturn)) static void leave_generator(Value v) { S->running->returned = v; js_throw(RETURNING); }

static Value js_yield_async(Value v) {
  v = js_await(v);
  const enum Mode mode = give_out(&v);
  if (mode == MODE_THROW) js_throw(v);
  if (mode == MODE_RETURN) leave_generator(v);
  return v;
}

// Stops once the parameters have their values.
static void js_ready_async(void) {
  Value v = UNDEFINED;
  const enum Mode mode = give_out(&v);
  if (mode == MODE_THROW) js_throw(v);
  if (mode == MODE_RETURN) leave_generator(v);
}

static Value await_object(Value v) {
  v = js_await(v);
  if (!is_object(v)) js_type_error("Iterator result is not an object");
  return v;
}

static Value js_yield_all_async(Value iterable) {
  Iterator it;
  open_async(&it, iterable);
  Value sent = UNDEFINED;
  enum Mode mode = MODE_NEXT;
  for (;;) {
    Value result;
    if (mode == MODE_NEXT) result = js_call1(it.next, it.source, sent);
    else {
      const Value method = js_get(it.source, mode == MODE_THROW ? A_throw : A_return);
      if (is_nullish(method)) {
        if (mode == MODE_RETURN) leave_generator(js_await(sent));
        const Value close = js_get(it.source, A_return);
        if (!is_nullish(close)) await_object(js_call0(close, it.source));
        js_type_error("The iterator does not provide a 'throw' method");
      }
      result = js_call1(method, it.source, sent);
    }
    result = await_object(result);
    const bool done = js_truthy(js_get(result, A_done));
    sent = js_get(result, A_value);
    if (done) { if (mode == MODE_RETURN) leave_generator(sent); return sent; }
    mode = give_out(&sent);
  }
}

// Reads a list whose iterator does not wait, waiting for each of its values. Nothing but the runtime sees
// this iterator: a box around the other one and its `next`.

static Value unwrap_value(Function* f, Value self, u32 argc, const Value* argv) { return iterator_result(argv[0], f->captured[0] == JS_TRUE); }
static const FunctionInfo unwrap_info = { unwrap_value, 0, 1, 1, 0 };
static Value close_and_throw(Function* f, Value self, u32 argc, const Value* argv) {
  Iterator it = { .source = f->captured[0] };
  open_iterator(&it);
  js_throw(argv[0]);
}
static const FunctionInfo close_info = { close_and_throw, 0, 1, 1, 0 };

static Value from_sync(Value self, enum Mode mode, u32 argc, const Value* argv) {
  const Vector* held = pointer(((Boxed*)OBJ(self))->value);
  const Value source = held->items[0], promise = promise_new();
  Try frame;
  if (js_try(&frame)) { promise_reject(promise, S->exception); return promise; }
  Value method = held->items[1];
  if (mode != MODE_NEXT) {
    method = js_get(source, mode == MODE_THROW ? A_throw : A_return);
    if (is_nullish(method)) {
      if (mode == MODE_RETURN) { promise_resolve(promise, iterator_result(argv[0], true)); js_leave(&frame); return promise; }
      Iterator it = { .source = source };
      open_iterator(&it);
      js_close(&it);
      js_type_error("The iterator does not provide a 'throw' method");
    }
  }
  const Value result = js_call(method, source, argc ? 1 : 0, argv);
  if (!is_object(result)) js_type_error("Iterator result is not an object");
  const bool done = js_truthy(js_get(result, A_done)), closes = !done && mode != MODE_RETURN;
  const Value v = js_get(result, A_value);
  Iterator it = { .source = source };
  if (closes) open_iterator(&it);
  const Value waited = promise_of(v);
  if (closes) end_iterator(&it);
  const Value unwrap = closure_new(&unwrap_info, 1);
  FUNCTION(unwrap)->captured[0] = boolean(done);
  Value close = UNDEFINED;
  if (closes) { close = closure_new(&close_info, 1); FUNCTION(close)->captured[0] = source; }
  promise_react(waited, promise, UNDEFINED, UNDEFINED, unwrap, close);
  js_leave(&frame);
  return promise;
}
//: FROM_SYNC.next(1) O
static Value from_sync_next(Function* f, Value self, u32 argc, const Value* argv) { return from_sync(self, MODE_NEXT, argc, argv); }
//: FROM_SYNC.throw(1) O
static Value from_sync_throw(Function* f, Value self, u32 argc, const Value* argv) { return from_sync(self, MODE_THROW, argc, argv); }
//: FROM_SYNC.return(1) O
static Value from_sync_return(Function* f, Value self, u32 argc, const Value* argv) { return from_sync(self, MODE_RETURN, argc, argv); }

static void open_async(Iterator* it, Value iterable) {
  Value method = js_get(iterable, SYM_asyncIterator);
  const bool waits = !is_nullish(method);
  if (!waits) method = js_get(iterable, SYM_iterator);
  open_async_with(it, iterable, method, waits);
}
// The same for a method that is already read: of `Symbol.asyncIterator` if it `waits`.
static void open_async_with(Iterator* it, Value iterable, Value method, bool waits) {
  if (!is_callable(method)) js_type_error("Object is not async iterable");
  it->source = js_call0(method, iterable);
  if (!is_object(it->source)) js_type_error("Result of the Symbol.asyncIterator method is not an object");
  it->next = js_get(it->source, A_next);
  it->index = ITERATES_ASYNC;
  if (waits) return;
  Vector* held = vector_new(2);
  held->items[0] = it->source; held->items[1] = it->next;
  Boxed* box = (Boxed*)object_alloc(sizeof(Boxed), K_BOXED, PROTO_FROM_SYNC);
  box->value = object(held);
  it->source = object(box);
  it->next = js_get(it->source, A_next);
}

static void js_iterate_async(Iterator* it, Value iterable) { open_async(it, iterable); open_iterator(it); }

static Value js_step_async(Iterator* it) {
  end_iterator(it);
  const Value result = await_object(js_call0(it->next, it->source));
  if (js_truthy(js_get(result, A_done))) return HOLE;
  const Value v = js_get(result, A_value);
  open_iterator(it);
  return v;
}
