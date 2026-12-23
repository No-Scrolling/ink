// `Iterator` and the methods of its prototype.

//: new Iterator(0) ITERATOR
static Value iterator_construct(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = js_take_new_target();
  // Only a class that extends it can be constructed, so `new Iterator` has no target to give.
  if (self != HOLE || is_undefined(target)) js_type_error("Abstract class Iterator not directly constructable");
  return object(object_new(shape_for(target, PROTO_ITERATOR), 4));
}
//: get Iterator.prototype[Symbol.toStringTag](0) S
static Value iterator_tag(Function* f, Value self, u32 argc, const Value* argv) { return TEXT(Iterator); }
// An iterator can have a tag of its own, though the one it inherits never changes.
//: set Iterator.prototype[Symbol.toStringTag](1) U
static Value iterator_set_tag(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_object(self)) js_type_error("Receiver is not an object");
  if (self == S->protos[PROTO_ITERATOR]) read_only(SYM_toStringTag);
  js_define(self, SYM_toStringTag, argv[0], P_PLAIN);
  return UNDEFINED;
}

// `GetIteratorDirect` for an iterator that is open. A `next` that cannot be read does not close it.
static void direct_next(Iterator* it) {
  end_iterator(it);
  it->next = js_get(it->source, A_next);
  open_iterator(it);
}

static void iterator_open_on(Iterator* it, Value source) {
  if (!is_object(source)) js_type_error("Iterator method called on a value that is not an object");
  *it = (Iterator){ .source = source, .next = UNDEFINED };
  open_iterator(it);
}

enum { EAT_REDUCE, EAT_ARRAY, EAT_EACH, EAT_SOME, EAT_EVERY, EAT_FIND };

static Value consume(Value self, u32 argc, const Value* argv, u32 mode) {
  const Value call = argv[0];
  Iterator it;
  iterator_open_on(&it, self);
  if (mode != EAT_ARRAY && !is_callable(call)) not_callable(call, 0);
  direct_next(&it);
  double index = 0;
  Value total = UNDEFINED;
  if (mode == EAT_ARRAY) total = js_array(0, NULL);
  if (mode == EAT_REDUCE) {
    if (argc > 1) total = argv[1];
    else {
      total = js_step(&it);
      if (total == HOLE) js_type_error("Reduce of empty iterator with no initial value");
      index = 1;
    }
  }
  for (Value v; (v = js_step(&it)) != HOLE; index++) {
    if (mode == EAT_ARRAY) { array_push(ARR(total), v); continue; }
    if (mode == EAT_REDUCE) { total = js_call(call, UNDEFINED, 3, ARGUMENTS(total, v, number(index), UNDEFINED)); continue; }
    const Value result = call_short(call, UNDEFINED, 2, ARGUMENTS(v, number(index), UNDEFINED, UNDEFINED));
    if (mode == EAT_EACH || js_truthy(result) == (mode == EAT_EVERY)) continue;
    js_close(&it);
    return mode == EAT_FIND ? v : boolean(mode == EAT_SOME);
  }
  return mode == EAT_SOME ? JS_FALSE : mode == EAT_EVERY ? JS_TRUE : total;
}
//: Iterator.prototype.reduce(1) *
static Value iterator_reduce(Function* f, Value self, u32 argc, const Value* argv) { return consume(self, argc, argv, EAT_REDUCE); }
//: Iterator.prototype.toArray(0) A
static Value iterator_to_array(Function* f, Value self, u32 argc, const Value* argv) { return consume(self, argc, argv, EAT_ARRAY); }
//: Iterator.prototype.forEach(1) U
static Value iterator_for_each(Function* f, Value self, u32 argc, const Value* argv) { return consume(self, argc, argv, EAT_EACH); }
//: Iterator.prototype.some(1) B
static Value iterator_some(Function* f, Value self, u32 argc, const Value* argv) { return consume(self, argc, argv, EAT_SOME); }
//: Iterator.prototype.every(1) B
static Value iterator_every(Function* f, Value self, u32 argc, const Value* argv) { return consume(self, argc, argv, EAT_EVERY); }
//: Iterator.prototype.find(1) *
static Value iterator_find(Function* f, Value self, u32 argc, const Value* argv) { return consume(self, argc, argv, EAT_FIND); }

// The lazy methods make a helper. `at` says how far it has got, and `values` holds these.
enum { H_SOURCE, H_NEXT, H_CALL, H_INNER, H_INNER_NEXT, H_MODE, H_COUNT, H_VALUES };
enum { MAKE_MAP, MAKE_FILTER, MAKE_TAKE, MAKE_DROP, MAKE_FLAT };
enum { HELPER_NEW, HELPER_YIELDED, HELPER_RUNNING, HELPER_DONE };

static Value make_helper(Value self, Value argument, u32 mode) {
  Iterator it;
  iterator_open_on(&it, self);
  double limit = 0;
  if (mode == MAKE_TAKE || mode == MAKE_DROP) {
    const double wanted = js_number(argument);
    limit = trunc(wanted);
    if (isnan(wanted) || limit < 0 || (limit > 9007199254740991.0 && limit != INFINITY)) js_error(PROTO_RANGE_ERROR, "Invalid limit of an iterator helper");
  } else if (!is_callable(argument)) not_callable(argument, 0);
  direct_next(&it);
  end_iterator(&it);
  Iter* helper = iter_new(IT_HELPER, H_VALUES, PROTO_ITERATOR_HELPER);
  helper->values[H_SOURCE] = it.source;
  helper->values[H_NEXT] = it.next;
  helper->values[H_CALL] = argument;
  helper->values[H_MODE] = integer(mode);
  helper->values[H_COUNT] = number(mode == MAKE_TAKE || mode == MAKE_DROP ? limit : 0);
  return object(helper);
}
//: Iterator.prototype.map(1) O
static Value iterator_map(Function* f, Value self, u32 argc, const Value* argv) { return make_helper(self, argv[0], MAKE_MAP); }
//: Iterator.prototype.filter(1) O
static Value iterator_filter(Function* f, Value self, u32 argc, const Value* argv) { return make_helper(self, argv[0], MAKE_FILTER); }
//: Iterator.prototype.take(1) O
static Value iterator_take(Function* f, Value self, u32 argc, const Value* argv) { return make_helper(self, argv[0], MAKE_TAKE); }
//: Iterator.prototype.drop(1) O
static Value iterator_drop(Function* f, Value self, u32 argc, const Value* argv) { return make_helper(self, argv[0], MAKE_DROP); }
//: Iterator.prototype.flatMap(1) O
static Value iterator_flat_map(Function* f, Value self, u32 argc, const Value* argv) { return make_helper(self, argv[0], MAKE_FLAT); }

// The next value of a helper, or HOLE once it has none. A throw leaves it finished.
static Value helper_run(Iter* h) {
  const u32 mode = to_double(h->values[H_MODE]);
  Value* const values = h->values;
  Iterator source = { .source = values[H_SOURCE], .next = values[H_NEXT] };
  open_iterator(&source);
  double count = to_double(values[H_COUNT]);
  if (mode == MAKE_TAKE) {
    if (!count) { js_close(&source); return HOLE; }
    if (count != INFINITY) values[H_COUNT] = number(count - 1);
  }
  if (mode == MAKE_DROP) {
    for (; count > 0; count--) {
      if (js_step(&source) == HOLE) return HOLE;
    }
    values[H_COUNT] = integer(0);
  }
  for (;;) {
    if (!is_undefined(values[H_INNER])) {
      // The outer iterator is open below the inner one, so a throw from either closes it.
      Iterator inner = { .source = values[H_INNER], .next = values[H_INNER_NEXT] };
      open_iterator(&inner);
      const Value v = js_step(&inner);
      if (v != HOLE) { end_iterator(&inner); end_iterator(&source); return v; }
      values[H_INNER] = UNDEFINED;
    }
    Value v = js_step(&source);
    if (v == HOLE) return HOLE;
    if (mode == MAKE_TAKE || mode == MAKE_DROP) { end_iterator(&source); return v; }
    const Value result = call_short(values[H_CALL], UNDEFINED, 2, ARGUMENTS(v, number(count), UNDEFINED, UNDEFINED));
    values[H_COUNT] = number(++count);
    if (mode == MAKE_MAP) v = result;
    if (mode == MAKE_MAP || (mode == MAKE_FILTER && js_truthy(result))) { end_iterator(&source); return v; }
    if (mode != MAKE_FLAT) continue;
    if (!is_object(result)) js_type_error("The function of flatMap must return an iterable or an iterator");
    const Value method = js_get(result, SYM_iterator);
    const Value inner = is_nullish(method) ? result : js_call0(method, result);
    if (!is_object(inner)) js_type_error("The function of flatMap must return an iterable or an iterator");
    values[H_INNER_NEXT] = js_get(inner, A_next);
    values[H_INNER] = inner;
  }
}

static Iter* helper_of(Value v) {
  if (!is_kind(v, K_ITERATOR) || (((Iter*)OBJ(v))->type != IT_HELPER && ((Iter*)OBJ(v))->type != IT_WRAP)) js_type_error("Method called on incompatible receiver");
  return (Iter*)OBJ(v);
}

//: ITERATOR_HELPER.next(0) O
static Value helper_next(Function* f, Value self, u32 argc, const Value* argv) {
  Iter* h = helper_of(self);
  if (h->type == IT_WRAP) return js_call0(h->values[H_NEXT], h->values[H_SOURCE]);
  if (h->at == HELPER_RUNNING) js_type_error("Iterator helper is already running");
  if (h->at == HELPER_DONE) return iterator_result(UNDEFINED, true);
  h->at = HELPER_RUNNING;
  Try frame;
  if (js_try(&frame)) { h->at = HELPER_DONE; js_throw(S->exception); }
  const Value v = helper_run(h);
  js_leave(&frame);
  h->at = v == HOLE ? HELPER_DONE : HELPER_YIELDED;
  return iterator_result(v == HOLE ? UNDEFINED : v, v == HOLE);
}

static void close_value(Value source) {
  Iterator it = { .source = source };
  open_iterator(&it);
  js_close(&it);
}

//: ITERATOR_HELPER.return(0) O
static Value helper_return(Function* f, Value self, u32 argc, const Value* argv) {
  Iter* h = helper_of(self);
  if (h->type == IT_WRAP) {
    const Value method = js_get(h->values[H_SOURCE], A_return);
    return is_nullish(method) ? iterator_result(UNDEFINED, true) : js_call0(method, h->values[H_SOURCE]);
  }
  if (h->at == HELPER_RUNNING) js_type_error("Iterator helper is already running");
  if (h->at == HELPER_DONE) return iterator_result(UNDEFINED, true);
  const bool started = h->at != HELPER_NEW;
  // Running while it closes, once started, so that closing cannot run it again.
  h->at = started ? HELPER_RUNNING : HELPER_DONE;
  Try frame;
  if (js_try(&frame)) { h->at = HELPER_DONE; js_throw(S->exception); }
  if (!is_undefined(h->values[H_INNER])) {
    Iterator outer = { .source = h->values[H_SOURCE] };
    open_iterator(&outer);
    close_value(h->values[H_INNER]);
    end_iterator(&outer);
  }
  close_value(h->values[H_SOURCE]);
  js_leave(&frame);
  h->at = HELPER_DONE;
  return iterator_result(UNDEFINED, true);
}
//= ITERATOR_HELPER[Symbol.toStringTag] "Iterator Helper"

//: Iterator.from(1) O
static Value iterator_from(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = argv[0];
  if (!is_object(o) && !is_string(o)) js_type_error("Iterator.from requires an object or a string");
  const Value method = js_get(o, SYM_iterator);
  const Value source = is_nullish(method) ? o : js_call0(method, o);
  if (!is_object(source)) js_type_error("Iterator.from requires an iterator");
  const Value next = js_get(source, A_next);
  for (Value at = js_get_prototype(source); is_object(at); at = js_get_prototype(at)) if (at == S->protos[PROTO_ITERATOR]) return source;
  Iter* wrap = iter_new(IT_WRAP, H_VALUES, PROTO_ITERATOR_HELPER);
  wrap->values[H_SOURCE] = source;
  wrap->values[H_NEXT] = next;
  return object(wrap);
}
