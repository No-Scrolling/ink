// `using`, the stacks that dispose of resources, and the `dispose` methods of iterators.

// A stack of resources is an array that holds each one's value, method and way of calling it.
enum { USE_ADOPTED = 1, USE_AWAITED = 2, USE_IGNORED = 4 };

static void dispose_push(Value stack, Value value, Value method, u32 how) {
  array_push(ARR(stack), value);
  array_push(ARR(stack), method);
  array_push(ARR(stack), integer(how));
}

static void js_use(Value stack, Value v) {
  if (is_nullish(v)) return;
  if (!is_object(v)) js_type_error("A resource to dispose of must be an object");
  const Value method = js_get(v, SYM_dispose);
  if (!is_callable(method)) js_type_error("Object has no dispose method");
  dispose_push(stack, v, method, 0);
}

static void js_use_async(Value stack, Value v) {
  // Nothing to dispose of still takes a turn.
  if (is_nullish(v)) { dispose_push(stack, UNDEFINED, UNDEFINED, USE_AWAITED); return; }
  if (!is_object(v)) js_type_error("A resource to dispose of must be an object");
  u32 how = USE_AWAITED;
  Value method = js_get(v, SYM_asyncDispose);
  if (is_nullish(method)) { method = js_get(v, SYM_dispose); how = USE_IGNORED; }
  if (!is_callable(method)) js_type_error("Object has no dispose method");
  dispose_push(stack, v, method, how);
}

static Value add_suppressed(Value made, Value error, Value suppressed) {
  js_define(made, A_error, error, P_WRITABLE | P_CONFIGURABLE);
  js_define(made, A_suppressed, suppressed, P_WRITABLE | P_CONFIGURABLE);
  return made;
}
// The error to go on with after another one. Returning from a generator is no error to keep.
static Value dispose_failed(Value before) {
  if (before == HOLE || before == RETURNING) return S->exception;  //? GENERATOR ASYNC_GENERATOR
  if (before == HOLE) return S->exception;
  return add_suppressed(error_new(PROTO_SUPPRESSED_ERROR, NULL), S->exception, before);
}

// Disposes of everything, newest first, and returns the error to throw, or HOLE. `error` is the one
// that is already on its way, and `wait` is `js_await` for a stack that can wait.
static Value dispose_all(Value stack, Value error, Value (*wait)(Value)) {
  bool owed = false, waited = false;
  Array* all = ARR(stack);
  Try frame;
  while (all->obj.cell.length) {
    const u32 at = all->obj.cell.length -= 3;
    const Value value = all->items->items[at], method = all->items->items[at + 1];
    const u32 how = to_double(all->items->items[at + 2]);
    if (!(how & (USE_AWAITED | USE_IGNORED)) && owed && !waited) { wait(UNDEFINED); owed = false; }
    if (how == USE_AWAITED && is_undefined(method) && is_undefined(value)) { owed = true; continue; }
    if (js_try(&frame) == 0) {
      const Value result = how & USE_ADOPTED ? js_call1(method, UNDEFINED, value) : js_call(method, value, 0, NULL);
      if (how & USE_AWAITED) { waited = true; wait(result); }
      js_leave(&frame);
    } else error = dispose_failed(error);
    // A method that does not return a promise is waited for all the same.
    if (how & USE_IGNORED) {
      waited = true;
      if (js_try(&frame) == 0) { wait(UNDEFINED); js_leave(&frame); }
      else error = dispose_failed(error);
    }
  }
  if (owed && !waited) wait(UNDEFINED);
  return error;
}

// The end of a block with `using`.
static void js_dispose(Value stack, Value error, Value (*wait)(Value)) {
  error = dispose_all(stack, error, wait);
  if (error != HOLE) js_throw(error);
}

//: new SuppressedError(3) SUPPRESSED_ERROR
static Value error_suppressed(Function* f, Value self, u32 argc, const Value* argv) {
  return add_suppressed(error_construct(PROTO_SUPPRESSED_ERROR, argv[2], UNDEFINED), argv[0], argv[1]);
}
//= SuppressedError.prototype.name "SuppressedError"
//= SuppressedError.prototype.message ""

//= Symbol.dispose @dispose
//= Symbol.asyncDispose @asyncDispose

// A `DisposableStack` or `AsyncDisposableStack` holds its resources until it is disposed of, when `at` is set.
static Value disposable_new(u32 type, enum Proto proto, Value target) {
  Iter* made = iter_new(type, 1, proto);
  made->values[0] = js_array(0, NULL);
  if (!is_undefined(target)) made->obj.shape = shape_for(target, proto);
  return object(made);
}
static Iter* open_stack(Value self, u32 type) {
  Iter* stack = iter_of(self, type);
  if (stack->at) js_error(PROTO_REFERENCE_ERROR, "The stack is already disposed of");
  return stack;
}
static Value stack_adopt(Value self, u32 type, const Value* argv, u32 how) {
  Iter* stack = open_stack(self, type);
  if (!is_callable(argv[1])) not_callable(argv[1], 0);
  dispose_push(stack->values[0], argv[0], argv[1], how | USE_ADOPTED);
  return argv[0];
}
static Value stack_defer(Value self, u32 type, Value method, u32 how) {
  Iter* stack = open_stack(self, type);
  if (!is_callable(method)) not_callable(method, 0);
  dispose_push(stack->values[0], UNDEFINED, method, how);
  return UNDEFINED;
}
static Value stack_move(Value self, u32 type, enum Proto proto) {
  Iter* stack = open_stack(self, type);
  const Value moved = disposable_new(type, proto, UNDEFINED);
  ((Iter*)OBJ(moved))->values[0] = stack->values[0];
  stack->values[0] = js_array(0, NULL);
  stack->at = 1;
  return moved;
}

//: new DisposableStack(0) DISPOSABLE_STACK
static Value disposable_stack(Function* f, Value self, u32 argc, const Value* argv) {
  if (self != HOLE) js_type_error("DisposableStack requires new");
  return disposable_new(IT_DISPOSABLE, PROTO_DISPOSABLE_STACK, js_take_new_target());
}
//: DisposableStack.prototype.dispose(0) U
//: DisposableStack.prototype[Symbol.dispose](0) U
static Value stack_dispose(Function* f, Value self, u32 argc, const Value* argv) {
  Iter* stack = iter_of(self, IT_DISPOSABLE);
  if (stack->at) return UNDEFINED;
  stack->at = 1;
  js_dispose(stack->values[0], HOLE, NULL);
  return UNDEFINED;
}
//: get DisposableStack.prototype.disposed(0) B
static Value stack_disposed(Function* f, Value self, u32 argc, const Value* argv) { return boolean(iter_of(self, IT_DISPOSABLE)->at); }
//: DisposableStack.prototype.use(1) *
static Value stack_use(Function* f, Value self, u32 argc, const Value* argv) {
  js_use(open_stack(self, IT_DISPOSABLE)->values[0], argv[0]);
  return argv[0];
}
//: DisposableStack.prototype.adopt(2) *
static Value stack_adopt_sync(Function* f, Value self, u32 argc, const Value* argv) { return stack_adopt(self, IT_DISPOSABLE, argv, 0); }
//: DisposableStack.prototype.defer(1) U
static Value stack_defer_sync(Function* f, Value self, u32 argc, const Value* argv) { return stack_defer(self, IT_DISPOSABLE, argv[0], 0); }
//: DisposableStack.prototype.move(0) O
static Value stack_move_sync(Function* f, Value self, u32 argc, const Value* argv) { return stack_move(self, IT_DISPOSABLE, PROTO_DISPOSABLE_STACK); }
//= DisposableStack.prototype.@toStringTag "DisposableStack"

//: new AsyncDisposableStack(0) ASYNC_DISPOSABLE_STACK
static Value async_stack(Function* f, Value self, u32 argc, const Value* argv) {
  if (self != HOLE) js_type_error("AsyncDisposableStack requires new");
  return disposable_new(IT_ASYNC_DISPOSABLE, PROTO_ASYNC_DISPOSABLE_STACK, js_take_new_target());
}
static Value async_stack_dispose_body(Function* f, Value self, u32 argc, const Value* argv) {
  Iter* stack = iter_of(self, IT_ASYNC_DISPOSABLE);
  if (stack->at) return UNDEFINED;
  stack->at = 1;
  js_dispose(stack->values[0], HOLE, js_await);
  return UNDEFINED;
}
// Runs a built-in function that waits, as an async function does: what it throws rejects its promise.
static Value run_async(const BodyInfo* body, Value self) { return start_async(FUNCTION(js_closure(&body->info, 0)), self, 0, NULL); }
static const BodyInfo async_stack_info = { { start_async, 0, 0, 0, F_ASYNC }, async_stack_dispose_body };
//: AsyncDisposableStack.prototype.disposeAsync(0) O
//: AsyncDisposableStack.prototype[Symbol.asyncDispose](0) O
static Value async_stack_dispose(Function* f, Value self, u32 argc, const Value* argv) { return run_async(&async_stack_info, self); }
//: get AsyncDisposableStack.prototype.disposed(0) B
static Value async_stack_disposed(Function* f, Value self, u32 argc, const Value* argv) { return boolean(iter_of(self, IT_ASYNC_DISPOSABLE)->at); }
//: AsyncDisposableStack.prototype.use(1) *
static Value async_stack_use(Function* f, Value self, u32 argc, const Value* argv) {
  js_use_async(open_stack(self, IT_ASYNC_DISPOSABLE)->values[0], argv[0]);
  return argv[0];
}
//: AsyncDisposableStack.prototype.adopt(2) *
static Value async_stack_adopt(Function* f, Value self, u32 argc, const Value* argv) { return stack_adopt(self, IT_ASYNC_DISPOSABLE, argv, USE_AWAITED); }
//: AsyncDisposableStack.prototype.defer(1) U
static Value async_stack_defer(Function* f, Value self, u32 argc, const Value* argv) { return stack_defer(self, IT_ASYNC_DISPOSABLE, argv[0], USE_AWAITED); }
//: AsyncDisposableStack.prototype.move(0) O
static Value async_stack_move(Function* f, Value self, u32 argc, const Value* argv) { return stack_move(self, IT_ASYNC_DISPOSABLE, PROTO_ASYNC_DISPOSABLE_STACK); }
//= AsyncDisposableStack.prototype.@toStringTag "AsyncDisposableStack"

//: Iterator.prototype[Symbol.dispose](0) U
static Value iterator_dispose(Function* f, Value self, u32 argc, const Value* argv) {
  const Value method = js_get(self, A_return);
  if (!is_nullish(method)) js_call0(method, self);
  return UNDEFINED;
}
static Value async_iterator_dispose_body(Function* f, Value self, u32 argc, const Value* argv) {
  const Value method = js_get(self, A_return);
  if (!is_nullish(method)) js_await(js_call0(method, self));
  return UNDEFINED;
}
static const BodyInfo async_iterator_info = { { start_async, 0, 0, 0, F_ASYNC }, async_iterator_dispose_body };
//: ASYNC_ITERATOR[Symbol.asyncDispose](0) O
static Value async_iterator_disposer(Function* f, Value self, u32 argc, const Value* argv) { return run_async(&async_iterator_info, self); }
