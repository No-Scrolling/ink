// What `console` writes of a value, and what is said of one that nothing caught. `src/host.js` has the same for
// development builds, with line breaks.

// What a program logs that is not text ends here. Android cuts off a line soon after.
#define MOST_SHOWN 4000
#define DEEPEST_SHOWN 5

typedef struct Shown { Builder* out; u32 end; } Shown;

static void show(const Shown* s, Value v, const Around* up);

// Before each item. False once there is no room for it.
static bool show_next(const Shown* s, u32* count, const char* first) {
  build_text(s->out, (*count)++ ? ", " : first);
  if (s->out->length < s->end) return true;
  build_text(s->out, "...");
  return false;
}

static u32 show_members(const Shown* s, Value v, const Around* here, const char* first) {
  Builder* b = s->out;
  const Value names = js_own_keys(v, KEYS_STRINGS | KEYS_ENUMERABLE);
  u32 count = 0;
  for (u32 i = 0; i < ARR(names)->obj.cell.length; i++) {
    const Key key = js_atom(ARR(names)->items->items[i]);
    Found found;
    // The first line of an error has its name.
    if (key == A_name && is_kind(v, K_ERROR)) continue;
    if (!show_next(s, &count, first)) break;
    build_str(b, STR(ATOM_VALUE(key)));
    build_text(b, ": ");
    // Reading an accessor could do anything.
    if (!own_property(OBJ(v), key, &found) || found.flags & P_ACCESSOR) build_text(b, "[Getter]");
    else show(s, found.value, here);
  }
  return count;
}

static void show_object(const Shown* s, Value v, const Around* here) {
  Builder* b = s->out;
  const Obj* o = OBJ(v);
  u32 count = 0;
  if (is_array(v) || o->cell.kind == K_TYPED) {
    build_text(b, "[");
    const u32 length = array_like_length(v);
    for (u32 i = 0; i < length && show_next(s, &count, ""); i++) show(s, js_elem(v, integer(i)), here);
    build_text(b, "]");
    return;
  }
  if (o->cell.kind == K_MAP || o->cell.kind == K_SET) {
    Collection* c = (Collection*)o;  //? MAP SET
    Vector* table = c->table;  //? MAP SET
    u32 at = 0;
    build_text(b, o->cell.kind == K_MAP ? "Map {" : "Set {");
    for (const Value* entry; (entry = table_next(&table, &at, c->stride)) && show_next(s, &count, " ");) {  //? MAP SET
      show(s, entry[0], here);  //? MAP SET
      if (c->stride == 2) { build_text(b, " => "); show(s, entry[1], here); }  //? MAP SET
    }  //? MAP SET
  } else {
    build_text(b, "{");
    count = show_members(s, v, here, " ");
  }
  build_text(b, count ? " }" : "}");
}

static void show(const Shown* s, Value v, const Around* up) {
  Builder* b = s->out;
  if (is_string(v) && up) { build_text(b, "\""); build_str(b, STR(v)); build_text(b, "\""); return; }
  if (is_symbol(v)) { build_str(b, STR(symbol_text(v))); return; }
  if (is_function(v)) {
    Found name;
    if (is_builtin(v)) v = builtin_value((u32)v);
    build_text(b, "[Function");
    if (own_property(OBJ(v), A_name, &name) && is_string(name.value) && STR(name.value)->cell.length) { build_text(b, " "); build_str(b, STR(name.value)); }
    build_text(b, "]");
    return;
  }
  if (is_kind(v, K_PROXY)) v = ((Proxy*)OBJ(v))->target;  //? PROXY
  if (is_kind(v, K_BOXED)) v = ((Boxed*)OBJ(v))->value;
  if (is_kind(v, K_DATE)) { build_str(b, STR(date_format(((Date*)OBJ(v))->time, DATE_ISO))); return; }  //? DATE
  if (!is_object(v) || is_kind(v, K_REGEXP)) { build_str(b, js_string(v)); if (is_bigint(v)) build_text(b, "n"); return; }
  for (const Around* at = up; at; at = at->up) if (at->value == v) { build_text(b, "[Circular]"); return; }
  const Around here = { up, v, up ? up->depth + 1 : 1 };
  if (here.depth > DEEPEST_SHOWN) { build_text(b, is_array(v) ? "[Array]" : "[Object]"); return; }
  if (is_kind(v, K_ERROR)) {
    build_stack(b, v);
    show_members(s, v, &here, "\n    ");
    Found cause;
    if (own_property(OBJ(v), A_cause, &cause)) { build_text(b, "\nCaused by: "); show(s, cause.value, &here); }  //? A_cause
    return;
  }
  show_object(s, v, &here);
}

static void build_shown(Builder* b, Value v, const Around* up) { show(&(Shown){ b, b->length + MOST_SHOWN }, v, up); }
