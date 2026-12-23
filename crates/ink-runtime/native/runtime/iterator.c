// Sites of the runtime's own literals come before the program's.
enum { SITE_RESULT, RUNTIME_SITES };

// The `index` of an iterator whose results are promises.
#define ITERATES_ASYNC 0xffffffffu

// The iteration protocol, with a short way through arrays that have the usual iterator.

static bool plain_iterable(Value v) {
  const Value method = get_slow(v, SYM_iterator, v, true);
  return is_builtin(method) ? builtins[(u32)method].code == array_values : is_kind(method, K_FUNCTION) && FUNCTION(method)->info->code == array_values;
}

static void open_iterator(Iterator* it) { it->done = false; it->up = S->iterators; S->iterators = it; }
static void end_iterator(Iterator* it) { it->done = true; S->iterators = it->up; }

static void js_iterate(Iterator* it, Value iterable) {
  it->index = 0;
  it->done = true;
  if (is_array(iterable) && plain_iterable(iterable)) { it->source = iterable; it->next = HOLE; return; }
  const Value method = js_get(iterable, SYM_iterator);
  if (!is_callable(method)) js_type_error("Object is not iterable");
  it->source = js_call0(method, iterable);
  if (!is_object(it->source)) js_type_error("Result of the Symbol.iterator method is not an object");
  it->next = js_get(it->source, A_next);
  open_iterator(it);
}

// The next value of an array pattern, which stays undefined once there are no more.
static Value js_next(Iterator* it) {
  if (it->done && it->next != HOLE) return UNDEFINED;
  const Value v = js_step(it);
  return v == HOLE ? UNDEFINED : v;
}
static Value js_rest_items(Iterator* it) {
  const Value rest = js_array(0, NULL);
  if (!it->done || it->next == HOLE) for (Value v; (v = js_step(it)) != HOLE;) array_push(ARR(rest), v);
  return rest;
}

static Value js_step(Iterator* it) {
  if (it->next == HOLE) {
    const Array* a = ARR(it->source);
    if (it->index >= a->obj.cell.length) return HOLE;
    const Value v = a->items->items[it->index++];
    return likely(v != HOLE) ? v : js_elem(it->source, number(it->index - 1));
  }
  // A step that throws has ended the iteration, so nothing closes it.
  end_iterator(it);
  const Value result = js_call0(it->next, it->source);
  if (!is_object(result)) js_type_error("Iterator result is not an object");
  if (js_truthy(js_get(result, A_done))) return HOLE;
  const Value v = js_get(result, A_value);
  open_iterator(it);
  return v;
}

static void js_close(Iterator* it) {
  if (it->done) return;
  end_iterator(it);
  const Value method = js_get(it->source, A_return);
  if (is_nullish(method)) return;
  Value result = js_call0(method, it->source);
  if (it->index == ITERATES_ASYNC) result = js_await(result);  //? ASYNC_ITERATOR
  if (!is_object(result)) js_type_error("Iterator result is not an object");
}

// Closes an iterator because of an exception, which wins over one from closing.
static void js_close_quietly(Iterator* it) {
  const Value exception = S->exception;
  end_iterator(it);
  it->done = false;
  Try frame;
  if (js_try(&frame) == 0) {
    const Value method = js_get(it->source, A_return);
    if (!is_nullish(method)) {
      const Value result = js_call0(method, it->source);
      if (it->index == ITERATES_ASYNC) js_await(result);  //? ASYNC_ITERATOR
    }
    js_leave(&frame);
  }
  S->exception = exception;
}

static void js_append_all(Value array, Value iterable) {
  Iterator it;
  js_iterate(&it, iterable);
  for (Value v; (v = js_step(&it)) != HOLE;) array_push(ARR(array), v);
}

static Value iterator_result(Value value, bool done) {
  static const Key keys[] = { A_value, A_done };
  const Value result = js_object(SITE_RESULT, keys, 2);
  SLOT(result, 0) = value;
  SLOT(result, 1) = boolean(done);
  return result;
}
