// `Math`. Calls with arguments which are known to be numbers become the C in `library.ts`.

//= Math.E 2.718281828459045
//= Math.LN10 2.302585092994046
//= Math.LN2 0.6931471805599453
//= Math.LOG10E 0.4342944819032518
//= Math.LOG2E 1.4426950408889634
//= Math.PI 3.141592653589793
//= Math.SQRT1_2 0.7071067811865476
//= Math.SQRT2 1.4142135623730951
//= Math.@toStringTag "Math"

static double js_sign(double d) { return d > 0 ? 1 : d < 0 ? -1 : d; }
static double js_fround(double d) { return (float)d; }
static double js_f16round(double d) { return (__fp16)d; }
static double js_clz32(double d) { const u32 x = to_int32(d); return x ? __builtin_clz(x) : 32; }
static double js_imul(double a, double b) { return (i32)((u32)to_int32(a) * (u32)to_int32(b)); }
static double js_random(void) { return (double)((u64)arc4random() << 21 ^ arc4random() >> 11) * 0x1p-53; }

#define ARGUMENT js_number(argv[0])
//: Math.abs(1) D
static Value math_abs(Function* f, Value self, u32 argc, const Value* argv) { return number(fabs(ARGUMENT)); }
//: Math.acos(1) D
static Value math_acos(Function* f, Value self, u32 argc, const Value* argv) { return number(acos(ARGUMENT)); }
//: Math.acosh(1) D
static Value math_acosh(Function* f, Value self, u32 argc, const Value* argv) { return number(acosh(ARGUMENT)); }
//: Math.asin(1) D
static Value math_asin(Function* f, Value self, u32 argc, const Value* argv) { return number(asin(ARGUMENT)); }
//: Math.asinh(1) D
static Value math_asinh(Function* f, Value self, u32 argc, const Value* argv) { return number(asinh(ARGUMENT)); }
//: Math.atan(1) D
static Value math_atan(Function* f, Value self, u32 argc, const Value* argv) { return number(atan(ARGUMENT)); }
//: Math.atanh(1) D
static Value math_atanh(Function* f, Value self, u32 argc, const Value* argv) { return number(atanh(ARGUMENT)); }
//: Math.atan2(2) D
static Value math_atan2(Function* f, Value self, u32 argc, const Value* argv) { const double y = ARGUMENT; return number(atan2(y, js_number(argv[1]))); }
//: Math.cbrt(1) D
static Value math_cbrt(Function* f, Value self, u32 argc, const Value* argv) { return number(cbrt(ARGUMENT)); }
//: Math.ceil(1) D
static Value math_ceil(Function* f, Value self, u32 argc, const Value* argv) { return number(ceil(ARGUMENT)); }
//: Math.clz32(1) I
static Value math_clz32(Function* f, Value self, u32 argc, const Value* argv) { return number(js_clz32(ARGUMENT)); }
//: Math.cos(1) D
static Value math_cos(Function* f, Value self, u32 argc, const Value* argv) { return number(cos(ARGUMENT)); }
//: Math.cosh(1) D
static Value math_cosh(Function* f, Value self, u32 argc, const Value* argv) { return number(cosh(ARGUMENT)); }
//: Math.exp(1) D
static Value math_exp(Function* f, Value self, u32 argc, const Value* argv) { return number(exp(ARGUMENT)); }
//: Math.expm1(1) D
static Value math_expm1(Function* f, Value self, u32 argc, const Value* argv) { return number(expm1(ARGUMENT)); }
//: Math.f16round(1) D
static Value math_f16round(Function* f, Value self, u32 argc, const Value* argv) { return number(js_f16round(ARGUMENT)); }
//: Math.floor(1) D
static Value math_floor(Function* f, Value self, u32 argc, const Value* argv) { return number(floor(ARGUMENT)); }
//: Math.fround(1) D
static Value math_fround(Function* f, Value self, u32 argc, const Value* argv) { return number(js_fround(ARGUMENT)); }
//: Math.hypot(2) D
static Value math_hypot(Function* f, Value self, u32 argc, const Value* argv) {
  double all = 0;
  for (u32 i = 0; i < argc; i++) all = hypot(all, js_number(argv[i]));
  return number(all);
}
//: Math.imul(2) I
static Value math_imul(Function* f, Value self, u32 argc, const Value* argv) { const double a = ARGUMENT; return number(js_imul(a, js_number(argv[1]))); }
//: Math.log(1) D
static Value math_log(Function* f, Value self, u32 argc, const Value* argv) { return number(log(ARGUMENT)); }
//: Math.log10(1) D
static Value math_log10(Function* f, Value self, u32 argc, const Value* argv) { return number(log10(ARGUMENT)); }
//: Math.log1p(1) D
static Value math_log1p(Function* f, Value self, u32 argc, const Value* argv) { return number(log1p(ARGUMENT)); }
//: Math.log2(1) D
static Value math_log2(Function* f, Value self, u32 argc, const Value* argv) { return number(log2(ARGUMENT)); }
static Value math_extreme(u32 argc, const Value* argv, bool largest) {
  double found = largest ? -INFINITY : INFINITY;
  for (u32 i = 0; i < argc; i++) {
    const double d = js_number(argv[i]);
    found = largest ? js_max(found, d) : js_min(found, d);
  }
  return number(found);
}
//: Math.max(2) D
static Value math_max(Function* f, Value self, u32 argc, const Value* argv) { return math_extreme(argc, argv, true); }
//: Math.min(2) D
static Value math_min(Function* f, Value self, u32 argc, const Value* argv) { return math_extreme(argc, argv, false); }
//: Math.pow(2) D
static Value math_pow(Function* f, Value self, u32 argc, const Value* argv) { const double a = ARGUMENT; return number(js_power(a, js_number(argv[1]))); }
//: Math.random(0) D
static Value math_random(Function* f, Value self, u32 argc, const Value* argv) { return number(js_random()); }
//: Math.round(1) D
static Value math_round(Function* f, Value self, u32 argc, const Value* argv) { return number(js_round(ARGUMENT)); }
//: Math.sign(1) D
static Value math_sign(Function* f, Value self, u32 argc, const Value* argv) { return number(js_sign(ARGUMENT)); }
//: Math.sin(1) D
static Value math_sin(Function* f, Value self, u32 argc, const Value* argv) { return number(sin(ARGUMENT)); }
//: Math.sinh(1) D
static Value math_sinh(Function* f, Value self, u32 argc, const Value* argv) { return number(sinh(ARGUMENT)); }
//: Math.sqrt(1) D
static Value math_sqrt(Function* f, Value self, u32 argc, const Value* argv) { return number(sqrt(ARGUMENT)); }
//: Math.tan(1) D
static Value math_tan(Function* f, Value self, u32 argc, const Value* argv) { return number(tan(ARGUMENT)); }
//: Math.tanh(1) D
static Value math_tanh(Function* f, Value self, u32 argc, const Value* argv) { return number(tanh(ARGUMENT)); }
//: Math.trunc(1) D
static Value math_trunc(Function* f, Value self, u32 argc, const Value* argv) { return number(trunc(ARGUMENT)); }
