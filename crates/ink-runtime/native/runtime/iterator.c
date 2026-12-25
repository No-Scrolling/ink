// Sites of the runtime's own literals come before the program's.

// The `index` of an iterator whose results are promises.
#define ITERATES_ASYNC 0xffffffffu

// The iteration protocol, with a short way through arrays that have the usual iterator, and through
// built-in iterators, which then make no result object for each step.

static Iter* iter_new(u32 type, u32 count, enum Proto proto) {
  Iter* it = (Iter*)object_alloc(sizeof(Iter) + count * 8, K_ITERATOR, proto);
  it->obj.cell.length = count;
  it->type = type;
  for (u32 i = 0; i < count; i++) it->values[i] = UNDEFINED;
  return it;
}

static Iter* iter_of(Value v, u32 type) {
  if (!is_kind(v, K_ITERATOR) || ((Iter*)OBJ(v))->type != type) js_type_error("next method called on incompatible receiver");
  return (Iter*)OBJ(v);
}

static bool is_native(const Iterator* it, Code next, u32 type) {
  return is_kind(it->next, K_FUNCTION) && FUNCTION(it->next)->info->code == next && is_kind(it->source, K_ITERATOR) && ((Iter*)OBJ(it->source))->type == type;
}

static bool plain_iterable(Value v) {
  if (!has_length(v) && js_get(v, A_length) != integer(OBJ(v)->cell.length)) return false;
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
  Value own = 0;
  bool direct = false;
  if (is_native(it, array_iterator_next, IT_ARRAY)) { own = array_iterator_step((Iter*)OBJ(it->source)); direct = true; }  //? ARRAY_ITERATOR
  if (is_native(it, map_iterator_next, IT_MAP)) { own = table_iterator_step((Iter*)OBJ(it->source)); direct = true; }  //? MAP_ITERATOR
  if (is_native(it, set_iterator_next, IT_SET)) { own = table_iterator_step((Iter*)OBJ(it->source)); direct = true; }  //? SET_ITERATOR
  if (is_native(it, string_iterator_next, IT_STRING)) { own = string_next((Iter*)OBJ(it->source)); direct = true; }  //? STRING_ITERATOR
  if (direct) {
    if (own != HOLE) open_iterator(it);
    return own;
  }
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
  if (likely(it.next == HOLE && readable_array(iterable))) {
    Array* a = ARR(array);
    const u32 from = a->obj.cell.length;
    array_copy(a, ARR(iterable), 0, OBJ(iterable)->cell.length);
    for (u32 i = from; i < a->obj.cell.length; i++) if (a->items->items[i] == HOLE) a->items->items[i] = UNDEFINED;
    return;
  }
  for (Value v; (v = js_step(&it)) != HOLE;) array_push(ARR(array), v);
}

static Value iterator_result(Value value, bool done) {
  static const Small keys[] = { A_value, A_done };
  const Value result = object_of(SITE_RESULT, keys, 2);
  SLOT(result, 0) = value;
  SLOT(result, 1) = boolean(done);
  return result;
}
