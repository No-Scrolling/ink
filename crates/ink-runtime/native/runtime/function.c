// Functions, calls and classes.

static bool is_callable(Value v) {
  if (is_kind(v, K_PROXY)) return is_callable(((Proxy*)OBJ(v))->target);  //? PROXY
  return is_function(v);
}

// Programs tell async functions from others by this prototype.
static void inherit_async(Function* f) {
  f->obj.shape = S->plain[PROTO_ASYNC_FUNCTION];  //? SYM_toStringTag A_constructor
}

static Value closure_new(const FunctionInfo* info, u32 captured) {
  Function* f = gc_alloc(sizeof(Function) + captured * 8, K_FUNCTION);
  f->obj.cell.length = captured;
  f->obj.shape = S->plain[PROTO_FUNCTION];
  f->info = info;
  if (info->flags & F_ASYNC) inherit_async(f);  //? F_ASYNC
  if (info->flags & F_GENERATOR) f->obj.shape = S->plain[info->flags & F_ASYNC ? PROTO_ASYNC_GENERATOR_FUNCTION : PROTO_GENERATOR_FUNCTION];  //? GENERATOR ASYNC_GENERATOR
  return object(f);
}

// The function that a program made where it says so. What it captures follows in order.
__attribute__((noinline)) static Value js_closure(u32 at) { return closure_new(&infos[at], infos[at].captured); }

COLD __attribute__((noreturn)) static void not_callable(Value v, Key key) {
  Builder b = { 0 };
  if (is_symbol(v)) key = (Key)v;
  if (key) build_str(&b, is_symbol_key(key) ? str_latin("Symbol()", 8) : STR(S->atoms[key].value));
  else build_str(&b, STR(js_typeof(v)));
  build_text(&b, " is not a function");
  throw_text(PROTO_TYPE_ERROR, build_end(&b));
}

static Value call_padded(const FunctionInfo* info, Function* f, Value self, u32 argc, const Value* argv) {
  const u32 count = info->parameters > FEWEST_ARGUMENTS ? info->parameters : FEWEST_ARGUMENTS;
  Value* padded = __builtin_alloca(count * 8);
  for (u32 i = 0; i < count; i++) padded[i] = i < argc ? argv[i] : UNDEFINED;
  return info->code(f, self, argc, padded);
}

INLINE Value call_info(const FunctionInfo* info, Function* f, Value self, u32 argc, const Value* argv) {
  return likely(argc >= FEWEST_ARGUMENTS && argc >= info->parameters) ? info->code(f, self, argc, argv) : call_padded(info, f, self, argc, argv);
}

// Every way to call a function whose name the compiler does not know checks the stack for it.
static Value js_call(Value callee, Value self, u32 argc, const Value* argv) {
  js_enter();
  if (likely(is_kind(callee, K_FUNCTION))) return call_info(FUNCTION(callee)->info, FUNCTION(callee), self, argc, argv);
  if (is_builtin(callee)) return call_info(&builtins[(u32)callee], NULL, self, argc, argv);
  if (is_kind(callee, K_PROXY)) return proxy_call(callee, self, argc, argv);  //? PROXY
  not_callable(callee, 0);
}

INLINE Value js_call0(Value f, Value self) { return js_call(f, self, 0, NULL); }
INLINE Value js_call1(Value f, Value self, Value a) { return js_call(f, self, 1, (Value[]){ a }); }

// The property a constructor gives the objects it makes, or a built-in prototype.
static Shape* shape_for(Value new_target, enum Proto fallback) {
  if (!is_object(new_target)) return S->plain[fallback];
  const Value proto = js_get(new_target, A_prototype);
  return is_object(proto) ? shape_of_proto(proto) : S->plain[fallback];
}

// A constructor learns what `new` was called on from here, and takes it before it calls anything.
static Value js_take_new_target(void) {
  const Value v = S->new_target;
  S->new_target = UNDEFINED;
  return v;
}

static Value class_called(Function* f, Value self, u32 argc, const Value* argv) { js_type_error("Class constructor cannot be invoked without 'new'"); }

// Stands for a constructor that `library.ts` leaves out, because the program only looks at what it is.
static Value uncalled_construct(Function* f, Value self, u32 argc, const Value* argv) { js_type_error("This app does not contain this constructor"); }

static Value js_create_this(Value new_target) {
  Shape* shape = shape_for(new_target, PROTO_OBJECT);
  return object(object_new(shape, room_for(shape)));
}

static bool is_constructor(Value v) {
  if (is_kind(v, K_PROXY)) return is_constructor(((Proxy*)OBJ(v))->target);  //? PROXY
  return is_builtin(v) ? builtins[(u32)v].flags & F_CONSTRUCTOR : is_kind(v, K_FUNCTION) && FUNCTION(v)->info->flags & F_CONSTRUCTOR;
}

static Value js_construct(Value callee, u32 argc, const Value* argv, Value new_target) {
  js_enter();
  if (!is_constructor(callee)) js_type_error("Not a constructor");
  if (is_kind(callee, K_PROXY)) return proxy_construct(callee, argc, argv, new_target);  //? PROXY
  Function* f = is_builtin(callee) ? NULL : FUNCTION(callee);
  const FunctionInfo* info = f ? f->info : &builtins[(u32)callee];
  // A built-in one makes its object itself, and `new_target` only matters when a class extends it.
  if (info->flags & F_BUILTIN) { S->new_target = new_target == callee ? UNDEFINED : new_target; return call_info(info, f, HOLE, argc, argv); }
  if (info->flags & F_READS_TARGET) S->new_target = new_target;
  FunctionInfo class;
  if (info->flags & F_CLASS) { class = *info; class.code = ((const BodyInfo*)info)->body; info = &class; }
  const Value self = info->flags & F_DERIVED ? HOLE : js_create_this(new_target);
  const Value result = call_info(info, f, self, argc, argv);
  return is_object(result) ? result : self;
}

// `super(...)`, called in the constructor of `class`.
static Value js_super(Value class, Value new_target, u32 argc, const Value* argv) {
  const Value parent = js_get_prototype(class);
  if (!is_constructor(parent)) js_type_error("Super constructor is not a constructor");
  return js_construct(parent, argc, argv, new_target);
}

// The prototype object of a new class. `parent` is HOLE without `extends`.
static Value js_class(Value constructor, Value parent) {
  Value proto = S->protos[PROTO_OBJECT];
  if (parent != HOLE) {
    if (parent != JS_NULL && !is_constructor(parent)) js_type_error("Class extends value is not a constructor or null");
    proto = parent == JS_NULL ? JS_NULL : js_get(parent, A_prototype);
    if (!is_object(proto) && proto != JS_NULL) js_type_error("Class extends value does not have a valid prototype property");
    if (parent != JS_NULL) js_set_prototype(constructor, parent);
  }
  const Value made = object(object_new(shape_of_proto(proto), 4));
  js_define(made, A_constructor, constructor, P_WRITABLE | P_CONFIGURABLE);
  js_define(constructor, A_prototype, made, 0);
  return made;
}

// `v instanceof` a built-in constructor.
static bool js_inherits(Value v, enum Proto proto) {
  if (!is_object(v)) return false;
  for (Value at = js_get_prototype(v); is_object(at); at = js_get_prototype(at)) if (at == S->protos[proto]) return true;
  return false;
}

static bool js_instanceof(Value v, Value constructor) {
  if (!is_object(constructor)) js_type_error("Right-hand side of 'instanceof' is not an object");
  const Value custom = js_get(constructor, SYM_hasInstance);
  if (!is_nullish(custom)) return js_truthy(js_call1(custom, constructor, v));
  if (!is_callable(constructor)) js_type_error("Right-hand side of 'instanceof' is not callable");
  return ordinary_instance(v, constructor);
}

static bool ordinary_instance(Value v, Value constructor) {
  if (is_kind(constructor, K_FUNCTION) && FUNCTION(constructor)->info->code == bound_call) return js_instanceof(v, FUNCTION(constructor)->captured[0]);
  if (!is_object(v)) return false;
  const Value proto = js_get(constructor, A_prototype);
  if (!is_object(proto)) js_type_error("Function has non-object prototype in instanceof check");
  for (Value at = js_get_prototype(v); is_object(at); at = js_get_prototype(at)) if (at == proto) return true;
  return false;
}

// Function.prototype

//: get Function.prototype.caller(0) U
//: set Function.prototype.caller(1) U
//: get Function.prototype.arguments(0) U
//: set Function.prototype.arguments(1) U
static Value function_restricted(Function* f, Value self, u32 argc, const Value* argv) { js_type_error("'caller' and 'arguments' may not be accessed on functions"); }

//: Function.prototype.call(1) *
static Value function_call(Function* f, Value self, u32 argc, const Value* argv) {
  return js_call(self, argv[0], argc ? argc - 1 : 0, argv + 1);
}

// The elements of an array-like object.
static Value list_of(Value v) {
  if (is_nullish(v)) return js_array(0, NULL);
  if (!is_object(v)) js_type_error("CreateListFromArrayLike called on non-object");
  const u32 length = array_like_length(v);
  // An array without holes is copied at once, and the callee cannot change what it was passed. A function's
  // `arguments` can say that they are more than there are.
  if (is_array(v) && length <= OBJ(v)->cell.length) {
    const Value list = js_array(length, ARR(v)->items->items);
    for (u32 i = 0; i < length; i++) if (ARR(list)->items->items[i] == HOLE) { const Value item = js_elem(v, number(i)); ARR(list)->items->items[i] = item; }
    return list;
  }
  Array* a = array_new(length);
  for (u32 i = 0; i < length; i++) array_push(a, js_elem(v, number(i)));
  return object(a);
}

//: Function.prototype.apply(2) *
static Value function_apply(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_callable(self)) not_callable(self, 0);
  const Value list = list_of(argv[1]);
  return js_call_list(self, argv[0], list);
}

// A bound function holds its target, `this` and arguments.
static Value bound_call(Function* f, Value self, u32 argc, const Value* argv) {
  js_enter();
  const u32 held = f->obj.cell.length - 2, count = held + argc;
  // The stack has room for a few.
  Value* all = count > 1024 ? vector_new(count)->items : __builtin_alloca(count * 8 + 8);
  memcpy(all, f->captured + 2, held * 8);
  if (argc) memcpy(all + held, argv, argc * 8);
  if (self == HOLE) { const Value target = js_take_new_target(); return js_construct(f->captured[0], count, all, is_undefined(target) ? f->captured[0] : target); }
  return js_call(f->captured[0], f->captured[1], count, all);
}
static const FunctionInfo bound_info = { bound_call, A_bound, 0, 0, 0 };
static const FunctionInfo bound_constructor = { bound_call, A_bound, 0, 0, F_CONSTRUCTOR | F_BUILTIN };

//: Function.prototype.bind(1) F
static Value function_bind(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_callable(self)) js_type_error("Bind must be called on a function");
  const u32 held = argc > 1 ? argc - 1 : 0;
  const Value bound = closure_new(is_constructor(self) ? &bound_constructor : &bound_info, held + 2);
  Function* b = FUNCTION(bound);
  b->captured[0] = self;
  b->captured[1] = argv[0];
  if (held) memcpy(b->captured + 2, argv + 1, held * 8);
  double length = 0;
  if (js_has_own(self, A_length)) {
    const Value of = js_get(self, A_length);
    if (is_number(of) && !isnan(to_double(of))) length = trunc(to_double(of)) - held;
  }
  js_define(bound, A_length, number(length > 0 ? length : 0), P_CONFIGURABLE);
  const Value name = js_get(self, A_name);
  js_define(bound, A_name, string(str_concat(str_latin("bound ", 6), is_string(name) ? STR(name) : STR(EMPTY_STRING))), P_CONFIGURABLE);
  return bound;
}

// There is no source to give back, so every function reads as a native one.
//: Function.prototype.toString(0) S
static Value function_to_string(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_callable(self)) js_type_error("Function.prototype.toString requires that 'this' be a Function");
  Builder b = { 0 };
  build_text(&b, "function ");
  if (is_kind(self, K_FUNCTION) && FUNCTION(self)->info->name && FUNCTION(self)->info->code != bound_call) build_str(&b, STR(function_name(FUNCTION(self)->info->name)));
  build_text(&b, "() { [native code] }");
  return string(build_end(&b));
}

//: Function.prototype[Symbol.hasInstance](1) B
static Value function_has_instance(Function* f, Value self, u32 argc, const Value* argv) { return boolean(is_callable(self) && ordinary_instance(argv[0], self)); }

COLD __attribute__((noreturn)) static void no_code(void) { js_error(PROTO_EVAL_ERROR, "Code generation from strings disallowed for this context"); }
//: new Function(1) FUNCTION
static Value function_construct(Function* f, Value self, u32 argc, const Value* argv) { no_code(); }
//: new ASYNC_FUNCTION.AsyncFunction(1) ASYNC_FUNCTION
static Value async_function_construct(Function* f, Value self, u32 argc, const Value* argv) { no_code(); }
//: new GENERATOR_FUNCTION.GeneratorFunction(1) GENERATOR_FUNCTION
static Value generator_function_construct(Function* f, Value self, u32 argc, const Value* argv) { no_code(); }
//: new ASYNC_GENERATOR_FUNCTION.AsyncGeneratorFunction(1) ASYNC_GENERATOR_FUNCTION
static Value async_generator_function_construct(Function* f, Value self, u32 argc, const Value* argv) { no_code(); }

// `Function.prototype` can be called itself.
static Value do_nothing(Function* f, Value self, u32 argc, const Value* argv) { return UNDEFINED; }
static const FunctionInfo nothing_info = { do_nothing, 0, 0, 0, F_BUILTIN };
//: eval(1)
static Value global_eval(Function* f, Value self, u32 argc, const Value* argv) {
  if (is_string(argv[0])) no_code();
  return argv[0];
}
