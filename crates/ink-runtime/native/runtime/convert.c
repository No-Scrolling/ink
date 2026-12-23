// Conversions and operators, as ECMA-262 defines them.
// The functions of `bigint.c` are only here in programs that can make a BigInt. Those that take two
// values accept any mixture, and throw for one that the language does not allow.
enum Operator { OP_ADD, OP_SUB, OP_MUL, OP_DIV, OP_MOD, OP_POW, OP_AND, OP_OR, OP_XOR, OP_SHL, OP_SHR, OP_USHR };

static i32 to_int32(double d) {
  const i32 i = (i32)d;
  if (likely(i == d)) return i;
  if (!isfinite(d)) return 0;
  d = fmod(trunc(d), 4294967296.0);
  return (i32)(u32)(i64)d;
}

static double to_integer(Value v) {
  const double d = js_number(v);
  return isnan(d) ? 0 : trunc(d) + 0.0;
}

// JavaScript's `%` is C's `fmod`, with a fast path for small whole numbers.
INLINE double js_mod(double a, double b) {
  if (a >= 0 && b > 0 && a <= 0x7fffffff && b <= 0x7fffffff) {
    const i32 x = (i32)a, y = (i32)b;
    if (x == a && y == b) return x ? x % y : a;
  }
  return fmod(a, b);
}

// The shortest digits of a number, with Grisu3 (Loitsch, "Printing floating-point numbers quickly and
// accurately with integers"). A number is `f * 2^e`, and these are 10^-348, 10^-340 and so on.
static const u64 powers_of_ten[] = {
  0xfa8fd5a0081c0288, 0xbaaee17fa23ebf76, 0x8b16fb203055ac76, 0xcf42894a5dce35ea, 0x9a6bb0aa55653b2d, 0xe61acf033d1a45df, 0xab70fe17c79ac6ca, 0xff77b1fcbebcdc4f,
  0xbe5691ef416bd60c, 0x8dd01fad907ffc3c, 0xd3515c2831559a83, 0x9d71ac8fada6c9b5, 0xea9c227723ee8bcb, 0xaecc49914078536d, 0x823c12795db6ce57, 0xc21094364dfb5637,
  0x9096ea6f3848984f, 0xd77485cb25823ac7, 0xa086cfcd97bf97f4, 0xef340a98172aace5, 0xb23867fb2a35b28e, 0x84c8d4dfd2c63f3b, 0xc5dd44271ad3cdba, 0x936b9fcebb25c996,
  0xdbac6c247d62a584, 0xa3ab66580d5fdaf6, 0xf3e2f893dec3f126, 0xb5b5ada8aaff80b8, 0x87625f056c7c4a8b, 0xc9bcff6034c13053, 0x964e858c91ba2655, 0xdff9772470297ebd,
  0xa6dfbd9fb8e5b88f, 0xf8a95fcf88747d94, 0xb94470938fa89bcf, 0x8a08f0f8bf0f156b, 0xcdb02555653131b6, 0x993fe2c6d07b7fac, 0xe45c10c42a2b3b06, 0xaa242499697392d3,
  0xfd87b5f28300ca0e, 0xbce5086492111aeb, 0x8cbccc096f5088cc, 0xd1b71758e219652c, 0x9c40000000000000, 0xe8d4a51000000000, 0xad78ebc5ac620000, 0x813f3978f8940984,
  0xc097ce7bc90715b3, 0x8f7e32ce7bea5c70, 0xd5d238a4abe98068, 0x9f4f2726179a2245, 0xed63a231d4c4fb27, 0xb0de65388cc8ada8, 0x83c7088e1aab65db, 0xc45d1df942711d9a,
  0x924d692ca61be758, 0xda01ee641a708dea, 0xa26da3999aef774a, 0xf209787bb47d6b85, 0xb454e4a179dd1877, 0x865b86925b9bc5c2, 0xc83553c5c8965d3d, 0x952ab45cfa97a0b3,
  0xde469fbd99a05fe3, 0xa59bc234db398c25, 0xf6c69a72a3989f5c, 0xb7dcbf5354e9bece, 0x88fcf317f22241e2, 0xcc20ce9bd35c78a5, 0x98165af37b2153df, 0xe2a0b5dc971f303a,
  0xa8d9d1535ce3b396, 0xfb9b7cd9a4a7443c, 0xbb764c4ca7a44410, 0x8bab8eefb6409c1a, 0xd01fef10a657842c, 0x9b10a4e5e9913129, 0xe7109bfba19c0c9d, 0xac2820d9623bf429,
  0x80444b5e7aa7cf85, 0xbf21e44003acdd2d, 0x8e679c2f5e44ff8f, 0xd433179d9c8cb841, 0x9e19db92b4e31ba9, 0xeb96bf6ebadf77d9, 0xaf87023b9bf0ee6b,
};

static u64 times_high(u64 a, u64 b) { return (u64)(((unsigned __int128)a * b + (1ull << 63)) >> 64); }

// Moves the last digit towards the number, and says whether the result is certain to be shortest and closest.
static bool round_weed(char* last, u64 distance, u64 unsafe, u64 rest, u64 step, u64 unit) {
  const u64 small = distance - unit, big = distance + unit;
  while (rest < small && unsafe - rest >= step && (rest + step < small || small - rest >= rest + step - small)) { --*last; rest += step; }
  if (rest < big && unsafe - rest >= step && (rest + step < big || big - rest > rest + step - big)) return false;
  return 2 * unit <= rest && rest <= unsafe - 4 * unit;
}

// The digits of a positive finite number and the exponent of the first, or 0 for the few it cannot be sure of.
static int grisu(double d, char* digits, int* exponent) {
  const u64 bits = number(d), fraction = bits & ((1ull << 52) - 1);
  const int biased = bits >> 52;
  const u64 f = biased ? fraction | 1ull << 52 : fraction;
  const int e = (biased ? biased : 1) - 1075;
  const int shift = __builtin_clzll(f);
  const int top = __builtin_clzll(2 * f + 1);
  // The number and the halfway points to its neighbours, all over one power of two.
  const u64 value = f << shift, above = (2 * f + 1) << top;
  const u64 below = (fraction == 0 && biased > 1 ? 4 * f - 1 : 2 * f - 1) << (top - (fraction == 0 && biased > 1 ? 1 : 0));
  const int binary = e - shift;
  const u32 index = (347 + (int)ceil((-61 - binary) * 0.30102999566398114)) / 8 + 1;
  const int power = -348 + 8 * (int)index;
  const int scale = -(binary + (int)floor(power * 3.321928094887362) - 63 + 64);
  const u64 c = powers_of_ten[index];
  const u64 high = times_high(above, c) + 1, one = 1ull << scale;
  u64 unit = 1, unsafe = high - (times_high(below, c) - 1), distance = high - times_high(value, c);
  u32 whole = high >> scale;
  u64 rest = high & (one - 1);
  u32 divisor = 1;
  int kappa = 1, count = 0;
  while (whole / divisor >= 10) { divisor *= 10; kappa++; }
  while (kappa > 0) {
    digits[count++] = '0' + whole / divisor;
    whole %= divisor;
    kappa--;
    const u64 left = ((u64)whole << scale) + rest;
    if (left < unsafe) {
      if (!round_weed(&digits[count - 1], distance, unsafe, left, (u64)divisor << scale, unit)) return 0;
      goto done;
    }
    divisor /= 10;
  }
  for (;;) {
    rest *= 10; unit *= 10; unsafe *= 10;
    digits[count++] = '0' + (rest >> scale);
    rest &= one - 1;
    kappa--;
    if (rest < unsafe) break;
  }
  if (!round_weed(&digits[count - 1], distance * unit, unsafe, rest, one, unit)) return 0;
done:
  *exponent = kappa - power + count - 1;
  return count;
}

// The digits of the shortest decimal which reads back as `d`, and the exponent of the first.
static int shortest(double d, char* digits, int* exponent) {
  int count = 0;
  // Most numbers in apps have a few decimals, and dividing two exact numbers tells which.
  double scale = 1;
  for (int places = 0; places < 8; places++, scale *= 10) {
    const double scaled = nearbyint(d * scale);
    if (!(scaled < 1e15)) break;
    if (scaled / scale != d) continue;
    char text[16];
    char* at = text + sizeof text;
    u64 left = (u64)scaled;
    do *--at = '0' + left % 10; while (left /= 10);
    count = text + sizeof text - at;
    memcpy(digits, at, count);
    *exponent = count - 1 - places;
    break;
  }
  if (!count) count = grisu(d, digits, exponent);
  if (!count) {
    char text[32];
    for (int precision = 0; precision < 17; precision++) {
      snprintf(text, sizeof text, "%.*e", precision, d);
      if (strtod(text, NULL) == d) break;
    }
    char* e = strchr(text, 'e');
    *exponent = atoi(e + 1);
    for (char* c = text; c < e; c++) if (*c != '.') digits[count++] = *c;
  }
  while (count > 1 && digits[count - 1] == '0') count--;
  return count;
}

static Str* number_text(double d) {
  char text[40];
  const i32 i = (i32)d;
  if (i == d) {
    char* at = text + sizeof text;
    u32 rest = i < 0 ? -(u32)i : (u32)i;
    do *--at = '0' + rest % 10; while (rest /= 10);
    if (i < 0) *--at = '-';
    return str_latin(at, text + sizeof text - at);
  }
  if (isnan(d)) return str_latin("NaN", 3);
  if (isinf(d)) return d < 0 ? str_latin("-Infinity", 9) : str_latin("Infinity", 8);
  char digits[24];
  int exponent;
  char* to = text;
  if (d < 0) { *to++ = '-'; d = -d; }
  const int count = shortest(d, digits, &exponent), n = exponent + 1;
  if (n > 21 || n < -5) {
    *to++ = digits[0];
    if (count > 1) { *to++ = '.'; memcpy(to, digits + 1, count - 1); to += count - 1; }
    to += snprintf(to, 8, "e%c%d", exponent < 0 ? '-' : '+', abs(exponent));
  } else if (n <= 0) {
    *to++ = '0'; *to++ = '.';
    for (int zero = n; zero < 0; zero++) *to++ = '0';
    memcpy(to, digits, count); to += count;
  } else {
    for (int at = 0; at < n || at < count; at++) {
      if (at == n) *to++ = '.';
      *to++ = at < count ? digits[at] : '0';
    }
  }
  return str_latin(text, to - text);
}

static bool is_space(u32 c) {
  return c == ' ' || (c >= 9 && c <= 13) || c == 0xa0 || c == 0xfeff || c == 0x1680 || (c >= 0x2000 && c <= 0x200a)
    || c == 0x2028 || c == 0x2029 || c == 0x202f || c == 0x205f || c == 0x3000;
}

static u32 digit_of(u32 c) {
  return c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'z' ? c - 'a' + 10 : c >= 'A' && c <= 'Z' ? c - 'A' + 10 : 99;
}

// Reads the longest decimal number at `at`, moving past it. Returns NaN, unmoved, if there is none.
static double read_decimal(const Str* s, u32* at) {
  const u32 length = s->cell.length;
  u32 i = *at, digits = 0;
  if (i < length && (str_at(s, i) == '+' || str_at(s, i) == '-')) i++;
  static const char infinity[] = "Infinity";
  u32 matched = 0;
  while (matched < 8 && i + matched < length && str_at(s, i + matched) == (u8)infinity[matched]) matched++;
  if (matched == 8) {
    const double sign = str_at(s, *at) == '-' ? -1 : 1;
    *at = i + 8;
    return sign * INFINITY;
  }
  for (; i < length && str_at(s, i) - '0' < 10; i++) digits++;
  if (i < length && str_at(s, i) == '.') for (i++; i < length && str_at(s, i) - '0' < 10; i++) digits++;
  if (!digits) return NAN;
  if (i < length && (str_at(s, i) | 32) == 'e') {
    u32 e = i + 1;
    if (e < length && (str_at(s, e) == '+' || str_at(s, e) == '-')) e++;
    if (e < length && str_at(s, e) - '0' < 10) { while (e < length && str_at(s, e) - '0' < 10) e++; i = e; }
  }
  char small[64];
  const u32 count = i - *at;
  char* text = count < sizeof small ? small : malloc(count + 1);
  if (!text) out_of_memory();
  for (u32 j = 0; j < count; j++) text[j] = str_at(s, *at + j);
  text[count] = 0;
  const double d = strtod(text, NULL);
  if (text != small) free(text);
  *at = i;
  return d;
}

// Digits in a radix other than ten, rounding exactly for powers of two.
static double read_radix(const Str* s, u32* at, u32 radix) {
  double value = 0;
  const u32 start = *at, length = s->cell.length;
  for (; *at < length && digit_of(str_at(s, *at)) < radix; ++*at) value = value * radix + digit_of(str_at(s, *at));
  if (*at == start) return NAN;
  if (value < 9007199254740992.0) return value;
  if (radix == 10) { u32 first = 0; return read_decimal(str_slice((Str*)s, start, *at), &first); }
  if (radix & (radix - 1)) return value;
  char text[1100];
  u32 bits = 0;
  const u32 width = __builtin_ctz(radix);
  text[0] = '0'; text[1] = 'x'; bits = 2;
  // Collects the digits as binary, then as hexadecimal for strtod, which rounds to even.
  u32 nibble = 0, held = ((*at - start) * width) % 4 ? 4 - ((*at - start) * width) % 4 : 0;
  for (u32 i = start; i < *at && bits < sizeof text - 2; i++) {
    const u32 digit = digit_of(str_at(s, i));
    for (u32 bit = width; bit--;) {
      nibble = nibble << 1 | (digit >> bit & 1);
      if (++held == 4) { text[bits++] = "0123456789abcdef"[nibble]; nibble = held = 0; }
    }
  }
  text[bits] = 0;
  return strtod(text, NULL);
}

static double string_number(const Str* s) {
  u32 at = 0, end = s->cell.length;
  while (at < end && is_space(str_at(s, at))) at++;
  while (end > at && is_space(str_at(s, end - 1))) end--;
  if (at == end) return 0;
  double d;
  const u32 second = end - at > 2 && str_at(s, at) == '0' ? str_at(s, at + 1) | 32 : 0;
  if (second == 'x' || second == 'o' || second == 'b') {
    at += 2;
    d = read_radix(s, &at, second == 'x' ? 16 : second == 'o' ? 8 : 2);
  } else d = read_decimal(s, &at);
  return at == end ? d : NAN;
}

static double js_number(Value v) {
  if (likely(is_number(v))) return to_double(v);
  switch (tag(v)) {
    case T_UNDEFINED: return NAN;
    case T_NULL: return 0;
    case T_BOOL: return v & 1;
    case T_STRING: return string_number(STR(v));
    case T_OBJECT: return js_number(js_primitive(v, 1));
    case T_BIGINT: js_type_error("Cannot convert a BigInt value to a number");  //? BIGINT
    default: js_type_error("Cannot convert a Symbol value to a number");
  }
}

static Str* js_string(Value v) {
  if (likely(is_string(v))) return STR(v);
  if (is_number(v)) return number_text(to_double(v));
  switch (tag(v)) {
    case T_UNDEFINED: return STR(TEXT(undefined));
    case T_NULL: return STR(TEXT(null));
    case T_BOOL: return STR(v & 1 ? TEXT(true) : TEXT(false));
    case T_BIGINT: return bigint_text(v, 10);  //? BIGINT
    case T_OBJECT: return js_string(js_primitive(v, 2));
    default: js_type_error("Cannot convert a Symbol value to a string");
  }
}

static Value js_primitive(Value v, int hint) {
  if (!is_object(v)) return v;
  const Value exotic = js_get(v, SYM_toPrimitive);
  if (!is_nullish(exotic)) {
    const Value result = js_call1(exotic, v, hint == 0 ? TEXT(default) : hint == 1 ? TEXT(number) : TEXT(string));
    if (is_object(result)) js_type_error("Cannot convert object to primitive value");
    return result;
  }
  for (int i = 0; i < 2; i++) {
    const Value method = js_get(v, (hint == 2) == (i == 0) ? A_toString : A_valueOf);
    if (!is_function(method)) continue;
    const Value result = js_call0(method, v);
    if (!is_object(result)) return result;
  }
  js_type_error("Cannot convert object to primitive value");
}

static bool js_truthy(Value v) {
  if (is_object(v)) return true;
  if (is_number(v)) { const double d = to_double(v); return d < 0 || d > 0; }
  if (is_string(v)) return STR(v)->cell.length;
  if (is_bigint(v)) return !bigint_is_zero(v);  //? BIGINT
  return v == JS_TRUE || is_symbol(v) || is_builtin(v);
}

static Value js_object_of(Value v) {
  if (is_object(v)) return v;
  if (is_nullish(v)) js_type_error("Cannot convert undefined or null to object");
  Obj* o = object_alloc(sizeof(Array), K_BOXED, PROTO_OBJECT);
  ((Boxed*)o)->value = v;
  o->shape = shape_of_proto(proto_of(v));
  return object(o);
}

static Value js_typeof(Value v) {
  switch (tag(v)) {
    case T_UNDEFINED: return is_builtin(v) ? TEXT(function) : TEXT(undefined);
    case T_NULL: return TEXT(object);
    case T_BOOL: return TEXT(boolean);
    case T_SYMBOL: return TEXT(symbol);
    case T_BIGINT: return TEXT(bigint);
    case T_STRING: return TEXT(string);
    case T_OBJECT: return is_callable(v) ? TEXT(function) : TEXT(object);
    default: return TEXT(number);
  }
}

static bool js_strict_equal(Value a, Value b) {
  if (is_number(a)) return is_number(b) && to_double(a) == to_double(b);
  if (a == b) return true;
  if (is_string(a)) return is_string(b) && str_equal(STR(a), STR(b));
  if (is_bigint(a) && is_bigint(b)) return bigint_compare(a, b) == 0;  //? BIGINT
  return false;
}
// `===`, except that a NaN which stays the same one counts as equal.
INLINE bool js_unchanged(Value a, Value b) { return a == b || js_strict_equal(a, b); }

// Object.is, and with `zeroes` SameValueZero, which Map, Set and includes use.
static bool same_value(Value a, Value b, bool zeroes) {
  if (is_number(a) && is_number(b)) {
    const double x = to_double(a), y = to_double(b);
    if (isnan(x)) return isnan(y);
    return x == y && (zeroes || signbit(x) == signbit(y));
  }
  return js_strict_equal(a, b);
}
static bool js_same(Value a, Value b) { return same_value(a, b, false); }

static bool js_equal(Value a, Value b) {
  for (;;) {
    if (is_nullish(a) || is_nullish(b)) return is_nullish(a) && is_nullish(b);
    if (is_number(a) && is_number(b)) return to_double(a) == to_double(b);
    if (tag(a) == tag(b)) return js_strict_equal(a, b);
    if (is_object(a)) { if (is_object(b)) return a == b; a = js_primitive(a, 0); continue; }
    if (is_object(b)) { b = js_primitive(b, 0); continue; }
    if (is_symbol(a) || is_symbol(b)) return false;
    if (is_bigint(a) || is_bigint(b)) return bigint_order(a, b) == 0;  //? BIGINT
    return js_number(a) == js_number(b);
  }
}

static Value js_add(Value a, Value b) {
  if (likely(is_number(a) && is_number(b))) return number(to_double(a) + to_double(b));
  if (is_string(a) && is_string(b)) return string(str_concat(STR(a), STR(b)));
  a = js_primitive(a, 0);
  b = js_primitive(b, 0);
  if (is_string(a) || is_string(b)) {
    Str* x = js_string(a);
    return string(str_concat(x, js_string(b)));
  }
  if (is_bigint(a) || is_bigint(b)) return bigint_arithmetic(a, b, OP_ADD);  //? BIGINT
  const double x = js_number(a);
  return number(x + js_number(b));
}

// `a < b`, or with `or_equal` `a <= b`. With `swapped` the operands were `b > a`, whose left side
// converts first.
static bool js_less(Value a, Value b, bool swapped, bool or_equal) {
  if (swapped) { b = js_primitive(b, 1); a = js_primitive(a, 1); }
  else { a = js_primitive(a, 1); b = js_primitive(b, 1); }
  if (is_string(a) && is_string(b)) return str_compare(STR(a), STR(b)) < (int)or_equal;
  if (is_bigint(a) || is_bigint(b)) return bigint_order(a, b) < (int)or_equal;  //? BIGINT
  const double x = js_number(a), y = js_number(b);
  return or_equal ? x <= y : x < y;
}

static Value js_numeric(Value v) {
  v = js_primitive(v, 1);
  if (is_bigint(v)) return v;  //? BIGINT
  return number(js_number(v));
}

static double js_power(double a, double b) {
  if (isnan(b) || (fabs(a) == 1 && isinf(b))) return NAN;
  return pow(a, b);
}

static double arithmetic(double a, double b, enum Operator op) {
  switch (op) {
    case OP_SUB: return a - b;
    case OP_MUL: return a * b;
    case OP_DIV: return a / b;
    case OP_MOD: return js_mod(a, b);
    case OP_POW: return js_power(a, b);
    case OP_AND: return to_int32(a) & to_int32(b);
    case OP_OR: return to_int32(a) | to_int32(b);
    case OP_XOR: return to_int32(a) ^ to_int32(b);
    case OP_SHL: return (i32)((u32)to_int32(a) << (to_int32(b) & 31));
    case OP_SHR: return to_int32(a) >> (to_int32(b) & 31);
    default: return (u32)to_int32(a) >> (to_int32(b) & 31);
  }
}

static Value js_arithmetic(Value a, Value b, enum Operator op) {
  if (likely(is_number(a) && is_number(b))) return number(arithmetic(to_double(a), to_double(b), op));
  a = js_numeric(a);
  b = js_numeric(b);
  if (is_bigint(a) || is_bigint(b)) return bigint_arithmetic(a, b, op);  //? BIGINT
  return number(arithmetic(to_double(a), to_double(b), op));
}

static Value js_negate(Value v) {
  v = js_numeric(v);
  if (is_bigint(v)) return bigint_arithmetic(bigint_from(0), v, OP_SUB);  //? BIGINT
  return number(-to_double(v));
}

static Value js_not_bits(Value v) {
  v = js_numeric(v);
  if (is_bigint(v)) return bigint_arithmetic(v, bigint_from(-1), OP_XOR);  //? BIGINT
  return number(~to_int32(to_double(v)));
}

static Value js_increment(Value v, int by) {
  if (is_bigint(v)) return bigint_arithmetic(v, bigint_from(by), OP_ADD);  //? BIGINT
  return number(to_double(v) + by);
}
