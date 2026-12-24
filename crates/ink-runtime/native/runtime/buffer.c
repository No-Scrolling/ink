// ArrayBuffer, the typed arrays and DataView.

#define MOST_BYTES (1u << 27)
#define TRACKING 0xffffffffu

// `data` holds `length` bytes. A buffer that can be resized can grow to `most`.
typedef struct Buffer { Obj obj; Bytes* data; u32 length, most; bool resizable, detached; } Buffer;
// A typed array or a DataView. `length` counts elements, or is TRACKING to reach the buffer's end.
typedef struct View { Obj obj; Buffer* buffer; u32 offset, length; u8 type; } View;

// In the order of their prototypes.
enum Element { E_INT8, E_UINT8, E_UINT8C, E_INT16, E_UINT16, E_INT32, E_UINT32, E_FLOAT16, E_FLOAT32, E_FLOAT64, E_BIGINT64, E_BIGUINT64 };
static const u8 element_shifts[] = { 0, 0, 0, 1, 1, 2, 2, 1, 2, 3, 3, 3 };
INLINE bool holds_bigints(u32 type) { return type >= E_BIGINT64; }

static void mark_buffer(Obj* o) { mark_cell(((Buffer*)o)->data); }
static void mark_view(Obj* o) { mark_cell(((View*)o)->buffer); }

static double to_index(Value v) {
  const double i = is_undefined(v) ? 0 : to_integer(v);
  if (i < 0 || i > 9007199254740991.0) js_error(PROTO_RANGE_ERROR, "Invalid offset or length");
  return i;
}

static Bytes* bytes_replace(double length, const Bytes* old) {
  if (length > MOST_BYTES) js_error(PROTO_RANGE_ERROR, "Array buffer allocation failed");
  Bytes* data = gc_replace(sizeof(Bytes) + (size_t)length, K_BYTES, old);
  data->cell.length = length;
  return data;
}
static Bytes* bytes_new(double length) { return bytes_replace(length, NULL); }

static Buffer* buffer_new(double length) {
  Bytes* data = bytes_new(length);
  Buffer* b = (Buffer*)object_alloc(sizeof(Buffer), K_BUFFER, PROTO_BUFFER);
  b->data = data;
  b->length = b->most = length;
  return b;
}

static Buffer* buffer_of(Value v) {
  if (!is_kind(v, K_BUFFER)) js_type_error("Receiver is not an ArrayBuffer");
  return (Buffer*)OBJ(v);
}
static Buffer* attached_buffer(Value v) {
  Buffer* b = buffer_of(v);
  if (b->detached) js_type_error("ArrayBuffer is detached");
  return b;
}

// What `SpeciesConstructor` finds, or undefined for the default.
static Value species_of(Value o) {
  const Value constructor = js_get(o, A_constructor);
  if (is_undefined(constructor)) return UNDEFINED;
  if (!is_object(constructor)) js_type_error("The constructor property is not an object");
  const Value species = js_get(constructor, SYM_species);
  if (is_nullish(species)) return UNDEFINED;
  if (!is_constructor(species)) js_type_error("Species is not a constructor");
  return species;
}

// ArrayBuffer

//: new ArrayBuffer(1) BUFFER
static Value buffer_construct(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = js_take_new_target();
  if (self != HOLE) js_type_error("Constructor ArrayBuffer requires 'new'");
  const double length = to_index(argv[0]);
  double most = -1;
  if (is_object(argv[1])) {
    const Value wanted = js_get(argv[1], A_maxByteLength);
    if (!is_undefined(wanted)) {
      most = to_index(wanted);
      if (length > most) js_error(PROTO_RANGE_ERROR, "Invalid array buffer length");
    }
  }
  Shape* shape = shape_for(target, PROTO_BUFFER);
  if (most > MOST_BYTES) js_error(PROTO_RANGE_ERROR, "Array buffer allocation failed");
  Buffer* b = buffer_new(length);
  b->obj.shape = shape;
  if (most >= 0) { b->resizable = true; b->most = most; }
  return object(b);
}
//= ArrayBuffer.prototype[Symbol.toStringTag] "ArrayBuffer"

//: ArrayBuffer.isView(1) B
static Value buffer_is_view(Function* f, Value self, u32 argc, const Value* argv) { return boolean(is_kind(argv[0], K_TYPED) || is_kind(argv[0], K_VIEW)); }
//: get ArrayBuffer.prototype.byteLength(0) I
static Value buffer_byte_length(Function* f, Value self, u32 argc, const Value* argv) { return integer(buffer_of(self)->length); }
//: get ArrayBuffer.prototype.maxByteLength(0) I
static Value buffer_max_byte_length(Function* f, Value self, u32 argc, const Value* argv) { const Buffer* b = buffer_of(self); return integer(b->resizable && !b->detached ? b->most : b->length); }
//: get ArrayBuffer.prototype.resizable(0) B
static Value buffer_resizable(Function* f, Value self, u32 argc, const Value* argv) { return boolean(buffer_of(self)->resizable); }
//: get ArrayBuffer.prototype.detached(0) B
static Value buffer_detached(Function* f, Value self, u32 argc, const Value* argv) { return boolean(buffer_of(self)->detached); }

static void buffer_set_length(Buffer* b, u32 length) {
  Bytes* data = bytes_replace(length, b->data);
  memcpy(data->bytes, b->data->bytes, length < b->length ? length : b->length);
  b->data = data;
  b->length = length;
}

//: ArrayBuffer.prototype.resize(1) U
static Value buffer_resize(Function* f, Value self, u32 argc, const Value* argv) {
  Buffer* b = buffer_of(self);
  if (!b->resizable) js_type_error("ArrayBuffer is not resizable");
  const double length = to_index(argv[0]);
  if (b->detached) js_type_error("ArrayBuffer is detached");
  if (length > b->most) js_error(PROTO_RANGE_ERROR, "Invalid array buffer length");
  buffer_set_length(b, length);
  return UNDEFINED;
}

static Value buffer_move(Value self, Value wanted, bool fixed) {
  Buffer* b = buffer_of(self);
  const double length = is_undefined(wanted) ? b->length : to_index(wanted);
  if (b->detached) js_type_error("ArrayBuffer is detached");
  const bool resizable = b->resizable && !fixed;
  if (length > (resizable ? b->most : MOST_BYTES)) js_error(PROTO_RANGE_ERROR, "Invalid array buffer length");
  if (length != b->length) buffer_set_length(b, length);
  Buffer* to = (Buffer*)object_alloc(sizeof(Buffer), K_BUFFER, PROTO_BUFFER);
  to->data = b->data;
  to->length = length;
  to->most = resizable ? b->most : length;
  to->resizable = resizable;
  b->data = NULL;
  b->length = b->most = 0;
  b->detached = true;
  return object(to);
}
//: ArrayBuffer.prototype.transfer(0) O
static Value buffer_transfer(Function* f, Value self, u32 argc, const Value* argv) { return buffer_move(self, argv[0], false); }
//: ArrayBuffer.prototype.transferToFixedLength(0) O
static Value buffer_transfer_fixed(Function* f, Value self, u32 argc, const Value* argv) { return buffer_move(self, argv[0], true); }

//: ArrayBuffer.prototype.slice(2) O
static Value buffer_slice(Function* f, Value self, u32 argc, const Value* argv) {
  Buffer* b = attached_buffer(self);
  const double length = b->length, start = relative_index(argv[0], length, 0), end = relative_index(argv[1], length, length);
  const u32 count = end > start ? end - start : 0;
  const Value species = species_of(self);
  const Value made = is_undefined(species) ? object(buffer_new(count)) : js_construct(species, 1, ARGUMENTS(number(count)), species);
  Buffer* to = attached_buffer(made);
  if (made == self || to->length < count) js_type_error("ArrayBuffer species gave an unsuitable buffer");
  if (b->detached) js_type_error("ArrayBuffer is detached");
  if (start < b->length) memcpy(to->data->bytes, b->data->bytes + (u32)start, count < b->length - start ? count : b->length - (u32)start);
  return made;
}

// Elements

static Value element_read(const u8* at, u32 type) {
  switch (type) {
    case E_INT8: return integer(*(const int8_t*)at);
    case E_UINT8: case E_UINT8C: return integer(*at);
    case E_INT16: { int16_t v; memcpy(&v, at, 2); return integer(v); }
    case E_UINT16: { uint16_t v; memcpy(&v, at, 2); return integer(v); }
    case E_INT32: { i32 v; memcpy(&v, at, 4); return integer(v); }
    case E_UINT32: { u32 v; memcpy(&v, at, 4); return number(v); }
    case E_FLOAT16: { __fp16 v; memcpy(&v, at, 2); return number(isnan((double)v) ? NAN : (double)v); } //? float16_construct get_float16 set_float16
    case E_FLOAT32: { float v; memcpy(&v, at, 4); return number(isnan(v) ? NAN : v); }
    default: {
      u64 v;
      memcpy(&v, at, 8);
      if (holds_bigints(type)) return bigint_from64(v, type == E_BIGINT64);  //? BIGINT
      double d;
      memcpy(&d, &v, 8);
      return number(isnan(d) ? NAN : d);
    }
  }
}

// The value an element is given, which converting may run the program for.
static Value element_value(Value v, u32 type) {
  if (holds_bigints(type)) return to_bigint(v);  //? BIGINT
  return is_number(v) ? v : number(js_number(v));
}

// Writes what `element_value` gave.
static void element_write(u8* at, u32 type, Value v) {
  if (holds_bigints(type)) { const u64 bits = bigint_low64(v); memcpy(at, &bits, 8); return; }  //? BIGINT
  const double d = to_double(v);
  switch (type) {
    case E_UINT8C: *at = d > 0 ? d < 255 ? nearbyint(d) : 255 : 0; return;
    case E_FLOAT16: { const __fp16 h = d; memcpy(at, &h, 2); return; } //? float16_construct get_float16 set_float16
    case E_FLOAT32: { const float f = d; memcpy(at, &f, 4); return; }
    case E_FLOAT64: memcpy(at, &d, 8); return;
    default: { const i32 i = to_int32(d); memcpy(at, &i, 1u << element_shifts[type]); }
  }
}

// How many elements a view has now, or -1 when its buffer no longer holds it.
static i64 view_length(const View* v) {
  const Buffer* b = v->buffer;
  if (b->detached || v->offset > b->length) return -1;
  const u32 shift = element_shifts[v->type];
  if (v->length == TRACKING) return (b->length - v->offset) >> shift;
  return v->offset + ((u64)v->length << shift) > b->length ? -1 : (i64)v->length;
}

INLINE u8* element_at(const View* v, u32 index) { return v->buffer->data->bytes + v->offset + ((size_t)index << element_shifts[v->type]); }

// What the parts of the runtime for every object call.

static Value typed_get(Obj* o, u32 index) {
  const View* v = (const View*)o;
  return index < view_length(v) ? element_read(element_at(v, index), v->type) : UNDEFINED;
}

static void typed_set(Obj* o, u32 index, Value value) {
  const View* v = (const View*)o;
  value = element_value(value, v->type);
  if (index < view_length(v)) element_write(element_at(v, index), v->type, value);
}

static u32 typed_length(Obj* o) {
  const i64 length = view_length((const View*)o);
  return length > 0 ? length : 0;
}

// Whether a property name is that of a number, which a typed array then answers for by itself.
static bool numeric_key(Key key, double* index) {
  if (ATOM(key).index != NOT_INDEX) { *index = ATOM(key).index; return true; }
  if (is_symbol_key(key)) return false;
  const Str* s = STR(ATOM_VALUE(key));
  if (!s->cell.length) return false;
  const u32 first = str_at(s, 0);
  if (first != '-' && first != 'I' && first != 'N' && first - '0' > 9) return false;
  // "-0" is one too, though it does not come back from the number.
  *index = -1;
  if (s->cell.length == 2 && first == '-' && str_at(s, 1) == '0') return true;
  const double d = string_number(s);
  if (!str_equal(number_text(d), s)) return false;
  if (d >= 0 && d == trunc(d)) *index = d;
  return true;
}

static bool typed_answers(Obj* o, Key key) { double index; return numeric_key(key, &index); }

static enum Exotic typed_property(Obj* o, Key key, Value* value, u32* flags) {
  double index;
  if (!numeric_key(key, &index)) return EX_NONE;
  if (index < 0 || index >= typed_length(o)) return EX_ABSENT;
  *value = typed_get(o, index);
  *flags = P_PLAIN;
  return EX_VALUE;
}

static enum Exotic typed_set_property(Obj* o, Key key, Value value) {
  double index;
  if (!numeric_key(key, &index)) return EX_NONE;
  typed_set(o, index < 0 || index >= TRACKING ? TRACKING : (u32)index, value);
  return EX_VALUE;
}

static enum Exotic typed_delete(Obj* o, Key key) {
  double index;
  if (!numeric_key(key, &index)) return EX_NONE;
  return index >= 0 && index < typed_length(o) ? EX_ABSENT : EX_VALUE;
}

// Typed arrays

static View* view_new(enum Kind kind, Shape* shape, Buffer* buffer, u32 type, u32 offset, u32 length) {
  View* v = (View*)object_alloc(sizeof(View), kind, PROTO_OBJECT);
  v->obj.shape = shape;
  v->buffer = buffer;
  v->type = type;
  v->offset = offset;
  v->length = length;
  return v;
}

static View* typed_new(u32 type, double length) {
  Buffer* b = buffer_new(length * (1u << element_shifts[type]));
  return view_new(K_TYPED, S->plain[PROTO_INT8 + type], b, type, 0, length);
}

static Value typed_from_bytes(const u8* data, size_t length) {
  View* v = typed_new(E_UINT8, length);
  memcpy(v->buffer->data->bytes, data, length);
  return object(v);
}

static View* typed_of(Value v) {
  if (!is_kind(v, K_TYPED)) js_type_error("Receiver is not a typed array");
  return (View*)OBJ(v);
}
// `ValidateTypedArray`, which also gives the length.
static double typed_checked_length(Value v) {
  const i64 length = view_length(typed_of(v));
  if (length < 0) js_type_error("Typed array is out of bounds");
  return length;
}

static void check_contents(u32 a, u32 b) { if (holds_bigints(a) != holds_bigints(b)) js_type_error("Cannot mix BigInt and other typed arrays"); }

static void typed_on_buffer(View* v, Value offset_value, Value length_value) {
  Buffer* b = v->buffer;
  const u32 shift = element_shifts[v->type], size = 1u << shift;
  const double offset = to_index(offset_value);
  if (fmod(offset, size)) js_error(PROTO_RANGE_ERROR, "Start offset is not a multiple of the element size");
  const double length = is_undefined(length_value) ? -1 : to_index(length_value);
  if (b->detached) js_type_error("ArrayBuffer is detached");
  if (length < 0) {
    if (!b->resizable && b->length % size) js_error(PROTO_RANGE_ERROR, "Byte length is not a multiple of the element size");
    if (offset > b->length) js_error(PROTO_RANGE_ERROR, "Start offset is outside the buffer");
    v->length = b->resizable ? TRACKING : (b->length - (u32)offset) >> shift;
  } else {
    if (offset + length * size > b->length) js_error(PROTO_RANGE_ERROR, "Invalid typed array length");
    v->length = length;
  }
  v->offset = offset;
}

static Value typed_construct(Value self, const Value* argv, enum Proto proto) {
  // Links %TypedArray%, which the constructors inherit from.
  (void)B_typed_abstract;
  const Value target = js_take_new_target();
  if (self != HOLE) js_type_error("Constructor requires 'new'");
  const u32 type = proto - PROTO_INT8, shift = element_shifts[type];
  const Value from = argv[0];
  if (!is_object(from)) {
    const double length = to_index(from);
    Shape* shape = shape_for(target, proto);
    View* v = typed_new(type, length);
    v->obj.shape = shape;
    return object(v);
  }
  Shape* shape = shape_for(target, proto);
  if (is_kind(from, K_BUFFER)) {
    View* v = view_new(K_TYPED, shape, (Buffer*)OBJ(from), type, 0, 0);
    typed_on_buffer(v, argv[1], argv[2]);
    return object(v);
  }
  Value list = from;
  double length;
  if (is_kind(from, K_TYPED)) {
    length = typed_checked_length(from);
    check_contents(type, ((View*)OBJ(from))->type);
  } else {
    const Value method = js_get(from, SYM_iterator);
    if (!is_nullish(method)) {
      list = js_array(0, NULL);
      Iterator it = { 0 };
      it.source = js_call0(method, from);
      if (!is_object(it.source)) js_type_error("Result of the Symbol.iterator method is not an object");
      it.next = js_get(it.source, A_next);
      open_iterator(&it);
      for (Value v; (v = js_step(&it)) != HOLE;) array_push(ARR(list), v);
    }
    length = length_of(list);
  }
  View* v = typed_new(type, length);
  v->obj.shape = shape;
  for (u32 k = 0; k < length; k++) typed_set(&v->obj, k, get_at(list, k));
  return object(v);
}

//: new TypedArray(0) TYPED
static Value typed_abstract(Function* f, Value self, u32 argc, const Value* argv) { js_type_error("Abstract class TypedArray not directly constructable"); }

//: new Int8Array(3) INT8
static Value int8_construct(Function* f, Value self, u32 argc, const Value* argv) { return typed_construct(self, argv, PROTO_INT8); }
//: new Uint8Array(3) UINT8
static Value uint8_construct(Function* f, Value self, u32 argc, const Value* argv) { return typed_construct(self, argv, PROTO_UINT8); }
//: new Uint8ClampedArray(3) UINT8C
static Value uint8c_construct(Function* f, Value self, u32 argc, const Value* argv) { return typed_construct(self, argv, PROTO_UINT8C); }
//: new Int16Array(3) INT16
static Value int16_construct(Function* f, Value self, u32 argc, const Value* argv) { return typed_construct(self, argv, PROTO_INT16); }
//: new Uint16Array(3) UINT16
static Value uint16_construct(Function* f, Value self, u32 argc, const Value* argv) { return typed_construct(self, argv, PROTO_UINT16); }
//: new Int32Array(3) INT32
static Value int32_construct(Function* f, Value self, u32 argc, const Value* argv) { return typed_construct(self, argv, PROTO_INT32); }
//: new Uint32Array(3) UINT32
static Value uint32_construct(Function* f, Value self, u32 argc, const Value* argv) { return typed_construct(self, argv, PROTO_UINT32); }
//: new Float16Array(3) FLOAT16
static Value float16_construct(Function* f, Value self, u32 argc, const Value* argv) { return typed_construct(self, argv, PROTO_FLOAT16); }
//: new Float32Array(3) FLOAT32
static Value float32_construct(Function* f, Value self, u32 argc, const Value* argv) { return typed_construct(self, argv, PROTO_FLOAT32); }
//: new Float64Array(3) FLOAT64
static Value float64_construct(Function* f, Value self, u32 argc, const Value* argv) { return typed_construct(self, argv, PROTO_FLOAT64); }
// Naming PROTO_BIGINT brings in the parts of the runtime for BigInts.
//: new BigInt64Array(3) BIGINT64
static Value bigint64_construct(Function* f, Value self, u32 argc, const Value* argv) { (void)PROTO_BIGINT; return typed_construct(self, argv, PROTO_BIGINT64); }
//: new BigUint64Array(3) BIGUINT64
static Value biguint64_construct(Function* f, Value self, u32 argc, const Value* argv) { (void)PROTO_BIGINT; return typed_construct(self, argv, PROTO_BIGUINT64); }
//= Int8Array.BYTES_PER_ELEMENT 1
//= Int8Array.prototype.BYTES_PER_ELEMENT 1
//= Uint8Array.BYTES_PER_ELEMENT 1
//= Uint8Array.prototype.BYTES_PER_ELEMENT 1
//= Uint8ClampedArray.BYTES_PER_ELEMENT 1
//= Uint8ClampedArray.prototype.BYTES_PER_ELEMENT 1
//= Int16Array.BYTES_PER_ELEMENT 2
//= Int16Array.prototype.BYTES_PER_ELEMENT 2
//= Uint16Array.BYTES_PER_ELEMENT 2
//= Uint16Array.prototype.BYTES_PER_ELEMENT 2
//= Int32Array.BYTES_PER_ELEMENT 4
//= Int32Array.prototype.BYTES_PER_ELEMENT 4
//= Uint32Array.BYTES_PER_ELEMENT 4
//= Uint32Array.prototype.BYTES_PER_ELEMENT 4
//= Float16Array.BYTES_PER_ELEMENT 2
//= Float16Array.prototype.BYTES_PER_ELEMENT 2
//= Float32Array.BYTES_PER_ELEMENT 4
//= Float32Array.prototype.BYTES_PER_ELEMENT 4
//= Float64Array.BYTES_PER_ELEMENT 8
//= Float64Array.prototype.BYTES_PER_ELEMENT 8
//= BigInt64Array.BYTES_PER_ELEMENT 8
//= BigInt64Array.prototype.BYTES_PER_ELEMENT 8
//= BigUint64Array.BYTES_PER_ELEMENT 8
//= BigUint64Array.prototype.BYTES_PER_ELEMENT 8

// `TypedArrayCreate`: constructs, and checks that the result will do.
static Value typed_made(Value constructor, u32 argc, const Value* argv) {
  const Value made = js_construct(constructor, argc, argv, constructor);
  const double length = typed_checked_length(made);
  if (argc == 1 && is_number(argv[0]) && length < to_double(argv[0])) js_type_error("The typed array made is too short");
  return made;
}

static Value typed_species(Value o, u32 argc, const Value* argv) {
  const u32 type = ((View*)OBJ(o))->type;
  const Value species = species_of(o);
  if (is_undefined(species)) {
    if (argc == 1) return object(typed_new(type, to_double(argv[0])));
    View* v = view_new(K_TYPED, S->plain[PROTO_INT8 + type], (Buffer*)OBJ(argv[0]), type, 0, 0);
    typed_on_buffer(v, argv[1], argc > 2 ? argv[2] : UNDEFINED);
    return object(v);
  }
  const Value made = typed_made(species, argc, argv);
  check_contents(type, ((View*)OBJ(made))->type);
  return made;
}
static Value typed_sized(Value o, double length) { return typed_species(o, 1, ARGUMENTS(number(length))); }

//: TypedArray.from(1) O
static Value typed_array_from(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_constructor(self)) js_type_error("TypedArray.from requires a constructor");
  const Value map = argv[1];
  if (!is_undefined(map)) check_callable(map);
  Value list = argv[0];
  if (is_nullish(list)) js_type_error("TypedArray.from requires an array-like object");
  const Value method = js_get(list, SYM_iterator);
  if (!is_nullish(method)) {
    check_callable(method);
    Iterator it = { 0 };
    it.source = js_call0(method, list);
    if (!is_object(it.source)) js_type_error("Result of the Symbol.iterator method is not an object");
    it.next = js_get(it.source, A_next);
    open_iterator(&it);
    list = js_array(0, NULL);
    for (Value v; (v = js_step(&it)) != HOLE;) array_push(ARR(list), v);
  } else list = js_object_of(list);
  const double length = length_of(list);
  const Value made = typed_made(self, 1, ARGUMENTS(number(length)));
  for (double k = 0; k < length; k++) {
    Value v = get_at(list, k);
    if (!is_undefined(map)) v = call_short(map, argv[2], 2, ARGUMENTS(v, number(k), UNDEFINED, UNDEFINED));
    set_at(made, k, v);
  }
  return made;
}
//: TypedArray.of(0) O
static Value typed_array_of(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_constructor(self)) js_type_error("TypedArray.of requires a constructor");
  const Value made = typed_made(self, 1, ARGUMENTS(integer(argc)));
  for (u32 k = 0; k < argc; k++) set_at(made, k, argv[k]);
  return made;
}

//: get TypedArray.prototype.buffer(0) O
static Value typed_buffer(Function* f, Value self, u32 argc, const Value* argv) { return object(typed_of(self)->buffer); }
//: get TypedArray.prototype.length(0) I
static Value typed_get_length(Function* f, Value self, u32 argc, const Value* argv) { return integer(typed_length(&typed_of(self)->obj)); }
//: get TypedArray.prototype.byteLength(0) I
static Value typed_byte_length(Function* f, Value self, u32 argc, const Value* argv) {
  const View* v = typed_of(self);
  return integer(typed_length((Obj*)&v->obj) << element_shifts[v->type]);
}
//: get TypedArray.prototype.byteOffset(0) I
static Value typed_byte_offset(Function* f, Value self, u32 argc, const Value* argv) {
  const View* v = typed_of(self);
  return integer(view_length(v) < 0 ? 0 : v->offset);
}
//: get TypedArray.prototype[Symbol.toStringTag](0) *
static Value typed_tag(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_kind(self, K_TYPED)) return UNDEFINED;
  static const char* const names[] = { "Int8Array", "Uint8Array", "Uint8ClampedArray", "Int16Array", "Uint16Array", "Int32Array", "Uint32Array", "Float16Array", "Float32Array", "Float64Array", "BigInt64Array", "BigUint64Array" };
  const char* name = names[((View*)OBJ(self))->type];
  return string(str_latin(name, strlen(name)));
}

static Value typed_iterator(Value self, u32 kind) {
  typed_checked_length(self);
  return array_iterator(self, kind);
}
//: TypedArray.prototype.values(0) O
//: TypedArray.prototype[Symbol.iterator](0) O
static Value typed_values(Function* f, Value self, u32 argc, const Value* argv) { return typed_iterator(self, LIST_VALUES); }
//: TypedArray.prototype.keys(0) O
static Value typed_keys(Function* f, Value self, u32 argc, const Value* argv) { return typed_iterator(self, LIST_KEYS); }
//: TypedArray.prototype.entries(0) O
static Value typed_entries(Function* f, Value self, u32 argc, const Value* argv) { return typed_iterator(self, LIST_ENTRIES); }

// The methods shared with arrays.

static Value typed_each(Value self, const Value* argv, u32 mode) {
  const double length = typed_checked_length(self);
  check_callable(argv[0]);
  Value a = UNDEFINED;
  if (mode == EACH_MAP) a = typed_sized(self, length);
  if (mode == EACH_FILTER) a = js_array(0, NULL);
  const Value result = each_element(self, length, argv, mode, a, true);
  if (mode != EACH_FILTER) return result;
  const u32 count = ARR(a)->obj.cell.length;
  const Value made = typed_sized(self, count);
  for (u32 k = 0; k < count; k++) typed_set(OBJ(made), k, ARR(a)->items->items[k]);
  return made;
}
//: TypedArray.prototype.forEach(1) U
static Value typed_for_each(Function* f, Value self, u32 argc, const Value* argv) { return typed_each(self, argv, EACH_FOR); }
//: TypedArray.prototype.map(1) O
static Value typed_map(Function* f, Value self, u32 argc, const Value* argv) { return typed_each(self, argv, EACH_MAP); }
//: TypedArray.prototype.filter(1) O
static Value typed_filter(Function* f, Value self, u32 argc, const Value* argv) { return typed_each(self, argv, EACH_FILTER); }
//: TypedArray.prototype.some(1) B
static Value typed_some(Function* f, Value self, u32 argc, const Value* argv) { return typed_each(self, argv, EACH_SOME); }
//: TypedArray.prototype.every(1) B
static Value typed_every(Function* f, Value self, u32 argc, const Value* argv) { return typed_each(self, argv, EACH_EVERY); }
//: TypedArray.prototype.find(1) *
static Value typed_find(Function* f, Value self, u32 argc, const Value* argv) { return typed_each(self, argv, EACH_FIND); }
//: TypedArray.prototype.findIndex(1) D
static Value typed_find_index(Function* f, Value self, u32 argc, const Value* argv) { return typed_each(self, argv, EACH_FIND_INDEX); }
//: TypedArray.prototype.findLast(1) *
static Value typed_find_last(Function* f, Value self, u32 argc, const Value* argv) { return typed_each(self, argv, EACH_FIND_LAST); }
//: TypedArray.prototype.findLastIndex(1) D
static Value typed_find_last_index(Function* f, Value self, u32 argc, const Value* argv) { return typed_each(self, argv, EACH_FIND_LAST_INDEX); }
//: TypedArray.prototype.reduce(1) *
static Value typed_reduce(Function* f, Value self, u32 argc, const Value* argv) { return reduce_elements(self, typed_checked_length(self), argc, argv, false, true); }
//: TypedArray.prototype.reduceRight(1) *
static Value typed_reduce_right(Function* f, Value self, u32 argc, const Value* argv) { return reduce_elements(self, typed_checked_length(self), argc, argv, true, true); }
//: TypedArray.prototype.indexOf(1) D
static Value typed_index_of(Function* f, Value self, u32 argc, const Value* argv) { return search_elements(self, typed_checked_length(self), argc, argv, SEARCH_FIRST); }
//: TypedArray.prototype.lastIndexOf(1) D
static Value typed_last_index_of(Function* f, Value self, u32 argc, const Value* argv) { return search_elements(self, typed_checked_length(self), argc, argv, SEARCH_LAST); }
//: TypedArray.prototype.includes(1) B
static Value typed_includes(Function* f, Value self, u32 argc, const Value* argv) { return search_elements(self, typed_checked_length(self), argc, argv, SEARCH_INCLUDES); }
//: TypedArray.prototype.join(1) S
static Value typed_join(Function* f, Value self, u32 argc, const Value* argv) { return join_elements(self, typed_checked_length(self), argv[0], NULL); }
//: TypedArray.prototype.toLocaleString(0) S
static Value typed_to_locale_string(Function* f, Value self, u32 argc, const Value* argv) { return join_elements(self, typed_checked_length(self), UNDEFINED, argv); }

//: TypedArray.prototype.at(1) *
static Value typed_at(Function* f, Value self, u32 argc, const Value* argv) {
  const double length = typed_checked_length(self);
  double k = to_integer(argv[0]);
  if (k < 0) k += length;
  return k >= 0 && k < length ? typed_get(OBJ(self), k) : UNDEFINED;
}

//: TypedArray.prototype.fill(1) O
static Value typed_fill(Function* f, Value self, u32 argc, const Value* argv) {
  const double length = typed_checked_length(self);
  View* v = (View*)OBJ(self);
  const Value value = element_value(argv[0], v->type);
  const double start = relative_index(argv[1], length, 0);
  double end = relative_index(argv[2], length, length);
  const double now = typed_checked_length(self);
  if (end > now) end = now;
  for (u32 k = start; k < end; k++) element_write(element_at(v, k), v->type, value);
  return self;
}

// Copies `count` elements between views of one type, in one buffer or two.
static void move_elements(const View* to, double at, const View* from, double start, double count) {
  if (count > 0) memmove(element_at(to, at), element_at(from, start), (size_t)count << element_shifts[from->type]);
}

//: TypedArray.prototype.copyWithin(2) O
static Value typed_copy_within(Function* f, Value self, u32 argc, const Value* argv) {
  const double length = typed_checked_length(self);
  const double to = relative_index(argv[0], length, 0), from = relative_index(argv[1], length, 0), end = relative_index(argv[2], length, length);
  double count = end - from < length - to ? end - from : length - to;
  if (count > 0) {
    const double now = typed_checked_length(self);
    if (count > now - from) count = now - from;
    if (count > now - to) count = now - to;
    move_elements((View*)OBJ(self), to, (View*)OBJ(self), from, count);
  }
  return self;
}

//: TypedArray.prototype.reverse(0) O
static Value typed_reverse(Function* f, Value self, u32 argc, const Value* argv) {
  const double length = typed_checked_length(self);
  for (double i = 0, j = length - 1; i < j; i++, j--) {
    const Value low = typed_get(OBJ(self), i);
    typed_set(OBJ(self), i, typed_get(OBJ(self), j));
    typed_set(OBJ(self), j, low);
  }
  return self;
}

// A new typed array of the same type, whatever the species.
static Value typed_same(Value o, double length) { return object(typed_new(((View*)OBJ(o))->type, length)); }

//: TypedArray.prototype.toReversed(0) O
static Value typed_to_reversed(Function* f, Value self, u32 argc, const Value* argv) {
  const double length = typed_checked_length(self);
  const Value made = typed_same(self, length);
  for (u32 k = 0; k < length; k++) typed_set(OBJ(made), k, typed_get(OBJ(self), length - 1 - k));
  return made;
}

//: TypedArray.prototype.with(2) O
static Value typed_with(Function* f, Value self, u32 argc, const Value* argv) {
  const double length = typed_checked_length(self);
  double index = to_integer(argv[0]);
  if (index < 0) index += length;
  const Value value = element_value(argv[1], ((View*)OBJ(self))->type);
  if (index < 0 || index >= typed_length(OBJ(self))) js_error(PROTO_RANGE_ERROR, "Invalid typed array index");
  const Value made = typed_same(self, length);
  for (u32 k = 0; k < length; k++) typed_set(OBJ(made), k, k == index ? value : typed_get(OBJ(self), k));
  return made;
}

// Numbers in order, with -0 before 0 and NaN at the end.
static bool typed_before(Value a, Value b) {
  if (is_bigint(a)) return bigint_compare(a, b) < 0;  //? BIGINT
  const double x = to_double(a), y = to_double(b);
  return x < y || (isnan(y) && !isnan(x)) || (x == 0 && y == 0 && signbit(x) && !signbit(y));
}

// Sorts `from` into `to`, which may be the same.
static void typed_sort_into(Value from, Value to, u32 length, Value compare) {
  Vector* values = vector_new(length);
  Vector* spare = vector_new(length / 2);
  for (u32 k = 0; k < length; k++) values->items[k] = typed_get(OBJ(from), k);
  merge_sort(values->items, spare->items, length, 1, is_undefined(compare) ? HOLE : compare);
  for (u32 k = 0; k < length; k++) typed_set(OBJ(to), k, values->items[k]);
}
//: TypedArray.prototype.sort(1) O
static Value typed_sort(Function* f, Value self, u32 argc, const Value* argv) {
  check_comparison(argv[0]);
  typed_sort_into(self, self, typed_checked_length(self), argv[0]);
  return self;
}
//: TypedArray.prototype.toSorted(1) O
static Value typed_to_sorted(Function* f, Value self, u32 argc, const Value* argv) {
  check_comparison(argv[0]);
  const u32 length = typed_checked_length(self);
  const Value made = typed_same(self, length);
  typed_sort_into(self, made, length, argv[0]);
  return made;
}

//: TypedArray.prototype.set(1) U
static Value typed_set_all(Function* f, Value self, u32 argc, const Value* argv) {
  View* to = typed_of(self);
  const double offset = to_integer(argv[1]);
  if (offset < 0) js_error(PROTO_RANGE_ERROR, "Offset is out of bounds");
  const double length = typed_checked_length(self);
  Value from = argv[0];
  if (is_kind(from, K_TYPED)) {
    View* source = (View*)OBJ(from);
    const double count = typed_checked_length(from);
    if (offset + count > length) js_error(PROTO_RANGE_ERROR, "Source is too large");
    check_contents(to->type, source->type);
    if (source->type == to->type) { move_elements(to, offset, source, 0, count); return UNDEFINED; }
    // Elements of another size in the same buffer would be overwritten before they are read.
    if (source->buffer == to->buffer) {
      View* copy = typed_new(source->type, count);
      move_elements(copy, 0, source, 0, count);
      from = object(copy);
    }
    for (u32 k = 0; k < count; k++) typed_set(&to->obj, offset + k, typed_get(OBJ(from), k));
    return UNDEFINED;
  }
  from = js_object_of(from);
  const double count = length_of(from);
  if (offset + count > length) js_error(PROTO_RANGE_ERROR, "Source is too large");
  for (double k = 0; k < count; k++) typed_set(&to->obj, offset + k, get_at(from, k));
  return UNDEFINED;
}

//: TypedArray.prototype.slice(2) O
static Value typed_slice(Function* f, Value self, u32 argc, const Value* argv) {
  const double length = typed_checked_length(self), start = relative_index(argv[0], length, 0), end = relative_index(argv[1], length, length);
  const double count = end > start ? end - start : 0;
  const Value made = typed_sized(self, count);
  if (!count) return made;
  const double now = typed_checked_length(self), some = count < now - start ? count : now - start;
  const View *source = (View*)OBJ(self), *to = (View*)OBJ(made);
  if (source->type != to->type) for (u32 k = 0; k < some; k++) typed_set(OBJ(made), k, typed_get(OBJ(self), start + k));
  // Byte by byte from the start, which is what happens when the two overlap.
  else for (size_t i = 0, bytes = some > 0 ? (size_t)some << element_shifts[to->type] : 0; i < bytes; i++) element_at(to, 0)[i] = element_at(source, start)[i];
  return made;
}

//: TypedArray.prototype.subarray(2) O
static Value typed_subarray(Function* f, Value self, u32 argc, const Value* argv) {
  const View* v = typed_of(self);
  const double length = typed_length(OBJ(self)), start = relative_index(argv[0], length, 0), end = relative_index(argv[1], length, length);
  const Value offset = number(v->offset + start * (1u << element_shifts[v->type]));
  const bool tracking = v->length == TRACKING && is_undefined(argv[1]);
  return typed_species(self, tracking ? 2 : 3, ARGUMENTS(object(v->buffer), offset, number(end > start ? end - start : 0), UNDEFINED));
}

// DataView

//: new DataView(1) VIEW
static Value dataview_construct(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = js_take_new_target();
  if (self != HOLE) js_type_error("Constructor DataView requires 'new'");
  Buffer* b = buffer_of(argv[0]);
  const double offset = to_index(argv[1]);
  if (b->detached) js_type_error("ArrayBuffer is detached");
  if (offset > b->length) js_error(PROTO_RANGE_ERROR, "Start offset is outside the buffer");
  const bool given = !is_undefined(argv[2]);
  const double length = given ? to_index(argv[2]) : b->resizable ? TRACKING : b->length - offset;
  if (given && offset + length > b->length) js_error(PROTO_RANGE_ERROR, "Invalid DataView length");
  Shape* shape = shape_for(target, PROTO_VIEW);
  View* v = view_new(K_VIEW, shape, b, E_UINT8, offset, length);
  if (b->detached) js_type_error("ArrayBuffer is detached");
  if (view_length(v) < 0) js_error(PROTO_RANGE_ERROR, "Invalid DataView length");
  return object(v);
}
//= DataView.prototype[Symbol.toStringTag] "DataView"

static View* dataview_of(Value v) {
  if (!is_kind(v, K_VIEW)) js_type_error("Receiver is not a DataView");
  return (View*)OBJ(v);
}
static u32 dataview_length(const View* v) {
  const i64 length = view_length(v);
  if (length < 0) js_type_error("DataView is out of bounds");
  return length;
}
//: get DataView.prototype.buffer(0) O
static Value dataview_buffer(Function* f, Value self, u32 argc, const Value* argv) { return object(dataview_of(self)->buffer); }
//: get DataView.prototype.byteLength(0) I
static Value dataview_byte_length(Function* f, Value self, u32 argc, const Value* argv) { return integer(typed_length(&dataview_of(self)->obj)); }
//: get DataView.prototype.byteOffset(0) I
static Value dataview_byte_offset(Function* f, Value self, u32 argc, const Value* argv) {
  const View* v = dataview_of(self);
  return integer(view_length(v) < 0 ? 0 : v->offset);
}

// `getInt8` and the rest, and with `write` `setInt8` and the rest.
static Value dataview_access(Value self, const Value* argv, u32 type, bool write) {
  const View* v = dataview_of(self);
  const double index = to_index(argv[0]);
  const Value value = write ? element_value(argv[1], type) : UNDEFINED;
  const bool little = js_truthy(argv[write ? 2 : 1]);
  const u32 size = 1u << element_shifts[type];
  if (index + size > dataview_length(v)) js_error(PROTO_RANGE_ERROR, "Offset is outside the bounds of the DataView");
  u8* at = v->buffer->data->bytes + v->offset + (u32)index;
  u8 bytes[8];
  if (write) element_write(bytes, type, value);
  else memcpy(bytes, at, size);
  if (!little) for (u32 i = 0; i < size / 2; i++) { const u8 byte = bytes[i]; bytes[i] = bytes[size - 1 - i]; bytes[size - 1 - i] = byte; }
  if (!write) return element_read(bytes, type);
  memcpy(at, bytes, size);
  return UNDEFINED;
}
//: DataView.prototype.getInt8(1) I
static Value get_int8(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_INT8, false); }
//: DataView.prototype.getUint8(1) I
static Value get_uint8(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_UINT8, false); }
//: DataView.prototype.getInt16(1) I
static Value get_int16(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_INT16, false); }
//: DataView.prototype.getUint16(1) I
static Value get_uint16(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_UINT16, false); }
//: DataView.prototype.getInt32(1) I
static Value get_int32(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_INT32, false); }
//: DataView.prototype.getUint32(1) D
static Value get_uint32(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_UINT32, false); }
//: DataView.prototype.getFloat16(1) D
static Value get_float16(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_FLOAT16, false); }
//: DataView.prototype.getFloat32(1) D
static Value get_float32(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_FLOAT32, false); }
//: DataView.prototype.getFloat64(1) D
static Value get_float64(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_FLOAT64, false); }
//: DataView.prototype.getBigInt64(1) G
static Value get_bigint64(Function* f, Value self, u32 argc, const Value* argv) { (void)PROTO_BIGINT; return dataview_access(self, argv, E_BIGINT64, false); }
//: DataView.prototype.getBigUint64(1) G
static Value get_biguint64(Function* f, Value self, u32 argc, const Value* argv) { (void)PROTO_BIGINT; return dataview_access(self, argv, E_BIGUINT64, false); }
//: DataView.prototype.setInt8(2) U
static Value set_int8(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_INT8, true); }
//: DataView.prototype.setUint8(2) U
static Value set_uint8(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_UINT8, true); }
//: DataView.prototype.setInt16(2) U
static Value set_int16(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_INT16, true); }
//: DataView.prototype.setUint16(2) U
static Value set_uint16(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_UINT16, true); }
//: DataView.prototype.setInt32(2) U
static Value set_int32(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_INT32, true); }
//: DataView.prototype.setUint32(2) U
static Value set_uint32(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_UINT32, true); }
//: DataView.prototype.setFloat16(2) U
static Value set_float16(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_FLOAT16, true); }
//: DataView.prototype.setFloat32(2) U
static Value set_float32(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_FLOAT32, true); }
//: DataView.prototype.setFloat64(2) U
static Value set_float64(Function* f, Value self, u32 argc, const Value* argv) { return dataview_access(self, argv, E_FLOAT64, true); }
//: DataView.prototype.setBigInt64(2) U
static Value set_bigint64(Function* f, Value self, u32 argc, const Value* argv) { (void)PROTO_BIGINT; return dataview_access(self, argv, E_BIGINT64, true); }
//: DataView.prototype.setBigUint64(2) U
static Value set_biguint64(Function* f, Value self, u32 argc, const Value* argv) { (void)PROTO_BIGINT; return dataview_access(self, argv, E_BIGUINT64, true); }
