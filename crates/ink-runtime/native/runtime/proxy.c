// Proxy. Each internal method asks the handler, checks that the answer does not contradict the
// target, and without a trap does the same to the target.

#define PROXY_OF(v) ((Proxy*)pointer(v))

static Value proxy_target(Value proxy) {
  if (PROXY_OF(proxy)->handler == JS_NULL) js_type_error("Cannot perform an operation on a revoked proxy");
  return PROXY_OF(proxy)->target;
}

typedef struct Trap { Value target, handler, method; } Trap;

static Trap proxy_trap(Value proxy, Key name) {
  js_enter();
  Trap t = { proxy_target(proxy), PROXY_OF(proxy)->handler, UNDEFINED };
  t.method = js_get(t.handler, name);
  if (!is_nullish(t.method) && !is_callable(t.method)) js_type_error("Proxy trap is not a function");
  return t;
}

COLD __attribute__((noreturn)) static void proxy_broken(void) { js_type_error("Proxy trap broke an invariant of its target"); }

static Value proxy_get(Value proxy, Key key, Value receiver) {
  const Trap t = proxy_trap(proxy, A_get);
  if (is_nullish(t.method)) return js_get_with(t.target, key, receiver);
  const Value v = js_call(t.method, t.handler, 3, (Value[]){ t.target, key_value(key), receiver });
  Descriptor d;
  if (get_own_property(t.target, key, &d) && !(d.flags & P_CONFIGURABLE)) {
    if (d.has & D_VALUE ? !(d.flags & P_WRITABLE) && !js_same(v, d.value) : is_undefined(d.get) && !is_undefined(v)) proxy_broken();
  }
  return v;
}

static bool proxy_set(Value proxy, Key key, Value value, Value receiver) {
  const Trap t = proxy_trap(proxy, A_set);
  if (is_nullish(t.method)) return js_try_set(t.target, key, value, receiver);
  if (!js_truthy(js_call(t.method, t.handler, 4, (Value[]){ t.target, key_value(key), value, receiver }))) return false;
  Descriptor d;
  if (get_own_property(t.target, key, &d) && !(d.flags & P_CONFIGURABLE)) {
    if (d.has & D_VALUE ? !(d.flags & P_WRITABLE) && !js_same(value, d.value) : is_undefined(d.set)) proxy_broken();
  }
  return true;
}

// Whether a trap may say that a property of the target is not there.
static void proxy_may_hide(Value target, Key key) {
  Descriptor d;
  if (get_own_property(target, key, &d) && (!(d.flags & P_CONFIGURABLE) || !is_extensible(target))) proxy_broken();
}

static bool proxy_has(Value proxy, Key key) {
  const Trap t = proxy_trap(proxy, A_has);
  if (is_nullish(t.method)) return js_has(t.target, key);
  const bool has = js_truthy(js_call(t.method, t.handler, 2, (Value[]){ t.target, key_value(key) }));
  if (!has) proxy_may_hide(t.target, key);
  return has;
}

static bool proxy_delete(Value proxy, Key key) {
  const Trap t = proxy_trap(proxy, A_deleteProperty);
  if (is_nullish(t.method)) return js_delete(t.target, key);
  const bool done = js_truthy(js_call(t.method, t.handler, 2, (Value[]){ t.target, key_value(key) }));
  if (done) proxy_may_hide(t.target, key);
  return done;
}

// IsCompatiblePropertyDescriptor, for a description of a property that the target may not have.
static bool proxy_compatible(bool extensible, const Descriptor* d, const Descriptor* current) {
  if (!current) return extensible;
  if (current->flags & P_CONFIGURABLE) return true;
  if (d->flags & d->has & P_CONFIGURABLE) return false;
  if (d->has & P_ENUMERABLE && (d->flags ^ current->flags) & P_ENUMERABLE) return false;
  const bool accessor = d->has & (D_GET | D_SET), data = d->has & (D_VALUE | P_WRITABLE), was_accessor = current->has & D_GET;
  if ((accessor && !was_accessor) || (data && was_accessor)) return false;
  if (was_accessor) return !(d->has & D_GET && d->get != current->get) && !(d->has & D_SET && d->set != current->set);
  if (current->flags & P_WRITABLE) return true;
  return !(d->flags & d->has & P_WRITABLE) && !(d->has & D_VALUE && !js_same(d->value, current->value));
}

static bool proxy_get_own(Value proxy, Key key, Descriptor* d) {
  const Trap t = proxy_trap(proxy, A_getOwnPropertyDescriptor);
  if (is_nullish(t.method)) return get_own_property(t.target, key, d);
  const Value answer = js_call(t.method, t.handler, 2, (Value[]){ t.target, key_value(key) });
  if (!is_object(answer) && !is_undefined(answer)) proxy_broken();
  if (is_undefined(answer)) { proxy_may_hide(t.target, key); return false; }
  Descriptor current;
  const bool exists = get_own_property(t.target, key, &current), extensible = is_extensible(t.target);
  *d = to_descriptor(answer);
  // Parts that the trap left out take their defaults.
  d->has = d->has & (D_GET | D_SET) ? D_ALL_ACCESSOR : D_ALL_DATA;
  if (!proxy_compatible(extensible, d, exists ? &current : NULL)) proxy_broken();
  if (!(d->flags & P_CONFIGURABLE)) {
    if (!exists || current.flags & P_CONFIGURABLE) proxy_broken();
    if (d->has & D_VALUE && !(d->flags & P_WRITABLE) && current.flags & P_WRITABLE) proxy_broken();
  }
  return true;
}

static bool proxy_define_own(Value proxy, Key key, const Descriptor* d) {
  const Trap t = proxy_trap(proxy, A_defineProperty);
  if (is_nullish(t.method)) return define_own_property(t.target, key, d);
  if (!js_truthy(js_call(t.method, t.handler, 3, (Value[]){ t.target, key_value(key), from_descriptor(d) }))) return false;
  Descriptor current;
  const bool exists = get_own_property(t.target, key, &current), extensible = is_extensible(t.target);
  const bool fixes = d->has & P_CONFIGURABLE && !(d->flags & P_CONFIGURABLE);
  if (!proxy_compatible(extensible, d, exists ? &current : NULL)) proxy_broken();
  if (fixes && (!exists || current.flags & P_CONFIGURABLE)) proxy_broken();
  if (exists && current.has & D_VALUE && !(current.flags & P_CONFIGURABLE) && current.flags & P_WRITABLE && d->has & P_WRITABLE && !(d->flags & P_WRITABLE)) proxy_broken();
  return true;
}

static void proxy_define(Value proxy, Key key, Value value, u32 flags) {
  const Descriptor d = { D_ALL_DATA, flags, value, UNDEFINED, UNDEFINED };
  define_or_throw(proxy, key, &d);
}

static Value proxy_prototype(Value proxy) {
  const Trap t = proxy_trap(proxy, A_getPrototypeOf);
  if (is_nullish(t.method)) return js_get_prototype(t.target);
  const Value proto = js_call1(t.method, t.handler, t.target);
  if (!is_object(proto) && proto != JS_NULL) proxy_broken();
  if (!is_extensible(t.target) && proto != js_get_prototype(t.target)) proxy_broken();
  return proto;
}

static bool proxy_set_prototype(Value proxy, Value proto) {
  const Trap t = proxy_trap(proxy, A_setPrototypeOf);
  if (is_nullish(t.method)) return set_prototype(t.target, proto);
  if (!js_truthy(js_call(t.method, t.handler, 2, (Value[]){ t.target, proto }))) return false;
  if (!is_extensible(t.target) && proto != js_get_prototype(t.target)) proxy_broken();
  return true;
}

static bool proxy_is_extensible(Value proxy) {
  const Trap t = proxy_trap(proxy, A_isExtensible);
  if (is_nullish(t.method)) return is_extensible(t.target);
  const bool answer = js_truthy(js_call1(t.method, t.handler, t.target));
  if (answer != is_extensible(t.target)) proxy_broken();
  return answer;
}

static bool proxy_prevent_extensions(Value proxy) {
  const Trap t = proxy_trap(proxy, A_preventExtensions);
  if (is_nullish(t.method)) return prevent_extensions(t.target);
  const bool done = js_truthy(js_call1(t.method, t.handler, t.target));
  if (done && is_extensible(t.target)) proxy_broken();
  return done;
}

static bool list_has(const Value* keys, u32 count, Key key) {
  for (u32 i = 0; i < count; i++) if (js_atom(keys[i]) == key) return true;
  return false;
}

// What the ownKeys trap answered, checked against the target.
static Value proxy_trapped_keys(const Trap* t) {
  const Value answer = js_call1(t->method, t->handler, t->target);
  if (!is_object(answer)) proxy_broken();
  const u32 length = array_like_length(answer);
  const Value keys = js_array(0, NULL);
  for (u32 i = 0; i < length; i++) {
    const Value key = js_elem(answer, integer(i));
    if (!is_string(key) && !is_symbol(key)) proxy_broken();
    if (list_has(ARR(keys)->items->items, i, js_atom(key))) proxy_broken();
    array_push(ARR(keys), key);
  }
  const bool extensible = is_extensible(t->target);
  const Value own = js_own_keys(t->target, KEYS_STRINGS | KEYS_SYMBOLS);
  const u32 count = ARR(own)->obj.cell.length;
  for (u32 i = 0; i < count; i++) {
    const Key key = js_atom(ARR(own)->items->items[i]);
    Descriptor d;
    const bool fixed = get_own_property(t->target, key, &d) && !(d.flags & P_CONFIGURABLE);
    if ((fixed || !extensible) && !list_has(ARR(keys)->items->items, length, key)) proxy_broken();
  }
  if (!extensible && length != count) proxy_broken();
  return keys;
}

static Value proxy_keys(Value proxy, u32 which) {
  const Trap t = proxy_trap(proxy, A_ownKeys);
  const Value all = is_nullish(t.method) ? js_own_keys(t.target, KEYS_STRINGS | KEYS_SYMBOLS) : proxy_trapped_keys(&t);
  const Value kept = js_array(0, NULL);
  for (u32 i = 0; i < ARR(all)->obj.cell.length; i++) {
    const Value key = ARR(all)->items->items[i];
    if (!(which & (is_symbol(key) ? KEYS_SYMBOLS : KEYS_STRINGS))) continue;
    if (which & KEYS_ENUMERABLE) {
      Descriptor d;
      if (!get_own_property(proxy, js_atom(key), &d) || !(d.flags & P_ENUMERABLE)) continue;
    }
    array_push(ARR(kept), key);
  }
  return kept;
}

static Value proxy_call(Value proxy, Value self, u32 argc, const Value* argv) {
  if (!is_callable(PROXY_OF(proxy)->target)) not_callable(proxy, 0);
  const Trap t = proxy_trap(proxy, A_apply);
  if (is_nullish(t.method)) return js_call(t.target, self, argc, argv);
  return js_call(t.method, t.handler, 3, (Value[]){ t.target, self, js_array(argc, argv) });
}

static Value proxy_construct(Value proxy, u32 argc, const Value* argv, Value new_target) {
  const Trap t = proxy_trap(proxy, A_construct);
  if (is_nullish(t.method)) return js_construct(t.target, argc, argv, new_target);
  const Value made = js_call(t.method, t.handler, 3, (Value[]){ t.target, js_array(argc, argv), new_target });
  if (!is_object(made)) proxy_broken();
  return made;
}

static Value proxy_new(Value target, Value handler) {
  if (!is_object(target) || !is_object(handler)) js_type_error("Cannot create proxy with a non-object as target or handler");
  Proxy* p = (Proxy*)object_alloc(sizeof(Proxy), K_PROXY, PROTO_PROXY);
  // A shape of its own, so that no cached lookup of another object answers for it.
  p->obj.shape = shape_new(JS_NULL);
  p->target = target;
  p->handler = handler;
  return object(p);
}

//: new Proxy(2) PROXY O
static Value proxy_constructor(Function* f, Value self, u32 argc, const Value* argv) {
  js_take_new_target();
  if (self != HOLE) js_type_error("Constructor Proxy requires 'new'");
  return proxy_new(argv[0], argv[1]);
}

static Value proxy_revoke(Function* f, Value self, u32 argc, const Value* argv) {
  const Value proxy = f->captured[0];
  if (!is_undefined(proxy)) PROXY_OF(proxy)->handler = JS_NULL;
  f->captured[0] = UNDEFINED;
  return UNDEFINED;
}
static const FunctionInfo revoke_info = { proxy_revoke, 0, 0, 0, 0 };

//: Proxy.revocable(2) O
static Value proxy_revocable(Function* f, Value self, u32 argc, const Value* argv) {
  const Value proxy = proxy_new(argv[0], argv[1]), revoke = closure_new(&revoke_info, 1), result = js_plain();
  FUNCTION(revoke)->captured[0] = proxy;
  js_define(result, A_proxy, proxy, P_PLAIN);
  js_define(result, A_revoke, revoke, P_PLAIN);
  return result;
}
