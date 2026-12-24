// Properties that arrays, functions and strings have without them being in a shape.

enum { ARRAY_FROZEN = 8, ARRAY_SEALED = 16, ARRAY_ARGUMENTS = 32, ARRAY_FIXED_LENGTH = 64, ARRAY_TRIMMED = 128, FUNCTION_REVEALED = 8 };

// A function's `length`, `name` and `prototype` are made the first time anything looks at one of them.
static void function_reveal(Obj* o) {
  if (o->cell.flags & FUNCTION_REVEALED) return;
  o->cell.flags |= FUNCTION_REVEALED;
  const FunctionInfo* info = ((Function*)o)->info;
  const Value f = object(o);
  if (shape_find(o->shape, A_length) < 0) js_define(f, A_length, integer(info->length), P_CONFIGURABLE);
  if (shape_find(o->shape, A_name) < 0) js_define(f, A_name, info->name ? function_name(info->name) : EMPTY_STRING, P_CONFIGURABLE);
  if ((info->flags & (F_GENERATOR | F_ASYNC)) == F_GENERATOR) js_define(f, A_prototype, object(object_new(S->plain[PROTO_GENERATOR], 0)), P_WRITABLE);  //? GENERATOR
  if ((info->flags & (F_GENERATOR | F_ASYNC)) == (F_GENERATOR | F_ASYNC)) js_define(f, A_prototype, object(object_new(S->plain[PROTO_ASYNC_GENERATOR], 0)), P_WRITABLE);  //? ASYNC_GENERATOR
  if ((info->flags & (F_CONSTRUCTOR | F_CLASS | F_BUILTIN)) == F_CONSTRUCTOR) {
    const Value proto = object(object_new(S->plain[PROTO_OBJECT], 4));
    js_define(proto, A_constructor, f, P_WRITABLE | P_CONFIGURABLE);
    js_define(f, A_prototype, proto, P_WRITABLE);
  }
}

static enum Exotic exotic_get(Obj* o, Key key, Value* value, u32* flags) {
  const u32 index = ATOM(key).index;
  switch (o->cell.kind) {
    case K_ARRAY:
      if (key == A_length && !(o->cell.flags & ARRAY_ARGUMENTS)) { *value = integer(o->cell.length); *flags = o->cell.flags & (ARRAY_FROZEN | ARRAY_FIXED_LENGTH) ? 0 : P_WRITABLE; return EX_VALUE; }
      if (index >= o->cell.length || ((Array*)o)->items->items[index] == HOLE) return EX_NONE;
      *value = ((Array*)o)->items->items[index];
      *flags = o->cell.flags & ARRAY_FROZEN ? P_ENUMERABLE : o->cell.flags & ARRAY_SEALED ? P_ENUMERABLE | P_WRITABLE : P_PLAIN;
      return EX_VALUE;
    case K_FUNCTION:
      if (key == A_name || key == A_length || key == A_prototype) function_reveal(o);
      return EX_NONE;
    case K_BOXED: {
      const Value v = ((Boxed*)o)->value;
      if (!is_string(v)) return EX_NONE;
      if (key == A_length) { *value = integer(STR(v)->cell.length); *flags = 0; return EX_VALUE; }
      if (index >= STR(v)->cell.length) return EX_NONE;
      *value = string(str_char(str_at(STR(v), index)));
      *flags = P_ENUMERABLE;
      return EX_VALUE;
    }
    case K_TYPED: return typed_property(o, key, value, flags);  //? TYPED
    default: return EX_NONE;
  }
}

// Sets an own property that is not in the shape. EX_ABSENT means that it cannot be set.
static enum Exotic exotic_set(Obj* o, Key key, Value value) {
  const u32 index = ATOM(key).index;
  if (o->cell.kind == K_TYPED) return typed_set_property(o, key, value);  //? TYPED
  if (o->cell.kind == K_FUNCTION) { if (key == A_name || key == A_length || key == A_prototype) function_reveal(o); return EX_NONE; }
  if (o->cell.kind != K_ARRAY) return EX_NONE;
  Array* a = (Array*)o;
  if (key == A_length && !(o->cell.flags & ARRAY_ARGUMENTS)) {
    const double length = js_number(value);
    if (length != (u32)length) js_error(PROTO_RANGE_ERROR, "Invalid array length");
    if (o->cell.flags & (ARRAY_FROZEN | ARRAY_FIXED_LENGTH)) return EX_ABSENT;
    if (length >= o->cell.length) array_resize(a, length);
    else if (!array_truncate(a, length)) return EX_ABSENT;
    return EX_VALUE;
  }
  if (index == NOT_INDEX) return EX_NONE;
  if (index < o->cell.length) {
    if (a->items->items[index] != HOLE) { if (o->cell.flags & ARRAY_FROZEN) return EX_ABSENT; a->items->items[index] = value; return EX_VALUE; }
    if (shape_find(o->shape, key) >= 0) return EX_NONE;
  }
  if (is_closed(o) || (index >= o->cell.length && o->cell.flags & ARRAY_FIXED_LENGTH)) return EX_ABSENT;
  array_set(a, index, value);
  return EX_VALUE;
}

// Shortens an array, stopping above the last element that cannot be deleted.
static bool array_truncate(Array* a, u32 length) {
  Obj* o = &a->obj;
  u32 stop = length;
  if (o->cell.flags & (ARRAY_FROZEN | ARRAY_SEALED)) for (u32 i = o->cell.length; i > stop; i--) if (a->items->items[i - 1] != HOLE) stop = i;
  for (u32 i = 0; i < o->shape->cell.length; i++) {
    const Prop p = o->shape->props->items[i];
    const u32 index = ATOM(p.key).index;
    if (index != NOT_INDEX && index >= stop && !(p.flags & P_CONFIGURABLE)) stop = index + 1;
  }
  for (u32 i = o->shape->cell.length; i--;) {
    const Key key = o->shape->props->items[i].key;
    const u32 index = ATOM(key).index;
    if (index != NOT_INDEX && index >= stop) js_delete(object(o), key);
  }
  array_resize(a, stop);
  return stop == length;
}

// An element of a typed array can only be given a value.
static bool typed_define(Obj* o, Key key, const Descriptor* d) {
  Value value;
  u32 flags;
  if (exotic_get(o, key, &value, &flags) != EX_VALUE) return false;
  if (d->has & (D_GET | D_SET) || (d->has & ~d->flags & P_PLAIN)) return false;
  if (d->has & D_VALUE) typed_set_property(o, key, d->value);
  return true;
}

static enum Exotic exotic_delete(Obj* o, Key key) {
  const u32 index = ATOM(key).index;
  if (o->cell.kind == K_TYPED) return typed_delete(o, key);  //? TYPED
  if (o->cell.kind == K_FUNCTION) function_reveal(o);
  if (o->cell.kind == K_BOXED) { Value v; u32 flags; return exotic_get(o, key, &v, &flags) == EX_VALUE ? EX_ABSENT : EX_NONE; }
  if (o->cell.kind != K_ARRAY) return EX_NONE;
  if (key == A_length) return EX_ABSENT;
  if (index >= o->cell.length || ((Array*)o)->items->items[index] == HOLE) return EX_NONE;
  if (o->cell.flags & (ARRAY_FROZEN | ARRAY_SEALED)) return EX_ABSENT;
  ((Array*)o)->items->items[index] = HOLE;
  return EX_VALUE;
}

// How many elements come before the names in a list of keys.
static u32 exotic_length(Obj* o) {
  if (o->cell.kind == K_ARRAY) return o->cell.length;
  if (o->cell.kind == K_FUNCTION) function_reveal(o);
  if (o->cell.kind == K_BOXED && is_string(((Boxed*)o)->value)) return STR(((Boxed*)o)->value)->cell.length;
  if (o->cell.kind == K_TYPED) return typed_length(o);  //? TYPED
  return 0;
}
