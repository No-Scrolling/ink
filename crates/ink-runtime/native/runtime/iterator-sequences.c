// `includes`, and the helpers that join, group and pair up iterators.

//: Iterator.prototype.includes(1) B
static Value iterator_includes(Function* f, Value self, u32 argc, const Value* argv) {
  Iterator it;
  iterator_open_on(&it, self);
  double skip = 0;
  if (!is_undefined(argv[1])) {
    if (!is_number(argv[1]) || to_double(argv[1]) != trunc(to_double(argv[1]))) js_type_error("The number of elements to skip must be a whole number");
    skip = to_double(argv[1]);
    if (skip < 0 || (skip > 9007199254740991.0 && skip != INFINITY)) js_error(PROTO_RANGE_ERROR, "Invalid number of elements to skip");
  }
  direct_next(&it);
  const bool nan = is_number(argv[0]) && isnan(to_double(argv[0]));
  for (Value v; (v = js_step(&it)) != HOLE;) {
    if (skip > 0) { skip--; continue; }
    if (!(js_strict_equal(v, argv[0]) || (nan && is_number(v) && isnan(to_double(v))))) continue;
    js_close(&it);
    return JS_TRUE;
  }
  return JS_FALSE;
}

static Iter* sequence_new(u32 mode) {
  Iter* helper = iter_new(IT_HELPER, H_VALUES, PROTO_ITERATOR_HELPER);
  helper->values[H_MODE] = integer(mode);
  helper->values[H_COUNT] = integer(0);
  return helper;
}

// `chunks` and `windows`
static Value make_groups(Value self, Value size, u32 mode, Value undersized) {
  Iterator it;
  iterator_open_on(&it, self);
  if (!is_number(size) || isinf(to_double(size)) || to_double(size) != trunc(to_double(size))) js_type_error("The size must be a whole number");
  if (to_double(size) < 1 || to_double(size) > 4294967295.0) js_error(PROTO_RANGE_ERROR, "Invalid size");
  if (!is_undefined(undersized)) {
    if (is_string(undersized) && js_strict_equal(undersized, string(str_latin("allow-partial", 13)))) mode = MAKE_PARTIAL_WINDOWS;
    else if (!is_string(undersized) || !js_strict_equal(undersized, string(str_latin("only-full", 9)))) js_type_error("Unknown way to treat an iterator that is too short");
  }
  direct_next(&it);
  end_iterator(&it);
  Iter* helper = sequence_new(mode);
  helper->values[H_SOURCE] = it.source;
  helper->values[H_NEXT] = it.next;
  helper->values[H_COUNT] = size;
  return object(helper);
}
//: Iterator.prototype.chunks(1) O
static Value iterator_chunks(Function* f, Value self, u32 argc, const Value* argv) { return make_groups(self, argv[0], MAKE_CHUNKS, UNDEFINED); }
//: Iterator.prototype.windows(1) O
static Value iterator_windows(Function* f, Value self, u32 argc, const Value* argv) { return make_groups(self, argv[0], MAKE_WINDOWS, argv[1]); }

// Adds values to `group` until it has `size`, and returns false if the source ends first.
static bool fill_group(Iter* h, Value group, u32 size) {
  Iterator source = { .source = h->values[H_SOURCE], .next = h->values[H_NEXT] };
  open_iterator(&source);
  while (ARR(group)->obj.cell.length < size) {
    const Value v = js_step(&source);
    if (v == HOLE) { h->values[H_SOURCE] = UNDEFINED; return false; }
    array_push(ARR(group), v);
  }
  end_iterator(&source);
  return true;
}
static Value chunk_run(Iter* h) {
  if (is_undefined(h->values[H_SOURCE])) return HOLE;
  const Value chunk = js_array(0, NULL);
  return fill_group(h, chunk, to_double(h->values[H_COUNT])) || ARR(chunk)->obj.cell.length ? chunk : HOLE;
}
// `H_CALL` holds the values that the next window shares with the last one, and `H_INNER_NEXT` is set
// once there has been a full window.
static Value window_run(Iter* h, bool partial) {
  if (is_undefined(h->values[H_SOURCE])) return HOLE;
  const u32 size = to_double(h->values[H_COUNT]);
  if (is_undefined(h->values[H_CALL])) h->values[H_CALL] = js_array(0, NULL);
  const Value window = h->values[H_CALL];
  if (!fill_group(h, window, size)) return partial && is_undefined(h->values[H_INNER_NEXT]) && ARR(window)->obj.cell.length ? window : HOLE;
  h->values[H_INNER_NEXT] = JS_TRUE;
  h->values[H_CALL] = js_array(size - 1, ARR(window)->items->items + 1);
  return window;
}

// `concat` keeps each iterable with its method, and the one it is in as `flatMap` does.
//: Iterator.concat(0) O
static Value iterator_concat(Function* f, Value self, u32 argc, const Value* argv) {
  const Value items = js_array(0, NULL);
  for (u32 i = 0; i < argc; i++) {
    if (!is_object(argv[i])) js_type_error("Iterator.concat takes iterable objects");
    const Value method = js_get(argv[i], SYM_iterator);
    if (!is_callable(method)) js_type_error("Iterator.concat takes iterable objects");
    array_push(ARR(items), argv[i]);
    array_push(ARR(items), method);
  }
  Iter* helper = sequence_new(MAKE_CONCAT);
  helper->values[H_CALL] = items;
  return object(helper);
}
static Value concat_run(Iter* h) {
  Value* const values = h->values;
  for (;;) {
    if (!is_undefined(values[H_INNER])) {
      Iterator inner = { .source = values[H_INNER], .next = values[H_INNER_NEXT] };
      open_iterator(&inner);
      const Value v = js_step(&inner);
      if (v != HOLE) { end_iterator(&inner); return v; }
      values[H_INNER] = UNDEFINED;
    }
    const u32 at = to_double(values[H_COUNT]);
    const Array* items = ARR(values[H_CALL]);
    if (at >= items->obj.cell.length) return HOLE;
    values[H_COUNT] = integer(at + 2);
    const Value source = js_call0(items->items->items[at + 1], items->items->items[at]);
    if (!is_object(source)) js_type_error("Result of the Symbol.iterator method is not an object");
    values[H_INNER_NEXT] = js_get(source, A_next);
    values[H_INNER] = source;
  }
}

// `zip` and `zipKeyed` keep arrays of the iterators, their `next` methods, their padding and, for
// `zipKeyed`, their keys. An iterator that has ended becomes undefined.
enum { ZIP_SHORTEST, ZIP_LONGEST, ZIP_STRICT };

// Closes what is left of the iterators, last first, and then throws `thrown` if there is one.
static void zip_close(Value sources, Value thrown) {
  const u32 count = ARR(sources)->obj.cell.length;
  Iterator open[count ? count : 1];
  u32 opened = 0;
  for (u32 i = 0; i < count; i++) {
    const Value source = ARR(sources)->items->items[i];
    if (is_undefined(source)) continue;
    open[opened] = (Iterator){ .source = source };
    open_iterator(&open[opened++]);
  }
  if (thrown != HOLE) js_throw(thrown);
  while (opened) js_close(&open[--opened]);
}

// Steps one of them: HOLE if it has ended, which drops it, as does a step that throws.
static Value zip_step(Value sources, Value nexts, u32 i, bool value) {
  Iterator it = { .source = ARR(sources)->items->items[i], .next = ARR(nexts)->items->items[i] };
  Try frame;
  if (js_try(&frame)) {
    ARR(sources)->items->items[i] = UNDEFINED;
    zip_close(sources, S->exception);
  }
  open_iterator(&it);
  Value v = UNDEFINED;
  if (value) v = js_step(&it);
  else if (!skip_step(&it)) v = HOLE;
  if (v == HOLE) ARR(sources)->items->items[i] = UNDEFINED;
  else end_iterator(&it);
  js_leave(&frame);
  return v;
}

static Value zip_run(Iter* h) {
  const Value sources = h->values[H_CALL], nexts = h->values[H_NEXT], padding = h->values[H_INNER_NEXT], keys = h->values[H_SOURCE];
  const u32 mode = to_double(h->values[H_COUNT]), count = ARR(sources)->obj.cell.length;
  const Value results = js_array(0, NULL);
  u32 open = 0;
  for (u32 i = 0; i < count; i++) open += !is_undefined(ARR(sources)->items->items[i]);
  if (!open) return HOLE;
  for (u32 i = 0; i < count; i++) {
    Value v = HOLE;
    if (!is_undefined(ARR(sources)->items->items[i])) {
      v = zip_step(sources, nexts, i, true);
      if (v == HOLE) {
        open--;
        if (mode == ZIP_SHORTEST) { zip_close(sources, HOLE); return HOLE; }
        if (mode == ZIP_STRICT) {
          // The others must end here too.
          bool all_end = !i;
          for (u32 k = 1; all_end && k < count; k++) all_end = zip_step(sources, nexts, k, false) == HOLE;
          if (!all_end) zip_close(sources, error_new(PROTO_TYPE_ERROR, str_latin("Zipped iterators have different lengths", 39)));
          return HOLE;
        }
        if (!open) return HOLE;
      }
    }
    array_push(ARR(results), v != HOLE ? v : ARR(padding)->items->items[i]);
  }
  if (is_undefined(keys)) return results;
  const Value made = object(object_new(S->empty, 4));
  for (u32 i = 0; i < count; i++) js_define(made, js_key(ARR(keys)->items->items[i]), ARR(results)->items->items[i], P_PLAIN);
  return made;
}

// Takes an iterable or an iterator into `zip`.
static void zip_add(Iter* h, Value v) {
  if (!is_object(v)) js_type_error("A value to zip must be an iterable or an iterator");
  const Value method = js_get(v, SYM_iterator);
  const Value source = is_nullish(method) ? v : js_call0(method, v);
  if (!is_object(source)) js_type_error("A value to zip must be an iterable or an iterator");
  const Value next = js_get(source, A_next);
  array_push(ARR(h->values[H_CALL]), source);
  array_push(ARR(h->values[H_NEXT]), next);
}

static Value make_zip(Value iterables, Value options, bool keyed) {
  if (!is_object(iterables)) js_type_error("Iterator.zip takes an object");
  if (!is_undefined(options) && !is_object(options)) js_type_error("Options must be an object");
  u32 mode = ZIP_SHORTEST;
  Value padding = UNDEFINED;
  if (is_object(options)) {
    const Value named = js_get(options, A_mode);
    if (!is_undefined(named)) {
      if (is_string(named) && js_strict_equal(named, TEXT(longest))) mode = ZIP_LONGEST;
      else if (is_string(named) && js_strict_equal(named, TEXT(strict))) mode = ZIP_STRICT;
      else if (!is_string(named) || !js_strict_equal(named, TEXT(shortest))) js_type_error("The mode must be shortest, longest or strict");
    }
    if (mode == ZIP_LONGEST) {
      padding = js_get(options, A_padding);
      if (!is_undefined(padding) && !is_object(padding)) js_type_error("Padding must be an object");
    }
  }
  Iter* h = sequence_new(MAKE_ZIP);
  h->values[H_COUNT] = integer(mode);
  h->values[H_CALL] = js_array(0, NULL);
  h->values[H_NEXT] = js_array(0, NULL);
  const Value sources = h->values[H_CALL], padded = h->values[H_INNER_NEXT] = js_array(0, NULL);
  // Whatever throws from here closes the iterators taken so far.
  Try frame;
  if (js_try(&frame)) zip_close(sources, S->exception);
  if (keyed) {
    const Value keys = h->values[H_SOURCE] = js_array(0, NULL), all = js_own_keys(iterables, KEYS_STRINGS | KEYS_SYMBOLS);
    for (u32 i = 0; i < ARR(all)->obj.cell.length; i++) {
      const Value name = ARR(all)->items->items[i];
      const Key key = js_key(name);
      Descriptor found;
      if (!get_own_property(iterables, key, &found) || !(found.flags & P_ENUMERABLE)) continue;
      const Value v = js_get(iterables, key);
      if (is_undefined(v)) continue;
      array_push(ARR(keys), name);
      zip_add(h, v);
    }
  } else {
    Iterator input;
    js_iterate(&input, iterables);
    for (Value v; (v = js_step(&input)) != HOLE;) {
      // The iterators are closed before the one that gave them.
      Try inner;
      if (js_try(&inner)) zip_close(sources, S->exception);
      zip_add(h, v);
      js_leave(&inner);
    }
  }
  const u32 count = ARR(sources)->obj.cell.length;
  if (is_undefined(padding) || keyed) {
    for (u32 i = 0; i < count; i++) array_push(ARR(padded), is_undefined(padding) ? UNDEFINED : js_get(padding, js_key(ARR(h->values[H_SOURCE])->items->items[i])));
  } else {
    Iterator it;
    js_iterate(&it, padding);
    bool more = true;
    for (u32 i = 0; i < count; i++) {
      Value v = HOLE;
      if (more) v = js_step(&it);
      more = v != HOLE;
      array_push(ARR(padded), more ? v : UNDEFINED);
    }
    if (more) js_close(&it);
  }
  js_leave(&frame);
  return object(h);
}
//: Iterator.zip(1) O
static Value iterator_zip(Function* f, Value self, u32 argc, const Value* argv) { return make_zip(argv[0], argv[1], false); }
//: Iterator.zipKeyed(1) O
static Value iterator_zip_keyed(Function* f, Value self, u32 argc, const Value* argv) { return make_zip(argv[0], argv[1], true); }
