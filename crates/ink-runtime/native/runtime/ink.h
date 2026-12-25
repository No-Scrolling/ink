// The values, objects and helpers that compiled programs use. See ../README.md.
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stddef.h>
#include <sys/mman.h>
#ifndef __APPLE__
#include <elf.h>
#endif
#include "ink_program.h"

typedef uint8_t u8;
typedef uint16_t u16;
typedef uint32_t u32;
typedef int32_t i32;
typedef uint64_t u64;
typedef int64_t i64;

// Android and macOS carry ICU, so that no app needs Unicode tables of its own. macOS has no headers for it.
#ifdef __APPLE__
__asm__(".linker_option \"-licucore\"");
#endif
u8 u_hasBinaryProperty(i32 c, int property);
int8_t u_charType(i32 c);
i32 u_toupper(i32 c);
i32 u_foldCase(i32 c, u32 options);
const char* u_getPropertyName(int property, int choice);
int u_getPropertyEnum(const char* name);
const char* u_getPropertyValueName(int property, i32 value, int choice);
i32 u_getPropertyValueEnum(int property, const char* name);
int uscript_getScript(i32 c, int* error);
u8 uscript_hasScript(i32 c, int script);
i32 u_strToUpper(u16* to, i32 room, const u16* from, i32 length, const char* locale, int* error);
i32 u_strToLower(u16* to, i32 room, const u16* from, i32 length, const char* locale, int* error);
const void* unorm2_getNFCInstance(int* error);
const void* unorm2_getNFDInstance(int* error);
const void* unorm2_getNFKCInstance(int* error);
const void* unorm2_getNFKDInstance(int* error);
i32 unorm2_normalize(const void* form, const u16* from, i32 length, u16* to, i32 room, int* error);

#define likely(x) __builtin_expect(!!(x), 1)
#define unlikely(x) __builtin_expect(!!(x), 0)
#define COLD __attribute__((cold, noinline))

// AddressSanitizer knows nothing of this heap, or of stacks that a program switches between. A build with it
// is told here what is in use, and leaves a gap after each cell. See "Check memory and types" in ../README.md.
#if __has_feature(address_sanitizer)
#include <sanitizer/asan_interface.h>
#define GAP 16
#define UNCHECKED __attribute__((no_sanitize("address")))
#define ALLOW(from, bytes) __asan_unpoison_memory_region(from, bytes)
#define FORBID(from, bytes) __asan_poison_memory_region(from, bytes)
#else
#define GAP 0
#define UNCHECKED
#define ALLOW(from, bytes) ((void)0)
#define FORBID(from, bytes) ((void)0)
#endif
#define INLINE __attribute__((always_inline)) static inline

// Values
//
// A value is 64 bits. A number is its double. Everything else has one of these in its top 16 bits,
// which no arithmetic produces, and a pointer or a small payload in the rest.

typedef u64 Value;
#define TAG(tag) ((u64)(tag) << 48)
enum { T_UNDEFINED = 0xfff9, T_NULL, T_BOOL, T_SYMBOL, T_BIGINT, T_STRING, T_OBJECT };
#define UNDEFINED TAG(T_UNDEFINED)
#define NULLISH_END TAG(T_BOOL)
#define JS_NULL TAG(T_NULL)
#define JS_FALSE TAG(T_BOOL)
#define JS_TRUE (TAG(T_BOOL) | 1)
// Never visible to a program: an array element or a variable without a value.
#define HOLE (UNDEFINED | 1)
// A built-in function that nothing has read as a value yet, only called. The rest is its number.
#define BUILTIN(index) (UNDEFINED | 1ull << 32 | (u32)(index))
#define POINTER_MASK 0xffffffffffffull

INLINE u32 tag(Value v) { return v >> 48; }
INLINE bool is_number(Value v) { return v < UNDEFINED; }
INLINE bool is_undefined(Value v) { return v == UNDEFINED; }
INLINE bool is_nullish(Value v) { return v == UNDEFINED || v == JS_NULL; }
INLINE bool is_bool(Value v) { return tag(v) == T_BOOL; }
INLINE bool is_string(Value v) { return tag(v) == T_STRING; }
INLINE bool is_symbol(Value v) { return tag(v) == T_SYMBOL; }
INLINE bool is_bigint(Value v) { return tag(v) == T_BIGINT; }
INLINE bool is_object(Value v) { return v >= TAG(T_OBJECT); }
INLINE bool is_builtin(Value v) { return v >> 32 == (UNDEFINED >> 32 | 1); }
INLINE void* pointer(Value v) { return (void*)(v & POINTER_MASK); }
INLINE Value number(double d) { Value v; memcpy(&v, &d, 8); return v; }
INLINE double to_double(Value v) { double d; memcpy(&d, &v, 8); return d; }
INLINE Value boolean(bool b) { return JS_FALSE | b; }
INLINE Value integer(i32 i) { return number(i); }

// Heap cells

enum Kind {
  K_FREE, K_STRING, K_BIGINT, K_CELL, K_VECTOR, K_BYTES, K_SHAPE, K_PROPS,
  // Everything from here on is an object.
  K_OBJECT, K_ARRAY, K_FUNCTION, K_ERROR, K_BOXED, K_DATE, K_REGEXP, K_MAP, K_SET, K_WEAKMAP, K_WEAKSET, K_WEAKREF, K_REGISTRY,
  K_ITERATOR, K_GENERATOR, K_COROUTINE, K_PROMISE, K_BUFFER, K_TYPED, K_VIEW, K_PROXY,
};

typedef struct Cell { u8 kind, flags; u16 aux; u32 length; } Cell;

enum { STR_WIDE = 1, STR_SLICE = 2, STR_ROOM_AFTER = 4, STR_ROOM_BEFORE = 8 };
// Characters are Latin-1 bytes or, with STR_WIDE, UTF-16 units. They follow the header, or with
// STR_SLICE are at `data` inside the string `owner`. `hash` is 0 until it is needed, and `atom` is
// 0 until the string is used as a property key. `aux` is how much `str_slice` has copied out of it.
typedef struct Str { Cell cell; u32 hash, atom; union { u8 chars[8]; struct { const u8* data; struct Str* owner; } slice; }; } Str;
typedef struct Box { Cell cell; Value value; } Box;
typedef struct Vector { Cell cell; Value items[]; } Vector;
typedef struct Bytes { Cell cell; u8 bytes[]; } Bytes;

// Property keys are atoms: numbers for each different string and symbol.
typedef u32 Key;
// What tables in the program hold them as. One with too many says so before this.
#ifndef Small
#define Small u16
#define Few u8
#endif
enum { P_WRITABLE = 1, P_ENUMERABLE = 2, P_CONFIGURABLE = 4, P_ACCESSOR = 8, P_PLAIN = 7 };
typedef struct Prop { Key key; u32 flags; } Prop;
// `aux` is the capacity, or with PROPS_LARGE how many times PROPS_STEP it is.
typedef struct Props { Cell cell; Prop items[]; } Props;
enum { PROPS_LARGE = 1, PROPS_STEP = 4096 };

enum { SHAPE_UNIQUE = 1, SHAPE_CLOSED = 2, SHAPE_PROTO = 4 };
// Where an object's properties are. Objects made alike share a shape, and adding a property moves
// an object to the next shape. A unique shape belongs to one object and changes in place.
typedef struct Shape {
  Cell cell;  // `length` is the number of properties.
  Value proto;
  Props* props;
  Bytes* index;  // Hash table from key to slot + 1, for more than 8 properties.
  struct Shape *children, *sibling;
  Prop added;  // In a unique shape its key counts the gaps that `js_delete` has left.
  struct Steps* steps;  // Finds one of many children. Every collection forgets it.
} Shape;
typedef struct Steps { Cell cell; u32 count, mask; Shape* items[]; } Steps;

typedef struct Obj { Cell cell; Shape* shape; Vector* more; } Obj;  // `aux` is the number of slots that follow, and `more` has the rest.
typedef struct Plain { Obj obj; Value slots[]; } Plain;
// `obj.cell.length` is the length. With ARRAY_TRIMMED, `items` can point into the vector that was allocated.
typedef struct Array { Obj obj; Vector* items; } Array;

typedef struct Function Function;
typedef Value (*Code)(Function* self, Value this_value, u32 argc, const Value* argv);
enum { F_CONSTRUCTOR = 1, F_CLASS = 2, F_DERIVED = 4, F_ARROW = 8, F_ASYNC = 16, F_GENERATOR = 32, F_READS_TARGET = 64, F_BUILTIN = 128, F_PREPARES = 256 };
// A function can read `parameters` arguments, and never fewer than four. Those a call leaves out are
// undefined. A built-in constructor has the number of its prototype in the upper half of `flags`.
#define FEWEST_ARGUMENTS 4
typedef struct FunctionInfo { Code code; Small name; Few parameters, length; u16 flags; Small captured; } FunctionInfo;
typedef FunctionInfo Builtin;
// Calling a class, a generator or an async function first runs something else than its body. That follows.
typedef struct BodyInfo { FunctionInfo info; Code body; } BodyInfo;
struct Function { Obj obj; const FunctionInfo* info; Value captured[]; };

// Text of any length, built a piece at a time.
typedef struct Builder { Bytes* bytes; u32 length; bool wide; } Builder;

// `has` says which parts are there, with the attribute bits of `Prop` for the attributes.
enum { D_VALUE = 8, D_GET = 16, D_SET = 32, D_ALL_DATA = 15, D_ALL_ACCESSOR = 54 };
typedef struct Descriptor { u32 has, flags; Value value, get, set; } Descriptor;

typedef struct Boxed { Obj obj; Value value; } Boxed;
// What every built-in iterator is made of. `type` says which it is, and `cell.length` how many values it holds.
typedef struct Iter { Obj obj; u32 type, at; Value values[]; } Iter;
enum { IT_ARRAY = 0x49740001, IT_MAP, IT_SET, IT_HELPER, IT_WRAP, IT_STRING, IT_DISPOSABLE, IT_ASYNC_DISPOSABLE };
typedef struct Proxy { Obj obj; Value target, handler; } Proxy;

// Exceptions

// Iterators that are open, so that throwing past one closes it.
typedef struct Iterator { struct Iterator* up; Value source, next; u32 index; bool done; } Iterator;
typedef struct Try { struct Try* up; Iterator* iterators; u64 registers[20]; } Try;


// The running instance

enum { SITE_RESULT, RUNTIME_SITES };
#define CACHE_SIZE 1024
// Where looking for a property from an object of some shape ends: in the object itself if `holder` is NULL,
// and in an object with an undefined value for this if there is no such property. `next` is then the shape of
// objects that have been given one.
typedef struct CacheEntry { Shape* shape; Key key; u16 slot; bool writable, absent; Obj* holder; Shape* next; } CacheEntry;
// Added to the key of an accessor, so that only those who can call it find it.
#define ACCESSOR_KEY 0x80000000u
// Added to the key of a built-in method that nothing has read as a value yet, so that `js_get` does not find it.
#define BUILTIN_KEY 0x40000000u
// A string is looked up through `next`. A symbol has NOT_INDEX there, and a number that is free the next free one.
typedef struct Atom { Value value; u32 index, next; } Atom;
#define NOT_INDEX 0xffffffffu

enum Proto {
  PROTO_OBJECT, PROTO_FUNCTION, PROTO_ARRAY, PROTO_STRING, PROTO_NUMBER, PROTO_BOOLEAN, PROTO_SYMBOL, PROTO_BIGINT,
  PROTO_ERROR, PROTO_TYPE_ERROR, PROTO_RANGE_ERROR, PROTO_SYNTAX_ERROR, PROTO_REFERENCE_ERROR, PROTO_URI_ERROR, PROTO_EVAL_ERROR, PROTO_AGGREGATE_ERROR, PROTO_SUPPRESSED_ERROR, PROTO_DISPOSABLE_STACK, PROTO_ASYNC_DISPOSABLE_STACK,
  PROTO_ITERATOR, PROTO_ARRAY_ITERATOR, PROTO_MAP_ITERATOR, PROTO_SET_ITERATOR, PROTO_STRING_ITERATOR, PROTO_REGEXP_ITERATOR, PROTO_ITERATOR_HELPER,
  PROTO_GENERATOR, PROTO_ASYNC_GENERATOR, PROTO_ASYNC_FUNCTION, PROTO_GENERATOR_FUNCTION, PROTO_ASYNC_GENERATOR_FUNCTION, PROTO_ASYNC_ITERATOR, PROTO_FROM_SYNC,
  PROTO_PROMISE, PROTO_DATE, PROTO_REGEXP, PROTO_MAP, PROTO_SET, PROTO_WEAKMAP, PROTO_WEAKSET, PROTO_WEAKREF, PROTO_FINALIZATION,
  PROTO_BUFFER, PROTO_VIEW, PROTO_TYPED,
  PROTO_INT8, PROTO_UINT8, PROTO_UINT8C, PROTO_INT16, PROTO_UINT16, PROTO_INT32, PROTO_UINT32, PROTO_FLOAT16, PROTO_FLOAT32, PROTO_FLOAT64, PROTO_BIGINT64, PROTO_BIGUINT64,
  // Proxy has no prototype object. This only says that a program can make one.
  PROTO_PROXY,
  PROTO_COUNT,
};

// The functions behind methods such as `toLocaleString`, which `modules/` gives.
enum { LOCALE_DATE, LOCALE_NUMBER, LOCALE_TEXT, LOCALE_COUNT };  //? locale_set

#define PLACES 32

typedef struct Instance {
  Try* top;             // These two come first, for js_try.
  Iterator* iterators;
  Value (*read)(Value v, Key key);  // For `js_read`.
  uintptr_t stack_limit;
  Value exception;
  Value thrown;                 // What was thrown last that is not an error, or HOLE once memory ran out.
  struct Heap* heap;
  uintptr_t stack_top;
  uintptr_t main_top;           // The end of the stack the host calls on.
  struct Coroutine *running, *coroutines;
  void *free_stacks, *mapped_stacks;
  u32 stacks, stacks_kept;      // How many are in use, and how many the last collection left.
  Atom* atoms;
  u32 atom_count, atom_capacity;
  Key free_atom;                // The first that a new name can have, or 0.
  u32 *atom_table, atom_mask;
  Shape* empty;                 // No properties and no prototype.
  Shape* plain[PROTO_COUNT];    // No properties, with each built-in prototype.
  Value protos[PROTO_COUNT];
  Value statics[PROTO_COUNT];   // Constructors, once something has read them as values.
  Value* functions;             // The same for every built-in function.
  Value global;
  u32 turn;                     // Counts the calls from the host, for how long a `WeakRef` holds on.
  void *weak_tables, *weak_refs;  // The weak objects that a collection has come across.
  Value new_target;             // For the function being constructed.
  struct Jobs { Value* items; u32 first, count, capacity; } jobs;
  Value rejected;               // An array of promises rejected with nothing to handle that, or undefined.
  Value timers;                 // An array of them, once there has been one.
  u32 last_timer;
  Value symbols;                // What `Symbol.for` has made.
  Value locale[LOCALE_COUNT];   //? locale_set
  const InkHost* host;
  struct Out { u8* data; size_t length, capacity; } out;  // Messages being written.
  InkBytes in;                  // What is left of the one being read.
  bool in_short;                // Whether only the start of each of its texts is wanted.
  u32 entry;
  u32 places[PLACES], place_count;  // Where `thrown` was thrown.
  bool failed, started;
  bool indexed;                 // Whether an object's shape has ever had an index for a name.
  Try guard;                    // Where a call from the host resumes after `die`.
  char message[128 + 32 + PLACES * 9];
  Value globals[GLOBAL_COUNT + 1];
  Value texts[STRING_COUNT + 1];  // The values of the program's own atoms, where one instruction can read them.
  Obj* nothing;                 // The holder of properties that are not there.
  Value sites[SITE_COUNT];      // What literals in the program keep: a shape, a pattern, or a template's strings.
} Instance;
// Where properties are lies before the instance, so that one instruction reaches it and everything in the instance.
#define CACHE_BYTES (CACHE_SIZE * sizeof(CacheEntry))

#if defined(__aarch64__)
register Instance* S __asm__("x28");
// `js_get`, which programs call more than anything else. Calls through a register are all the same instruction,
// where a call by address says how far away the function is, so they compress to almost nothing.
// (Apple's clang crashes without optimisation if the register has a function's type.)
register uintptr_t js_reader __asm__("x27");
#define js_read(v, key) (((Value (*)(Value, Key))js_reader)(v, key))
#else
static __thread Instance* S;
#define js_read(v, key) js_get(v, key)
#endif
// A function of the host. A linked program names it, and the linker leaves out the ones that no program names.
#ifdef INK_LINKED
#define HOST_CALL(name) ({ extern __attribute__((visibility("hidden"))) __typeof__(*S->host->calls->name) ink_host_##name; ink_host_##name; })
#else
#define HOST_CALL(name) S->host->calls->name
#endif

#define G(index) (S->globals[index])

#define OBJ(v) ((Obj*)pointer(v))
#define STR(v) ((Str*)pointer(v))
#define ARR(v) ((Array*)pointer(v))
#define FUNCTION(v) ((Function*)pointer(v))
INLINE Value object(const void* o) { return TAG(T_OBJECT) | (u64)(uintptr_t)o; }
INLINE Value string(const Str* s) { return TAG(T_STRING) | (u64)(uintptr_t)s; }
INLINE bool is_kind(Value v, enum Kind kind) { return is_object(v) && OBJ(v)->cell.kind == kind; }
INLINE bool is_array(Value v) { return is_kind(v, K_ARRAY); }
INLINE bool is_function(Value v) { return is_kind(v, K_FUNCTION) || is_builtin(v); }

#define ATOM_VALUE(key) (S->atoms[key].value)
#define TEXT(name) TEXT_OF(A_##name)
#define TEXT_OF(key) (S->texts[key])
#define SYMBOL(key) (TAG(T_SYMBOL) | (u32)(key))
#define SLOT(v, index) (((Plain*)pointer(v))->slots[index])
#define CELL(v) (((Box*)pointer(v))->value)
#define CAPTURED(index) (self->captured[index])
// Code that runs once is worth keeping small, not fast.
#define ONCE __attribute__((minsize, noinline))

// Properties of built-in objects: a list for each object, after an entry that says which object.
enum { INSTALL_HOLDER, INSTALL_VALUE, INSTALL_CONSTANT, INSTALL_TEXT, INSTALL_GET, INSTALL_SET, INSTALL_PROTO };
typedef struct Install { Key name; u32 kind; Value value; } Install;
#define HOLDER_STATIC(proto) (PROTO_COUNT + (proto))
#define js_leave(frame) (S->top = (frame)->up)

INLINE const u8* str_chars(const Str* s) { return s->cell.flags & STR_SLICE ? s->slice.data : s->chars; }
INLINE u32 str_at(const Str* s, u32 i) { const u8* c = str_chars(s); return s->cell.flags & STR_WIDE ? ((const u16*)c)[i] : c[i]; }

INLINE Value* slot(Obj* o, u32 index) {
  return index < o->cell.aux ? &((Plain*)o)->slots[index] : &o->more->items[index - o->cell.aux];
}
