// Values that cross to and from the host, in the form that ../../program/README.md describes. Writing one
// keeps what `JSON.stringify` would, and reading one gives what `JSON.parse` would.

enum { V_END, V_NULL, V_FALSE, V_TRUE, V_UNSIGNED, V_NEGATIVE, V_FLOAT, V_STRING, V_ARRAY, V_OBJECT };
#define DEEPEST_VALUE 512
#define PROP_NAMED 255

// Room for `size` more bytes, which are then part of the message.
static u8* out_space(size_t size) {
  struct Out* out = &S->out;
  if (size > out->capacity - out->length) {
    size_t capacity = out->capacity ? out->capacity : 4096;
    while (size > capacity - out->length) capacity *= 2;
    u8* data = realloc(out->data, capacity);
    if (!data) js_error(PROTO_RANGE_ERROR, "Out of memory");
    out->data = data;
    out->capacity = capacity;
  }
  out->length += size;
  return out->data + out->length - size;
}
static void out_byte(u8 b) { *out_space(1) = b; }
static void out_varint(u64 v) {
  for (; v >= 0x80; v >>= 7) out_byte(v | 0x80);
  out_byte(v);
}
// The length of a string's UTF-8 plus `extra`, then its bytes.
static void out_text(const Str* s, u32 extra) {
  const size_t size = str_to_utf8(s, NULL);
  out_varint(size + extra);
  u8* to = out_space(size);
  if (size == s->cell.length && !(s->cell.flags & STR_WIDE)) memcpy(to, str_chars(s), size);
  else str_to_utf8(s, to);
}
static void out_number(double d) {
  if (d == trunc(d) && fabs(d) <= 9007199254740992.0) {
    out_byte(d < 0 ? V_NEGATIVE : V_UNSIGNED);
    out_varint(d < 0 ? (u64)-d - 1 : (u64)d);
  } else if (isfinite(d)) {
    out_byte(V_FLOAT);
    memcpy(out_space(8), &d, 8);
  } else out_byte(V_NULL);
}

// What stands for a value under a name: what its `toJSON` returns, and a boxed primitive's primitive.
static Value sent_form(Value v, Value name) {
  if (!is_object(v) && !is_bigint(v)) return v;
  const Value method = js_get(v, A_toJSON);
  if (unlikely(is_callable(method))) v = js_call1(method, v, string(js_string(name)));
  if (is_kind(v, K_BOXED)) {
    const Value inner = ((Boxed*)OBJ(v))->value;
    return is_number(inner) ? number(js_number(v)) : is_string(inner) ? string(js_string(v)) : inner;
  }
  return v;
}
INLINE bool is_left_out(Value v) { return is_undefined(v) || is_symbol(v) || is_function(v); }

// The values around the one being written, to find a cycle.
typedef struct Around { const struct Around* up; Value value; u32 depth; } Around;

// An element's property goes by its number, and those which the host does not read stay behind.
static bool write_prop(Key key) {
  const u32 place = key - FIRST_PROP;
  if (place < sizeof prop_numbers) out_byte(prop_numbers[place]);
  else if (key < ATOM_COUNT) return false;
  else { out_byte(PROP_NAMED); out_text(STR(ATOM_VALUE(key)), 0); }
  return true;
}
static bool write_name(Key key, bool element) {
  if (element) return write_prop(key);  //? host_commit
  out_text(STR(ATOM_VALUE(key)), 1);
  return true;
}

static void write_value(Value v, const Around* up);

static void write_properties(Value v, const Around* here, bool element) {
  Shape* s = OBJ(v)->shape;
  bool plain = OBJ(v)->cell.kind == K_OBJECT;
  for (u32 i = 0; i < s->cell.length && plain; i++) plain = ATOM(s->props->items[i].key).index == NOT_INDEX;
  if (plain) for (u32 i = 0; i < s->cell.length; i++) {
    const Prop p = s->props->items[i];
    if (!(p.flags & P_ENUMERABLE) || is_symbol_key(p.key)) continue;
    const Value item = sent_form(OBJ(v)->shape == s && !(p.flags & P_ACCESSOR) ? *slot(OBJ(v), i) : js_get(v, p.key), ATOM_VALUE(p.key));
    if (!is_left_out(item) && write_name(p.key, element)) write_value(item, here);
  }
  else {
    const Value names = js_own_keys(v, KEYS_STRINGS | KEYS_ENUMERABLE);
    for (u32 i = 0; i < ARR(names)->obj.cell.length; i++) {
      const Key key = js_atom(ARR(names)->items->items[i]);
      const Value item = sent_form(js_get(v, key), ATOM_VALUE(key));
      if (!is_left_out(item) && write_name(key, element)) write_value(item, here);
    }
  }
  out_byte(V_END);
}

static void write_value(Value v, const Around* up) {
  if (is_string(v)) { out_byte(V_STRING); out_text(STR(v), 0); return; }
  if (is_number(v)) { out_number(to_double(v)); return; }
  if (is_bool(v)) { out_byte(v == JS_TRUE ? V_TRUE : V_FALSE); return; }
  if (is_bigint(v)) js_type_error("Cannot serialize BigInts");
  if (v == JS_NULL || is_left_out(v)) { out_byte(V_NULL); return; }
  js_enter();
  for (const Around* at = up; at; at = at->up) if (at->value == v) js_type_error("Converting circular structure to JSON");
  const Around here = { up, v, up ? up->depth + 1 : 0 };
  if (here.depth >= DEEPEST_VALUE) js_error(PROTO_RANGE_ERROR, "value is nested too deeply");
  if (js_is_array(v)) {
    out_byte(V_ARRAY);
    const u32 length = array_like_length(v);
    for (u32 i = 0; i < length; i++) write_value(sent_form(js_elem(v, number(i)), number(i)), &here);
  } else {
    out_byte(V_OBJECT);
    write_properties(v, &here, false);
    return;
  }
  out_byte(V_END);
}

// Appends a value to the outgoing bytes and returns where it starts. A message written while this one
// is, as from a getter, goes in its place, so nothing is sent before its value is complete.
static size_t write_message(Value v, void (*write)(Value)) {
  const size_t from = S->out.length;
  Try frame;
  if (js_try(&frame)) { S->out.length = from; js_throw(S->exception); }
  write(v);
  js_leave(&frame);
  return from;
}
static void write_sent(Value v) {
  v = sent_form(v, EMPTY_STRING);
  if (is_left_out(v)) js_type_error("the value has no JSON form");
  write_value(v, NULL);
}
// The bytes since `from`, which the host reads before anything else is written.
static InkBytes take_message(size_t from) {
  const InkBytes message = { S->out.data + from, S->out.length - from };
  S->out.length = from;
  return message;
}

// The message being delivered.

static const u8* in_bytes(size_t length) {
  if (length > S->in.length) die("InternalError: a message ended early");
  S->in.data += length;
  S->in.length -= length;
  return S->in.data - length;
}
static u64 in_varint(void) {
  u64 v = 0;
  for (int shift = 0; shift < 64; shift += 7) {
    const u8 b = *in_bytes(1);
    v |= (u64)(b & 127) << shift;
    if (b < 128) break;
  }
  return v;
}
// The start of a text says enough about a message that does not fit.
#define SHORT_TEXT 256
static Str* in_text(size_t length) { return str_utf8(in_bytes(length), S->in_short && length > SHORT_TEXT ? SHORT_TEXT : length); }

static Value read_value(u8 tag) {
  switch (tag) {
    case V_STRING: return string(in_text(in_varint()));
    case V_UNSIGNED: return number(in_varint());
    case V_NEGATIVE: return number(-(double)in_varint() - 1);
    case V_FLOAT: { double d; memcpy(&d, in_bytes(8), 8); return number(d); }
    case V_FALSE: return JS_FALSE;
    case V_TRUE: return JS_TRUE;
    case V_ARRAY: {
      const Value list = js_array(0, NULL);
      for (u8 next; (next = *in_bytes(1)) != V_END;) array_push(ARR(list), read_value(next));
      return list;
    }
    case V_OBJECT: {
      const Value o = js_plain();
      for (u64 length; (length = in_varint());) {
        const Key key = js_atom(string(in_text(length - 1)));
        js_define(o, key, read_value(*in_bytes(1)), P_PLAIN);
      }
      return o;
    }
    default: return JS_NULL;
  }
}
