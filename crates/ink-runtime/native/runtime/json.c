// JSON.parse and JSON.stringify.

// Parsing

// Values wait on a list until their array or object is complete, so that it is made at its size.
typedef struct Parser { const Str* text; u32 at, length; Array* waiting; Key recent[64]; } Parser;

COLD __attribute__((noreturn)) static void json_error(const Parser* p) {
  js_error(PROTO_SYNTAX_ERROR, p->at >= p->length ? "Unexpected end of JSON input" : "Unexpected token in JSON");
}

// The next character after any space, or 0 at the end.
static u32 json_peek(Parser* p) {
  for (; p->at < p->length; p->at++) {
    const u32 c = str_at(p->text, p->at);
    if (c != ' ' && c != '\n' && c != '\t' && c != '\r') return c;
  }
  return 0;
}

static void json_expect(Parser* p, u32 c) {
  if (json_peek(p) != c) json_error(p);
  p->at++;
}

// Where the run of characters that stand for themselves ends. Texts are long, so this takes eight bytes at a time.
static u32 json_run(const Parser* p, u32 at) {
  const u32 wide = !!(p->text->cell.flags & STR_WIDE), step = 8 >> wide;
  const u8* chars = str_chars(p->text);
  const u64 ones = wide ? 0x0001000100010001 : 0x0101010101010101;
  // The top bit of each unit that is below a limit. Past the first, a borrow can set others.
  #define BELOW(units, limit) ((units) - ones * (limit) & ~(units))
  for (u64 units; at + step <= p->length; at += step) {
    memcpy(&units, chars + ((size_t)at << wide), 8);
    const u64 found = (BELOW(units, 0x20) | BELOW(units ^ ones * '"', 1) | BELOW(units ^ ones * '\\', 1)) & ones << (wide ? 15 : 7);
    if (found) return at + (__builtin_ctzll(found) >> (3 + wide));
  }
  #undef BELOW
  for (; at < p->length; at++) {
    const u32 c = str_at(p->text, at);
    if (c == '"' || c == '\\' || c < 0x20) break;
  }
  return at;
}

// The rest of a string that has escapes, from the first of them.
static Str* json_escaped(Parser* p, u32 start) {
  Builder b = { 0 };
  for (;;) {
    build_part(&b, p->text, start, p->at);
    if (p->at >= p->length) json_error(p);
    u32 c = str_at(p->text, p->at);
    if (c == '"') { p->at++; return build_end(&b); }
    if (c != '\\' || ++p->at >= p->length) json_error(p);
    c = str_at(p->text, p->at++);
    if (c == 'u') {
      c = 0;
      for (int i = 0; i < 4; i++, p->at++) {
        const u32 digit = p->at < p->length ? digit_of(str_at(p->text, p->at)) : 99;
        if (digit > 15) json_error(p);
        c = c * 16 + digit;
      }
    } else if (c == 'n') c = '\n';
    else if (c == 't') c = '\t';
    else if (c == 'r') c = '\r';
    else if (c == 'b') c = '\b';
    else if (c == 'f') c = '\f';
    else if (c != '"' && c != '\\' && c != '/') json_error(p);
    build_unit(&b, c);
    start = p->at;
    p->at = json_run(p, start);
  }
}

// The string after an opening quote.
static Str* json_string(Parser* p) {
  const u32 start = p->at;
  p->at = json_run(p, start);
  if (p->at < p->length && str_at(p->text, p->at) == '"') return str_copy(p->text, start, p->at++);
  return json_escaped(p, start);
}

// Whether the key that follows is this one, moving past it if so.
static bool json_is_key(Parser* p, Key key) {
  const Value name = S->atoms[key].value;
  if (!is_string(name)) return false;
  const Str* s = STR(name);
  const u32 end = p->at + s->cell.length;
  if (end >= p->length || str_at(p->text, end) != '"' || !units_equal(p->text, p->at, s) || json_run(p, p->at) != end) return false;
  p->at = end + 1;
  return true;
}

// A name seen lately needs no string made for it.
static Key json_key(Parser* p) {
  const u32 start = p->at, end = json_run(p, start);
  u32 slot = 0;
  if (end < p->length && end > start) {
    slot = (str_at(p->text, start) * 31 + str_at(p->text, end - 1) * 7 + end - start) % 64;
    if (p->recent[slot] && json_is_key(p, p->recent[slot])) return p->recent[slot];
  }
  return p->recent[slot] = js_atom(string(json_string(p)));
}

static Value json_number(Parser* p) {
  const u32 start = p->at;
  u32 at = start, c;
  #define DIGIT ((c = at < p->length ? str_at(p->text, at) : 0) - '0' < 10)
  const bool negative = str_at(p->text, at) == '-';
  at += negative;
  if (!DIGIT) json_error(p);
  u64 whole = 0;
  if (c == '0') at++;
  else while (DIGIT) { whole = whole * 10 + c - '0'; at++; }
  const u32 digits = at - start - negative;
  DIGIT;
  if (c != '.' && c != 'e' && c != 'E' && digits < 16) { p->at = at; return number(negative ? -(double)whole : (double)whole); }
  if (c == '.') { at++; if (!DIGIT) json_error(p); while (DIGIT) at++; }
  if (c == 'e' || c == 'E') {
    at++;
    if (DIGIT, c == '+' || c == '-') at++;
    if (!DIGIT) json_error(p);
  }
  #undef DIGIT
  return number(read_decimal(p->text, &p->at));
}

static Value json_value(Parser* p) {
  js_enter();
  const u32 c = json_peek(p);
  if (c == '"') { p->at++; return string(json_string(p)); }
  if (c == '-' || c - '0' < 10) return json_number(p);
  Array* waiting = p->waiting;
  const u32 base = waiting->obj.cell.length;
  if (c == '[') {
    p->at++;
    if (json_peek(p) == ']') { p->at++; return js_array(0, NULL); }
    for (;;) {
      array_push(waiting, json_value(p));
      if (json_peek(p) != ',') break;
      p->at++;
    }
    json_expect(p, ']');
    const Value made = js_array(waiting->obj.cell.length - base, waiting->items->items + base);
    array_resize(waiting, base);
    return made;
  }
  if (c == '{') {
    p->at++;
    Shape* shape = S->plain[PROTO_OBJECT];
    if (json_peek(p) == '}') p->at++;
    else for (;;) {
      json_expect(p, '"');
      // Objects in a list tend to have the same names in the same order, as the shapes remember.
      Shape* next = shape->children;
      i32 again = -1;
      if (next && next->added.flags == P_PLAIN && next->cell.kind == K_SHAPE && json_is_key(p, next->added.key)) shape = next;
      else {
        const Key key = json_key(p);
        again = shape_find(shape, key);
        if (again < 0) shape = shape_add(shape, key, P_PLAIN);
      }
      json_expect(p, ':');
      const Value v = json_value(p);
      if (again < 0) array_push(waiting, v);
      else waiting->items->items[base + again] = v;
      if (json_peek(p) == ',') { p->at++; continue; }
      json_expect(p, '}');
      break;
    }
    const u32 count = shape->cell.length;
    Obj* o = object_new(shape, count < 4 ? 4 : count < MOST_SLOTS ? count : MOST_SLOTS);
    object_reserve(o, count);
    const Value* values = waiting->items->items + base;
    memcpy(((Plain*)o)->slots, values, (count < MOST_SLOTS ? count : MOST_SLOTS) * 8);
    if (o->more) memcpy(o->more->items, values + MOST_SLOTS, (count - MOST_SLOTS) * 8);
    array_resize(waiting, base);
    return object(o);
  }
  static const char words[3][6] = { "true", "false", "null" };
  for (u32 w = 0; w < 3; w++) {
    u32 i = 0;
    while (words[w][i] && p->at + i < p->length && str_at(p->text, p->at + i) == (u8)words[w][i]) i++;
    if (words[w][i]) continue;
    p->at += i;
    return w == 2 ? JS_NULL : boolean(!w);
  }
  json_error(p);
}

// The objects that JSON.rawJSON makes carry a mark, which is all that sets them apart.
enum { OBJECT_RAW_JSON = 8 };
static bool is_raw_json(Value v) { return is_kind(v, K_OBJECT) && OBJ(v)->cell.flags & OBJECT_RAW_JSON; }

static Value json_revive(Value holder, Key key, Value reviver) {
  js_enter();
  const Value v = js_get(holder, key);
  if (is_object(v)) {
    const bool list = is_array_value(v);
    const Value keys = list ? UNDEFINED : js_own_keys(v, KEYS_STRINGS | KEYS_ENUMERABLE);
    const u32 count = list ? array_like_length(v) : ARR(keys)->obj.cell.length;
    for (u32 i = 0; i < count; i++) {
      const Key inner = js_key(list ? integer(i) : ARR(keys)->items->items[i]);
      const Value made = json_revive(v, inner, reviver);
      if (made == UNDEFINED) js_delete(v, inner);
      else {
        const Descriptor d = { D_ALL_DATA, P_PLAIN, made, UNDEFINED, UNDEFINED };
        define_own_property(v, inner, &d);
      }
    }
  }
  return js_call(reviver, holder, 2, (Value[]){ key_value(key), v });
}

//: JSON.isRawJSON(1) B
static Value json_is_raw(Function* f, Value self, u32 argc, const Value* argv) { return boolean(is_raw_json(argv[0])); }

//: JSON.rawJSON(1) O
static Value json_raw(Function* f, Value self, u32 argc, const Value* argv) {
  Str* text = js_string(argv[0]);
  Parser p = { text };
  p.length = text->cell.length;
  p.waiting = array_new(4);
  const u32 first = p.length ? str_at(text, 0) : 0, last = p.length ? str_at(text, p.length - 1) : 0;
  // Only a value without parts, and no space around it.
  if (!p.length || first == '{' || first == '[' || json_peek(&p) != first || last == ' ' || last == '\n' || last == '\r' || last == '\t') json_error(&p);
  json_value(&p);
  if (p.at < p.length) json_error(&p);
  const Value raw = object(object_new(shape_of_proto(JS_NULL), 4));
  js_define(raw, A_rawJSON, string(text), P_PLAIN);
  seal_object(raw, true);
  OBJ(raw)->cell.flags |= OBJECT_RAW_JSON;
  return raw;
}

//: JSON.parse(2) *
static Value json_parse(Function* f, Value self, u32 argc, const Value* argv) {
  Parser p = { js_string(argv[0]) };
  p.length = p.text->cell.length;
  p.waiting = array_new(16);
  const Value result = json_value(&p);
  if (json_peek(&p) || p.at < p.length) json_error(&p);
  if (!is_callable(argv[1])) return result;
  const Value root = js_plain();
  const Key empty = js_atom(EMPTY_STRING);
  js_define(root, empty, result, P_PLAIN);
  return json_revive(root, empty, argv[1]);
}

// Writing

typedef struct Writer { Builder out; Value replacer; Array* names; Str* gap; Array* open; } Writer;

static void json_quote(Builder* out, const Str* s) {
  build_unit(out, '"');
  const u32 length = s->cell.length;
  u32 start = 0;
  for (u32 i = 0; i < length; i++) {
    const u32 c = str_at(s, i);
    if (likely(c >= 0x20 && c != '"' && c != '\\' && (c & 0xf800) != 0xd800)) continue;
    // Half a pair on its own is escaped.
    if (c >= 0xd800 && c < 0xdc00 && i + 1 < length && (str_at(s, i + 1) & 0xfc00) == 0xdc00) { i++; continue; }
    build_part(out, s, start, i);
    start = i + 1;
    build_unit(out, '\\');
    const char* short_form = c == '\n' ? "n" : c == '\r' ? "r" : c == '\t' ? "t" : c == '\b' ? "b" : c == '\f' ? "f" : NULL;
    if (short_form) build_text(out, short_form);
    else if (c == '"' || c == '\\') build_unit(out, c);
    else {
      build_unit(out, 'u');
      for (int shift = 12; shift >= 0; shift -= 4) build_unit(out, "0123456789abcdef"[c >> shift & 15]);
    }
  }
  build_part(out, s, start, length);
  build_unit(out, '"');
}

static void json_line(Writer* w, u32 depth) {
  if (!w->gap) return;
  build_unit(&w->out, '\n');
  for (u32 i = 0; i < depth; i++) build_str(&w->out, w->gap);
}

// Writes a value found under `key`, which is a name or an index. False means it has no JSON form.
static bool json_write(Writer* w, Value holder, Value key, Value v) {
  js_enter();
  if (is_object(v) || is_bigint(v)) {
    const Value custom = js_get(v, A_toJSON);
    if (is_callable(custom)) v = js_call1(custom, v, string(js_string(key)));
  }
  if (!is_undefined(w->replacer)) v = js_call(w->replacer, holder, 2, (Value[]){ string(js_string(key)), v });
  if (is_kind(v, K_BOXED)) {
    const Value inner = ((Boxed*)OBJ(v))->value;
    if (is_number(inner)) v = number(js_number(v));
    else if (is_string(inner)) v = string(js_string(v));
    else if (!is_symbol(inner)) v = inner;
  }
  Builder* out = &w->out;
  if (is_raw_json(v)) build_str(out, STR(js_get(v, A_rawJSON)));
  else if (is_string(v)) json_quote(out, STR(v));
  else if (is_number(v)) {
    const double d = to_double(v);
    if (isfinite(d)) build_str(out, number_text(d));
    else build_text(out, "null");
  } else if (v == JS_NULL) build_text(out, "null");
  else if (is_bool(v)) build_text(out, v == JS_TRUE ? "true" : "false");
  else if (is_bigint(v)) js_type_error("Do not know how to serialize a BigInt");
  else if (!is_object(v) || is_callable(v)) return false;
  else json_write_members(w, v);
  return true;
}

// One member of an object, leaving nothing behind if it has no JSON form.
static void json_member(Writer* w, Value holder, Value name, Value v, u32* count) {
  const u32 before = w->out.length;
  if (*count) build_unit(&w->out, ',');
  json_line(w, w->open->obj.cell.length);
  json_quote(&w->out, STR(name));
  build_unit(&w->out, ':');
  if (w->gap) build_unit(&w->out, ' ');
  if (json_write(w, holder, name, v)) ++*count;
  else w->out.length = before;
}

static void json_write_members(Writer* w, Value v) {
  Array* open = w->open;
  for (u32 i = 0; i < open->obj.cell.length; i++) if (open->items->items[i] == v) js_type_error("Converting circular structure to JSON");
  array_push(open, v);
  const u32 depth = open->obj.cell.length;
  const bool list = is_array_value(v);
  build_unit(&w->out, list ? '[' : '{');
  u32 count = 0;
  if (list) {
    const u32 length = array_like_length(v);
    for (u32 i = 0; i < length; i++, count++) {
      if (i) build_unit(&w->out, ',');
      json_line(w, depth);
      Value item = is_array(v) && i < ARR(v)->obj.cell.length ? ARR(v)->items->items[i] : HOLE;
      if (item == HOLE) item = js_elem(v, integer(i));
      if (!json_write(w, v, integer(i), item)) build_text(&w->out, "null");
    }
  } else if (!w->names && is_steady(v)) {
    Obj* o = OBJ(v);
    Shape* s = o->shape;
    const u32 length = s->cell.length;
    for (u32 i = 0; i < length; i++) {
      const Prop p = s->props->items[i];
      if (!(p.flags & P_ENUMERABLE) || is_symbol_key(p.key)) continue;
      const Value item = likely(o->shape == s && !(p.flags & P_ACCESSOR)) ? *slot(o, i) : js_get(v, p.key);
      json_member(w, v, ATOM_VALUE(p.key), item, &count);
    }
  } else {
    const Value names = w->names ? object(w->names) : js_own_keys(v, KEYS_STRINGS | KEYS_ENUMERABLE);
    const u32 length = ARR(names)->obj.cell.length;
    for (u32 i = 0; i < length; i++) {
      const Value name = ARR(names)->items->items[i];
      json_member(w, v, name, js_get(v, js_atom(name)), &count);
    }
  }
  array_resize(open, depth - 1);
  if (count) json_line(w, depth - 1);
  build_unit(&w->out, list ? ']' : '}');
}

// The names that a list given as the replacer allows.
static Array* json_names(Value list) {
  Array* names = array_new(8);
  const u32 length = array_like_length(list);
  for (u32 i = 0; i < length; i++) {
    Value v = js_elem(list, integer(i));
    if (is_kind(v, K_BOXED) && (is_string(((Boxed*)OBJ(v))->value) || is_number(((Boxed*)OBJ(v))->value))) v = string(js_string(v));
    if (!is_string(v) && !is_number(v)) continue;
    v = string(js_string(v));
    u32 at = 0;
    while (at < names->obj.cell.length && !str_equal(STR(names->items->items[at]), STR(v))) at++;
    if (at == names->obj.cell.length) array_push(names, v);
  }
  return names;
}

// The indent that the third argument asks for, or NULL.
static Str* json_gap(Value space) {
  if (is_kind(space, K_BOXED)) {
    const Value inner = ((Boxed*)OBJ(space))->value;
    if (is_number(inner)) space = number(js_number(space));
    else if (is_string(inner)) space = string(js_string(space));
  }
  if (is_string(space)) return STR(space)->cell.length ? str_slice(STR(space), 0, STR(space)->cell.length < 10 ? STR(space)->cell.length : 10) : NULL;
  if (!is_number(space) || !(to_double(space) >= 1)) return NULL;
  const double d = to_double(space);
  return str_latin("          ", d < 10 ? (u32)d : 10);
}

//: JSON.stringify(3) US
static Value json_stringify(Function* f, Value self, u32 argc, const Value* argv) {
  Writer w = { { 0 }, UNDEFINED, NULL, NULL, NULL };
  if (is_callable(argv[1])) w.replacer = argv[1];
  else if (is_object(argv[1]) && is_array_value(argv[1])) w.names = json_names(argv[1]);
  w.gap = json_gap(argv[2]);
  w.open = array_new(8);
  // Only a replacer can see the object that holds the value.
  Value holder = UNDEFINED;
  if (!is_undefined(w.replacer)) {
    holder = js_plain();
    js_define(holder, js_atom(EMPTY_STRING), argv[0], P_PLAIN);
  }
  return json_write(&w, holder, EMPTY_STRING, argv[0]) ? string(build_end(&w.out)) : UNDEFINED;
}

//= JSON.@toStringTag "JSON"
