// RegExp objects, their methods and the iterator of `matchAll`. The methods of strings come here through
// the symbols. A regular expression which nothing has changed runs its program without the steps
// which only a changed one could tell apart.

// A program is constant data for a literal, and otherwise in `owned`. The flags are in `cell.length`.
typedef struct Regexp { Obj obj; Value last_index; const u32* program; Bytes* owned; Value source, flags; } Regexp;
typedef struct ReIterator { Obj obj; Value matcher, input; u32 flags; bool done; } ReIterator;
// In `cell.flags`, clear of what shapes use.
enum { RE_IS_ITERATOR = 64 };
#define REGEXP(v) ((Regexp*)pointer(v))

static void mark_regexp(Obj* o) {
  if (o->cell.flags & RE_IS_ITERATOR) { mark(((ReIterator*)o)->matcher); mark(((ReIterator*)o)->input); return; }
  Regexp* re = (Regexp*)o;
  mark(re->last_index); mark(re->source); mark(re->flags); mark_cell(re->owned);
}

INLINE bool is_regexp(Value v) { return is_kind(v, K_REGEXP) && !(OBJ(v)->cell.flags & RE_IS_ITERATOR); }

static Value re_new(Shape* shape, const u32* program, Bytes* owned, Value source, Value flags, u32 bits) {
  Regexp* re = gc_alloc(sizeof(Regexp), K_REGEXP);
  // `lastIndex` is the one property an instance has, held in the object itself.
  re->obj.cell.aux = 1;
  re->obj.shape = shape_add(shape, A_lastIndex, P_WRITABLE);
  re->obj.cell.length = bits;
  re->program = program; re->owned = owned; re->source = source; re->flags = flags;
  re->last_index = integer(0);
  return object(re);
}

static Value js_regexp_literal(const u32* program, Key source, Key flags) {
  return re_new(S->plain[PROTO_REGEXP], program, NULL, ATOM_VALUE(source), ATOM_VALUE(flags), program[0]);
}

// Whether nothing has given this object properties of its own, or another prototype.
static bool re_untouched(Value v) {
  if (!is_regexp(v)) return false;
  const Shape* s = OBJ(v)->shape;
  return s->proto == S->protos[PROTO_REGEXP] && s->cell.length == 1 && !(s->cell.flags & (SHAPE_UNIQUE | SHAPE_CLOSED));
}

static u32 re_flag_bits(const Str* flags) {
  u32 bits = 0;
  for (u32 i = 0; i < flags->cell.length; i++) {
    const char* found = memchr("dgimsuvy", str_at(flags, i), 8);
    if (found && str_at(flags, i) < 128) bits |= 1 << (found - "dgimsuvy");
  }
  return bits;
}

static Str* re_flags_text(u32 bits) {
  char text[8];
  u32 length = 0;
  for (u32 i = 0; i < 8; i++) if (bits >> i & 1) text[length++] = "dgimsuvy"[i];
  return str_latin(text, length);
}

static Value re_flag(Value self, u32 mask) {
  if (is_regexp(self)) return boolean(REGEXP(self)->obj.cell.length & mask);
  if (self != S->protos[PROTO_REGEXP]) js_type_error("RegExp flag getter called on incompatible receiver");
  return UNDEFINED;
}
//: get RegExp.prototype.hasIndices(0) BU
static Value regexp_has_indices(Function* f, Value self, u32 argc, const Value* argv) { return re_flag(self, RE_HAS_INDICES); }
//: get RegExp.prototype.global(0) BU
static Value regexp_global(Function* f, Value self, u32 argc, const Value* argv) { return re_flag(self, RE_GLOBAL); }
//: get RegExp.prototype.ignoreCase(0) BU
static Value regexp_ignore_case(Function* f, Value self, u32 argc, const Value* argv) { return re_flag(self, RE_IGNORE_CASE); }
//: get RegExp.prototype.multiline(0) BU
static Value regexp_multiline(Function* f, Value self, u32 argc, const Value* argv) { return re_flag(self, RE_MULTILINE); }
//: get RegExp.prototype.dotAll(0) BU
static Value regexp_dot_all(Function* f, Value self, u32 argc, const Value* argv) { return re_flag(self, RE_DOT_ALL); }
//: get RegExp.prototype.unicode(0) BU
static Value regexp_unicode(Function* f, Value self, u32 argc, const Value* argv) { return re_flag(self, RE_UNICODE); }
//: get RegExp.prototype.unicodeSets(0) BU
static Value regexp_unicode_sets(Function* f, Value self, u32 argc, const Value* argv) { return re_flag(self, RE_UNICODE_SETS); }
//: get RegExp.prototype.sticky(0) BU
static Value regexp_sticky(Function* f, Value self, u32 argc, const Value* argv) { return re_flag(self, RE_STICKY); }

static Value re_object(Value self) {
  if (!is_object(self)) js_type_error("RegExp method called on incompatible receiver");
  return self;
}

//: get RegExp.prototype.flags(0) S
static Value regexp_flags(Function* f, Value self, u32 argc, const Value* argv) {
  // In the order of the letters. Naming them here links their getters.
  static const Key names[] = { A_hasIndices, A_global, A_ignoreCase, A_multiline, A_dotAll, A_unicode, A_unicodeSets, A_sticky };
  re_object(self);
  char text[8];
  u32 length = 0;
  for (u32 i = 0; i < 8; i++) if (js_truthy(js_get(self, names[i]))) text[length++] = "dgimsuvy"[i];
  return string(str_latin(text, length));
}

// The flags of an object, without asking for them one by one if nothing could answer differently.
static u32 re_flags_of(Value rx) {
  if (re_untouched(rx)) {
    const i32 at = shape_find(OBJ(S->protos[PROTO_REGEXP])->shape, A_flags);
    if (at >= 0) {
      const Value getter = GETTER(*slot(OBJ(S->protos[PROTO_REGEXP]), at));
      if (is_builtin(getter) && builtins[(u32)getter].code == regexp_flags) return REGEXP(rx)->obj.cell.length;
    }
  }
  return re_flag_bits(js_string(js_get(rx, A_flags)));
}

//: get RegExp.prototype.source(0) S
static Value regexp_source(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_regexp(self)) {
    if (self != S->protos[PROTO_REGEXP]) js_type_error("RegExp.prototype.source called on incompatible receiver");
    return string(str_latin("(?:)", 4));
  }
  const Str* s = STR(REGEXP(self)->source);
  if (!s->cell.length) return string(str_latin("(?:)", 4));
  Builder b = { 0 };
  bool escaped = false, in_class = false;
  for (u32 i = 0; i < s->cell.length; i++) {
    const u32 c = str_at(s, i);
    const char* line = c == '\n' ? "n" : c == '\r' ? "r" : c == 0x2028 ? "u2028" : c == 0x2029 ? "u2029" : NULL;
    if (line) {
      if (!escaped) build_unit(&b, '\\');
      build_text(&b, line);
    } else {
      if (c == '/' && !escaped && !in_class) build_unit(&b, '\\');
      build_unit(&b, c);
    }
    if (!escaped) in_class = c == '[' || (in_class && c != ']');
    escaped = !escaped && c == '\\';
  }
  return string(build_end(&b));
}

//: RegExp.prototype.toString(0) S
static Value regexp_to_string(Function* f, Value self, u32 argc, const Value* argv) {
  re_object(self);
  Builder b = { 0 };
  build_unit(&b, '/');
  build_str(&b, js_string(js_get(self, A_source)));
  build_unit(&b, '/');
  build_str(&b, js_string(js_get(self, A_flags)));
  return string(build_end(&b));
}

// Room for the bounds of a match's groups and its registers.
static i32* re_slots(const u32* program) {
  return (i32*)((Bytes*)gc_alloc(sizeof(Bytes) + (size_t)(program[1] * 2 + program[2]) * 4, K_BYTES))->bytes;
}

static Value re_group(Str* s, const i32* slots, u32 group) {
  return slots[group * 2] < 0 || slots[group * 2 + 1] < 0 ? UNDEFINED : string(str_slice(s, slots[group * 2], slots[group * 2 + 1]));
}

// The object of the named groups, whose values are those of the groups or, for `indices`, their bounds.
static Value re_named(const u32* program, const Value* groups) {
  if (!program[4]) return UNDEFINED;
  const Value named = object(object_new(shape_of_proto(JS_NULL), 4));
  const u32* at = program + 5;
  for (u32 i = 0; i < program[4]; i++) {
    const u32 group = at[0], length = at[1];
    Builder b = { 0 };
    for (u32 j = 0; j < length; j++) build_unit(&b, at[2 + j]);
    const Key name = js_atom(string(build_end(&b)));
    // Of the groups which share a name, only one can have matched.
    if (!is_undefined(groups[group]) || !js_has_own(named, name)) js_define(named, name, groups[group], P_PLAIN);
    at += 2 + length;
  }
  return named;
}

// The array `exec` returns.
static Value re_result(const u32* program, u32 bits, Str* s, const i32* slots) {
  const u32 count = program[1];
  const Value result = js_array(0, NULL);
  for (u32 i = 0; i < count; i++) array_push(ARR(result), re_group(s, slots, i));
  js_define(result, A_index, integer(slots[0]), P_PLAIN);
  js_define(result, A_input, string(s), P_PLAIN);
  js_define(result, A_groups, re_named(program, ARR(result)->items->items), P_PLAIN);
  if (bits & RE_HAS_INDICES) {
    const Value indices = js_array(0, NULL);
    for (u32 i = 0; i < count; i++) {
      array_push(ARR(indices), slots[i * 2] < 0 || slots[i * 2 + 1] < 0 ? UNDEFINED : js_array(2, (Value[]){ integer(slots[i * 2]), integer(slots[i * 2 + 1]) }));
    }
    js_define(indices, A_groups, re_named(program, ARR(indices)->items->items), P_PLAIN);
    js_define(result, A_indices, indices, P_PLAIN);
  }
  return result;
}

static double re_length(Value v) {
  const double length = to_integer(v);
  return length > 9007199254740991.0 ? 9007199254740991.0 : length > 0 ? length : 0;
}

static void re_set_last(Value rx, double index) {
  if (re_untouched(rx)) REGEXP(rx)->last_index = number(index);
  else js_set(rx, A_lastIndex, number(index));
}

// RegExpBuiltinExec, up to the captures. Returns NULL if there is no match.
static i32* re_step(Value rx, Str* s) {
  Regexp* re = REGEXP(rx);
  const double last = re_length(re->last_index);
  // Converting `lastIndex` may have recompiled the object.
  const u32 bits = re->obj.cell.length, *program = re->program;
  const bool moves = bits & (RE_GLOBAL | RE_STICKY);
  const double from = moves ? last : 0;
  i32* slots = re_slots(program);
  if (from > s->cell.length || !re_search(program, s, from, bits & RE_STICKY, slots)) {
    if (moves) re_set_last(rx, 0);
    return NULL;
  }
  if (moves) re_set_last(rx, slots[1]);
  return slots;
}

static Value re_builtin_exec(Value rx, Str* s) {
  const i32* slots = re_step(rx, s);
  return slots ? re_result(REGEXP(rx)->program, REGEXP(rx)->obj.cell.length, s, slots) : JS_NULL;
}

//: RegExp.prototype.exec(1) AN
static Value regexp_exec(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_regexp(self)) js_type_error("RegExp.prototype.exec called on incompatible receiver");
  return re_builtin_exec(self, js_string(argv[0]));
}

static bool re_is_exec(Value v) {
  return is_builtin(v) ? builtins[(u32)v].code == regexp_exec : is_kind(v, K_FUNCTION) && FUNCTION(v)->info->code == regexp_exec;
}

// Whether matching with `rx` can be seen by nothing but its `lastIndex`.
static bool re_direct(Value rx) { return re_untouched(rx) && re_is_exec(get_slow(rx, A_exec, rx, true)); }

// RegExpExec: the object's `exec`, which may be anyone's.
static Value re_call_exec(Value rx, Str* s) {
  const Value exec = js_get(rx, A_exec);
  if (is_callable(exec)) {
    const Value result = js_call1(exec, rx, string(s));
    if (!is_object(result) && result != JS_NULL) js_type_error("RegExp exec method returned something other than an Object or null");
    return result;
  }
  if (!is_regexp(rx)) js_type_error("RegExp method called on incompatible receiver");
  return re_builtin_exec(rx, s);
}

//: RegExp.prototype.test(1) B
static Value regexp_test(Function* f, Value self, u32 argc, const Value* argv) {
  re_object(self);
  Str* s = js_string(argv[0]);
  if (re_direct(self)) return boolean(re_step(self, s) != NULL);
  return boolean(re_call_exec(self, s) != JS_NULL);
}

static u32 re_advance(const Str* s, u32 index, bool unicode) {
  if (unicode && index < s->cell.length) str_point(s, &index);
  else index++;
  return index;
}

// After an empty match, a global search moves on by hand.
static void re_move_on(Value rx, const Str* s, bool unicode) {
  const double last = re_length(js_get(rx, A_lastIndex));
  re_set_last(rx, last < s->cell.length ? re_advance(s, last, unicode) : last + 1);
}

//: RegExp.prototype[Symbol.match](1) AN
static Value regexp_match(Function* f, Value self, u32 argc, const Value* argv) {
  re_object(self);
  Str* s = js_string(argv[0]);
  const u32 bits = re_flags_of(self);
  if (!(bits & RE_GLOBAL)) return re_call_exec(self, s);
  const bool unicode = bits & (RE_UNICODE | RE_UNICODE_SETS), direct = !(bits & RE_STICKY) && re_direct(self);
  re_set_last(self, 0);
  const Value found = js_array(0, NULL);
  if (direct) {
    const u32* program = REGEXP(self)->program;
    i32* slots = re_slots(program);
    for (u32 at = 0; at <= s->cell.length && re_search(program, s, at, false, slots);) {
      js_poll();
      array_push(ARR(found), re_group(s, slots, 0));
      at = slots[1] == slots[0] ? re_advance(s, slots[1], unicode) : slots[1];
    }
  } else for (;;) {
    js_poll();
    const Value result = re_call_exec(self, s);
    if (result == JS_NULL) break;
    Str* matched = js_string(js_elem(result, integer(0)));
    array_push(ARR(found), string(matched));
    if (!matched->cell.length) re_move_on(self, s, unicode);
  }
  return ARR(found)->obj.cell.length ? found : JS_NULL;
}

// GetSubstitution: appends `replacement` with its `$` patterns filled in. `groups` are the values of
// the numbered groups from 1.
static void re_expand(Builder* b, const Str* replacement, const Str* matched, const Str* s, u32 position, const Value* groups, u32 count, Value named) {
  const u32 length = replacement->cell.length;
  u32 done = 0;
  for (u32 i = 0; i + 1 < length; i++) {
    if (str_at(replacement, i) != '$') continue;
    const u32 next = str_at(replacement, i + 1);
    u32 end = i + 2, from = 0, to = 0;
    const Str* part = NULL;
    if (next == '$') part = replacement, from = i, to = i + 1;
    else if (next == '&') part = matched, to = matched->cell.length;
    else if (next == '`') part = s, to = position;
    else if (next == '\'') {
      part = s, to = s->cell.length;
      from = position + matched->cell.length < to ? position + matched->cell.length : to;
    } else if (next - '0' < 10) {
      u32 index = next - '0';
      if (end < length && str_at(replacement, end) - '0' < 10) {
        const u32 two = index * 10 + str_at(replacement, end) - '0';
        if (two >= 1 && two <= count) { index = two; end++; }
      }
      if (index < 1 || index > count) continue;
      part = STR(is_undefined(groups[index - 1]) ? EMPTY_STRING : groups[index - 1]);
      to = part->cell.length;
    } else if (next == '<' && !is_undefined(named)) {
      u32 close = end;
      while (close < length && str_at(replacement, close) != '>') close++;
      if (close == length) continue;
      const Value group = js_get(named, js_atom(string(str_slice((Str*)replacement, end, close))));
      part = is_undefined(group) ? STR(EMPTY_STRING) : js_string(group);
      to = part->cell.length;
      end = close + 1;
    } else continue;
    build_part(b, replacement, done, i);
    build_part(b, part, from, to);
    done = end;
    i = end - 1;
  }
  build_part(b, replacement, done, length);
}

// Appends to `out` what comes before a match, from `*done`, and its replacement. `args` are the match
// and its groups. `function` makes the replacement, or `with` is its text.
static void re_replace_one(Builder* out, u32* done, Str* s, const Str* with, Value function, Value args, u32 position, Value named) {
  const u32 count = ARR(args)->obj.cell.length - 1;
  Str* matched = STR(ARR(args)->items->items[0]);
  Str* text = NULL;
  Builder b = { 0 };
  if (!is_undefined(function)) {
    array_push(ARR(args), integer(position));
    array_push(ARR(args), string(s));
    if (!is_undefined(named)) array_push(ARR(args), named);
    text = js_string(js_call(function, UNDEFINED, ARR(args)->obj.cell.length, ARR(args)->items->items));
  } else {
    if (!is_undefined(named)) named = js_object_of(named);
    re_expand(&b, with, matched, s, position, ARR(args)->items->items + 1, count, named);
    text = build_end(&b);
  }
  // A custom `exec` may report matches out of order, and those are dropped.
  if (position < *done) return;
  build_part(out, s, *done, position);
  build_str(out, text);
  *done = position + matched->cell.length;
}

//: RegExp.prototype[Symbol.replace](2) S
static Value regexp_replace(Function* f, Value self, u32 argc, const Value* argv) {
  re_object(self);
  Str* input = js_string(argv[0]);
  Str* with = is_callable(argv[1]) ? NULL : js_string(argv[1]);
  const Value function = with ? UNDEFINED : argv[1];
  Builder out = { 0 };
  u32 done = 0;
  const u32 bits = re_flags_of(self);
  const bool global = bits & RE_GLOBAL, unicode = bits & (RE_UNICODE | RE_UNICODE_SETS);
  if (global) re_set_last(self, 0);
  if (!(bits & RE_STICKY) && re_direct(self)) {
    // Nothing the replacing function does can change what the program finds, so it may run as it goes.
    const u32* program = REGEXP(self)->program;
    Bytes* owned = REGEXP(self)->owned;
    i32* slots = re_slots(program);
    if (!global) re_length(REGEXP(self)->last_index);
    // Without patterns or a function, the matched text is never needed.
    const bool plain = is_undefined(function) && str_find(with, str_char('$'), 0) < 0;
    for (u32 at = 0; at <= input->cell.length && re_search(program, input, at, false, slots);) {
      js_poll();
      const u32 start = slots[0], end = slots[1];
      if (plain) {
        build_part(&out, input, done, start);
        build_str(&out, with);
        done = end;
      } else {
        const Value args = js_array(0, NULL);
        for (u32 i = 0; i < program[1]; i++) array_push(ARR(args), re_group(input, slots, i));
        re_replace_one(&out, &done, input, with, function, args, start, re_named(program, ARR(args)->items->items));
      }
      if (!global) break;
      at = end == start ? re_advance(input, end, unicode) : end;
    }
    __asm__ volatile("" :: "r"(owned));
  } else {
    const Value results = js_array(0, NULL);
    for (;;) {
      js_poll();
      const Value result = re_call_exec(self, input);
      if (result == JS_NULL) break;
      array_push(ARR(results), result);
      if (!global) break;
      if (!js_string(js_elem(result, integer(0)))->cell.length) re_move_on(self, input, unicode);
    }
    for (u32 i = 0; i < ARR(results)->obj.cell.length; i++) {
      const Value result = ARR(results)->items->items[i];
      const double found = re_length(js_get(result, A_length));
      if (found > MOST_ELEMENTS) js_error(PROTO_RANGE_ERROR, "Invalid array length");
      const Value args = js_array(0, NULL);
      array_push(ARR(args), string(js_string(js_elem(result, integer(0)))));
      double position = to_integer(js_get(result, A_index));
      position = position < 0 ? 0 : position > input->cell.length ? input->cell.length : position;
      for (u32 n = 1; n < found; n++) {
        Value group = js_elem(result, integer(n));
        if (!is_undefined(group)) group = string(js_string(group));
        array_push(ARR(args), group);
      }
      re_replace_one(&out, &done, input, with, function, args, position, js_get(result, A_groups));
    }
  }
  if (done < input->cell.length) build_part(&out, input, done, input->cell.length);
  return string(build_end(&out));
}

//: RegExp.prototype[Symbol.search](1) *
static Value regexp_search(Function* f, Value self, u32 argc, const Value* argv) {
  re_object(self);
  Str* s = js_string(argv[0]);
  const Value previous = js_get(self, A_lastIndex);
  if (!js_same(previous, integer(0))) js_set(self, A_lastIndex, integer(0));
  const Value result = re_call_exec(self, s);
  if (!js_same(js_get(self, A_lastIndex), previous)) js_set(self, A_lastIndex, previous);
  return result == JS_NULL ? integer(-1) : js_get(result, A_index);
}

// Whether a constructor is `RegExp` itself, asked without naming it: naming it would give every program
// which splits a string the compiler for patterns.
static bool re_is_intrinsic(Value v) {
  const FunctionInfo* info = is_builtin(v) ? &builtins[(u32)v] : is_kind(v, K_FUNCTION) ? FUNCTION(v)->info : NULL;
  return info && info->flags == (F_CONSTRUCTOR | F_BUILTIN | PROTO_REGEXP << 8);
}

// SpeciesConstructor, or undefined for `RegExp`.
static Value re_species(Value rx) {
  const Value constructor = js_get(rx, A_constructor);
  if (is_undefined(constructor)) return UNDEFINED;
  if (!is_object(constructor) && !is_builtin(constructor)) js_type_error("constructor is not an object");
  const Value species = js_get(constructor, SYM_species);
  if (is_nullish(species)) return re_is_intrinsic(constructor) ? constructor : UNDEFINED;
  if (!is_constructor(species)) js_type_error("Species is not a constructor");
  return species;
}

// A regular expression like `rx` with these flags. Flags which only say how to search leave the
// program as it is, so it needs no compiling.
static Value re_like(Value constructor, Value rx, Str* flags) {
  const bool intrinsic = is_undefined(constructor) || re_is_intrinsic(constructor);
  if (intrinsic && is_regexp(rx) && (is_undefined(constructor) || re_untouched(rx))) {
    const Regexp* re = REGEXP(rx);
    const u32 bits = re_flag_bits(flags), search = RE_HAS_INDICES | RE_GLOBAL | RE_STICKY;
    if (!((bits ^ re->program[0]) & ~search)) return re_new(S->plain[PROTO_REGEXP], re->program, re->owned, re->source, string(flags), bits);
  }
  // Without the compiler in the program there is no constructor to find, and nothing to give one a pattern.
  if (is_undefined(constructor)) constructor = js_get(S->protos[PROTO_REGEXP], A_constructor);
  if (!is_constructor(constructor)) js_type_error("RegExp method called on incompatible receiver");
  return js_construct(constructor, 2, (Value[]){ rx, string(flags), UNDEFINED, UNDEFINED }, constructor);
}

//: RegExp.prototype[Symbol.split](2) A
static Value regexp_split(Function* f, Value self, u32 argc, const Value* argv) {
  re_object(self);
  Str* s = js_string(argv[0]);
  const Value constructor = re_species(self);
  const u32 bits = re_flags_of(self);
  const bool unicode = bits & (RE_UNICODE | RE_UNICODE_SETS), direct = (is_undefined(constructor) || re_is_intrinsic(constructor)) && re_direct(self);
  Value splitter = UNDEFINED;
  if (!direct) {
    Str* flags = js_string(js_get(self, A_flags));
    if (!(re_flag_bits(flags) & RE_STICKY)) flags = str_concat(flags, str_char('y'));
    splitter = re_like(constructor, self, flags);
  }
  const u32 limit = is_undefined(argv[1]) ? 0xffffffffu : (u32)to_int32(js_number(argv[1]));
  const Value parts = js_array(0, NULL);
  if (!limit) return parts;
  const u32 size = s->cell.length;
  u32 from = 0;
  if (direct) {
    const u32* program = REGEXP(self)->program;
    i32* slots = re_slots(program);
    if (!size && re_search(program, s, 0, true, slots)) return parts;
    for (u32 at = 0; at < size && re_search(program, s, at, false, slots);) {
      js_poll();
      const u32 start = slots[0], end = (u32)slots[1] > size ? size : slots[1];
      if (start >= size) break;
      if (end == from) { at = re_advance(s, start, unicode); continue; }
      array_push(ARR(parts), string(str_slice(s, from, start)));
      for (u32 i = 1; i < program[1] && ARR(parts)->obj.cell.length < limit; i++) array_push(ARR(parts), re_group(s, slots, i));
      if (ARR(parts)->obj.cell.length >= limit) { array_resize(ARR(parts), limit); return parts; }
      from = at = end;
    }
  } else {
    if (!size) {
      if (re_call_exec(splitter, s) == JS_NULL) array_push(ARR(parts), string(s));
      return parts;
    }
    for (u32 at = 0; at < size;) {
      js_poll();
      re_set_last(splitter, at);
      const Value result = re_call_exec(splitter, s);
      if (result == JS_NULL) { at = re_advance(s, at, unicode); continue; }
      const double last = re_length(js_get(splitter, A_lastIndex));
      const u32 end = last > size ? size : last;
      if (end == from) { at = re_advance(s, at, unicode); continue; }
      array_push(ARR(parts), string(str_slice(s, from, at)));
      if (ARR(parts)->obj.cell.length == limit) return parts;
      const u32 count = array_like_length(result);
      for (u32 i = 1; i < count; i++) {
        array_push(ARR(parts), js_elem(result, integer(i)));
        if (ARR(parts)->obj.cell.length == limit) return parts;
      }
      from = at = end;
    }
  }
  array_push(ARR(parts), string(str_slice(s, from, size)));
  return parts;
}

//: RegExp.prototype[Symbol.matchAll](1) O
static Value regexp_match_all(Function* f, Value self, u32 argc, const Value* argv) {
  re_object(self);
  const Value input = string(js_string(argv[0]));
  const Value constructor = re_species(self);
  Str* flags = js_string(js_get(self, A_flags));
  const Value matcher = re_like(constructor, self, flags);
  re_set_last(matcher, re_length(js_get(self, A_lastIndex)));
  ReIterator* it = gc_alloc(sizeof(ReIterator), K_REGEXP);
  it->obj.shape = S->plain[PROTO_REGEXP_ITERATOR];
  it->obj.cell.flags = RE_IS_ITERATOR;
  it->matcher = matcher;
  it->input = input;
  it->flags = re_flag_bits(flags);
  return object(it);
}

//: REGEXP_ITERATOR.next(0) O
static Value regexp_iterator_next(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_kind(self, K_REGEXP) || !(OBJ(self)->cell.flags & RE_IS_ITERATOR)) js_type_error("next method called on incompatible receiver");
  ReIterator* it = (ReIterator*)OBJ(self);
  if (it->done) return iterator_result(UNDEFINED, true);
  Str* s = STR(it->input);
  const Value result = re_call_exec(it->matcher, s);
  if (result == JS_NULL) { it->done = true; return iterator_result(UNDEFINED, true); }
  if (!(it->flags & RE_GLOBAL)) it->done = true;
  else if (!js_string(js_elem(result, integer(0)))->cell.length) re_move_on(it->matcher, s, it->flags & (RE_UNICODE | RE_UNICODE_SETS));
  return iterator_result(result, false);
}

//: RegExp.escape(1) S
static Value regexp_escape(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_string(argv[0])) js_type_error("RegExp.escape requires a string");
  const Str* s = STR(argv[0]);
  Builder b = { 0 };
  for (u32 at = 0; at < s->cell.length;) {
    const u32 start = at, c = str_point(s, &at);
    const char* control = c >= 9 && c <= 13 ? &"t\0n\0v\0f\0r"[(c - 9) * 2] : NULL;
    const bool first = !start && ((c | 32) - 'a' < 26 || c - '0' < 10);
    if (c && c < 128 && strchr("^$\\.*+?()[]{}|/", c)) { build_unit(&b, '\\'); build_unit(&b, c); }
    else if (control) { build_unit(&b, '\\'); build_text(&b, control); }
    else if (first || (c && c < 128 && strchr(",-=<>#&!%:;@~'`\" ", c)) || is_space(c) || (c & 0xfffff800) == 0xd800) {
      char text[8];
      snprintf(text, sizeof text, c < 256 ? "\\x%02x" : "\\u%04x", c);
      build_text(&b, text);
    } else build_part(&b, s, start, at);
  }
  return string(build_end(&b));
}

// The constructor, and `compile`, which are what need the compiler for patterns.

static bool re_is_pattern(Value v) {
  if (!is_object(v)) return false;
  const Value matcher = js_get(v, SYM_match);
  return is_undefined(matcher) ? is_regexp(v) : js_truthy(matcher);
}

static Bytes* re_compile_values(Value pattern, Value flags, Value* source, Value* text) {
  *source = is_undefined(pattern) ? EMPTY_STRING : string(js_string(pattern));
  *text = is_undefined(flags) ? EMPTY_STRING : string(js_string(flags));
  return re_compile(STR(*source), STR(*text));
}

//: new RegExp(2) REGEXP
static Value regexp_construct(Function* f, Value self, u32 argc, const Value* argv) {
  Value target = js_take_new_target();
  Value pattern = argv[0], flags = argv[1];
  const bool is_pattern = re_is_pattern(pattern);
  if (self != HOLE && is_pattern && is_undefined(flags)) {
    const Value constructor = js_get(pattern, A_constructor);
    if (re_is_intrinsic(constructor)) return pattern;
  }
  if (is_regexp(pattern)) {
    if (is_undefined(flags)) flags = REGEXP(pattern)->flags;
    pattern = REGEXP(pattern)->source;
  } else if (is_pattern) {
    const Value from = pattern;
    pattern = js_get(from, A_source);
    if (is_undefined(flags)) flags = js_get(from, A_flags);
  }
  Shape* shape = self == HOLE ? shape_for(target, PROTO_REGEXP) : S->plain[PROTO_REGEXP];
  Value source, text;
  Bytes* program = re_compile_values(pattern, flags, &source, &text);
  return re_new(shape, (const u32*)program->bytes, program, source, text, ((const u32*)program->bytes)[0]);
}
//: get RegExp[Symbol.species](0) *
static Value regexp_species(Function* f, Value self, u32 argc, const Value* argv) { return self; }

//: RegExp.prototype.compile(2) O
static Value regexp_recompile(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_regexp(self) || OBJ(self)->shape->proto != S->protos[PROTO_REGEXP]) js_type_error("RegExp.prototype.compile called on incompatible receiver");
  Value pattern = argv[0], flags = argv[1];
  if (is_regexp(pattern)) {
    if (!is_undefined(flags)) js_type_error("Cannot supply flags when constructing one RegExp from another");
    flags = REGEXP(pattern)->flags;
    pattern = REGEXP(pattern)->source;
  }
  Value source, text;
  Bytes* program = re_compile_values(pattern, flags, &source, &text);
  Regexp* re = REGEXP(self);
  re->program = (const u32*)program->bytes;
  re->owned = program;
  re->source = source;
  re->flags = text;
  re->obj.cell.length = re->program[0];
  js_set(self, A_lastIndex, integer(0));
  return self;
}
