// BigInt: a sign in `flags` and `length` limbs of magnitude, least first and none of them a leading
// zero. Few apps use it, so this is written to be small.

typedef struct Big { Cell cell; u32 limbs[]; } Big;
#define BIG(v) ((Big*)pointer(v))
#define MOST_LIMBS (1u << 15)

static Big* big_new(u32 length) {
  if (length > MOST_LIMBS) js_error(PROTO_RANGE_ERROR, "Maximum BigInt size exceeded");
  Big* b = gc_alloc(sizeof(Big) + (size_t)length * 4, K_BIGINT);
  // Naming the prototype links what shared code does with a BigInt.
  (void)PROTO_BIGINT;
  b->cell.length = length;
  return b;
}
static Value big_value(Big* b, bool negative) {
  while (b->cell.length && !b->limbs[b->cell.length - 1]) b->cell.length--;
  b->cell.flags = negative && b->cell.length;
  return TAG(T_BIGINT) | (u64)(uintptr_t)b;
}

static Value bigint_from64(u64 v, bool is_signed) {
  const bool negative = is_signed && (i64)v < 0;
  if (negative) v = -v;
  Big* b = big_new(2);
  b->limbs[0] = v;
  b->limbs[1] = v >> 32;
  return big_value(b, negative);
}
static Value bigint_from(int v) { return bigint_from64(v, true); }
// The lowest 64 bits, in two's complement.
static u64 bigint_low64(Value v) {
  const Big* b = BIG(v);
  u64 low = b->cell.length ? b->limbs[0] : 0;
  if (b->cell.length > 1) low |= (u64)b->limbs[1] << 32;
  return b->cell.flags ? -low : low;
}

static bool bigint_is_zero(Value v) { return !BIG(v)->cell.length; }

static int compare_limbs(const Big* a, const Big* b) {
  if (a->cell.length != b->cell.length) return a->cell.length < b->cell.length ? -1 : 1;
  for (u32 i = a->cell.length; i--;) if (a->limbs[i] != b->limbs[i]) return a->limbs[i] < b->limbs[i] ? -1 : 1;
  return 0;
}
static int bigint_compare(Value a, Value b) {
  const Big *x = BIG(a), *y = BIG(b);
  if (x->cell.flags != y->cell.flags) return x->cell.flags ? -1 : 1;
  const int order = compare_limbs(x, y);
  return x->cell.flags ? -order : order;
}

// Multiplies in place by a small number and adds another, in a buffer with room.
static void multiply_add(Big* b, u32 by, u32 add) {
  u64 carry = add;
  for (u32 i = 0; i < b->cell.length; i++) {
    carry += (u64)b->limbs[i] * by;
    b->limbs[i] = carry;
    carry >>= 32;
  }
  if (carry) b->limbs[b->cell.length++] = carry;
}
// Divides in place by a small number and returns the remainder.
static u32 divide_small(Big* b, u32 by) {
  u64 rest = 0;
  for (u32 i = b->cell.length; i--;) {
    rest = rest << 32 | b->limbs[i];
    b->limbs[i] = rest / by;
    rest %= by;
  }
  while (b->cell.length && !b->limbs[b->cell.length - 1]) b->cell.length--;
  return rest;
}

static Str* bigint_text(Value v, u32 radix) {
  const Big* from = BIG(v);
  const u32 length = from->cell.length;
  Big* rest = big_new(length);
  memcpy(rest->limbs, from->limbs, (size_t)length * 4);
  const u32 size = length * 32 + 2;
  Bytes* text = gc_alloc(sizeof(Bytes) + size, K_BYTES);
  u32 at = size;
  do text->bytes[--at] = "0123456789abcdefghijklmnopqrstuvwxyz"[divide_small(rest, radix)];
  while (rest->cell.length);
  if (from->cell.flags) text->bytes[--at] = '-';
  return str_latin((const char*)text->bytes + at, size - at);
}

// StringToBigInt, which returns HOLE for text that is not one.
static Value bigint_parse(const Str* s) {
  u32 at = 0, end = s->cell.length;
  while (at < end && is_space(str_at(s, at))) at++;
  while (end > at && is_space(str_at(s, end - 1))) end--;
  u32 radix = 10;
  bool negative = false;
  const u32 second = end - at > 2 && str_at(s, at) == '0' ? str_at(s, at + 1) | 32 : 0;
  if (second == 'x' || second == 'o' || second == 'b') { radix = second == 'x' ? 16 : second == 'o' ? 8 : 2; at += 2; }
  else if (end - at > 1 && (str_at(s, at) == '+' || str_at(s, at) == '-')) negative = str_at(s, at++) == '-';
  if (end - at > MOST_LIMBS * 8) js_error(PROTO_RANGE_ERROR, "Maximum BigInt size exceeded");
  Big* b = big_new((end - at) / 8 + 1);
  b->cell.length = 0;
  for (; at < end; at++) {
    const u32 digit = digit_of(str_at(s, at));
    if (digit >= radix) return HOLE;
    multiply_add(b, radix, digit);
  }
  return big_value(b, negative);
}
static Value js_bigint(Key text) { return bigint_parse(STR(ATOM_VALUE(text))); }

static double bigint_double(Value v) {
  const Big* b = BIG(v);
  const u32 length = b->cell.length;
  double d;
  if (length <= 2) d = (double)(b->cell.flags ? -bigint_low64(v) : bigint_low64(v));
  else {
    // The top 64 bits, with the last one standing for any below, which rounds as all of them would.
    const int shift = __builtin_clz(b->limbs[length - 1]);
    u64 top = (u64)b->limbs[length - 1] << 32 | b->limbs[length - 2];
    u32 below = b->limbs[length - 3];
    if (shift) { top = top << shift | below >> (32 - shift); below <<= shift; }
    bool sticky = below;
    for (u32 i = 0; i + 3 < length; i++) sticky |= b->limbs[i] != 0;
    d = ldexp((double)(top | sticky), (int)(length - 2) * 32 - shift);
  }
  return b->cell.flags ? -d : d;
}

// A whole number as a BigInt.
static Value bigint_of_double(double d) {
  int exponent;
  const u64 mantissa = (u64)ldexp(fabs(frexp(d, &exponent)), 64);
  if (exponent <= 64) return big_value(BIG(bigint_from64(exponent > 0 ? mantissa >> (64 - exponent) : 0, false)), d < 0);
  const int shift = exponent - 64, limb = shift / 32, bit = shift % 32;
  Big* b = big_new(limb + 3);
  b->limbs[limb] = mantissa << bit;
  b->limbs[limb + 1] = mantissa >> (32 - bit);
  b->limbs[limb + 2] = bit ? mantissa >> (64 - bit) : 0;
  return big_value(b, d < 0);
}

static int bigint_order(Value a, Value b) {
  if (!is_bigint(a)) {
    const int order = bigint_order(b, a);
    return order == 2 ? 2 : -order;
  }
  if (is_string(b)) {
    b = bigint_parse(STR(b));
    if (b == HOLE) return 2;
  }
  if (is_bigint(b)) return bigint_compare(a, b);
  const double d = js_number(b);
  if (isnan(d)) return 2;
  if (isinf(d)) return d > 0 ? -1 : 1;
  const int order = bigint_compare(a, bigint_of_double(floor(d)));
  return order ? order < 0 ? -1 : 1 : floor(d) == d ? 0 : -1;
}

// The sum of two magnitudes, or with `subtract` the first less the second, which is no larger.
static Big* add_limbs(const Big* a, const Big* b, bool subtract) {
  if (a->cell.length < b->cell.length) { const Big* t = a; a = b; b = t; }
  Big* out = big_new(a->cell.length + 1);
  i64 carry = 0;
  for (u32 i = 0; i < a->cell.length; i++) {
    const i64 other = i < b->cell.length ? b->limbs[i] : 0;
    carry += a->limbs[i] + (subtract ? -other : other);
    out->limbs[i] = carry;
    carry >>= 32;
  }
  out->limbs[a->cell.length] = subtract ? 0 : carry;
  return out;
}
static Value add_signed(const Big* a, bool negative, const Big* b, bool other) {
  if (negative == other) return big_value(add_limbs(a, b, false), negative);
  if (compare_limbs(a, b) < 0) return big_value(add_limbs(b, a, true), other);
  return big_value(add_limbs(a, b, true), negative);
}

static Value multiply(const Big* a, const Big* b) {
  Big* out = big_new(a->cell.length + b->cell.length);
  for (u32 i = 0; i < a->cell.length; i++) {
    u64 carry = 0;
    for (u32 j = 0; j < b->cell.length; j++) {
      carry += (u64)a->limbs[i] * b->limbs[j] + out->limbs[i + j];
      out->limbs[i + j] = carry;
      carry >>= 32;
    }
    out->limbs[i + b->cell.length] = carry;
  }
  return big_value(out, a->cell.flags ^ b->cell.flags);
}

// Long division a bit at a time, except by one limb.
static Value divide(const Big* a, const Big* b, bool remainder) {
  const u32 size = b->cell.length, length = a->cell.length;
  if (!size) js_error(PROTO_RANGE_ERROR, "Division by zero");
  Big* quotient = big_new(length);
  Big* rest = big_new(size + 1);
  if (size == 1) {
    memcpy(quotient->limbs, a->limbs, (size_t)length * 4);
    rest->limbs[0] = divide_small(quotient, b->limbs[0]);
  } else {
    for (u32 i = length * 32; i--;) {
      u32 carry = a->limbs[i / 32] >> (i % 32) & 1;
      for (u32 j = 0; j <= size; j++) {
        const u32 next = rest->limbs[j] >> 31;
        rest->limbs[j] = rest->limbs[j] << 1 | carry;
        carry = next;
      }
      bool fits = rest->limbs[size];
      for (u32 j = size; !fits && j--;) {
        if (rest->limbs[j] == b->limbs[j]) { fits = !j; continue; }
        fits = rest->limbs[j] > b->limbs[j];
        break;
      }
      if (!fits) continue;
      i64 borrow = 0;
      for (u32 j = 0; j <= size; j++) {
        borrow += (i64)rest->limbs[j] - (j < size ? b->limbs[j] : 0);
        rest->limbs[j] = borrow;
        borrow >>= 32;
      }
      quotient->limbs[i / 32] |= 1u << (i % 32);
    }
  }
  return remainder ? big_value(rest, a->cell.flags) : big_value(quotient, a->cell.flags ^ b->cell.flags);
}

// The number in two's complement, over `size` limbs. The same steps go back again.
static void complement(u32* limbs, u32 size, bool negative) {
  if (!negative) return;
  u64 carry = 1;
  for (u32 i = 0; i < size; i++) {
    carry += (u32)~limbs[i];
    limbs[i] = carry;
    carry >>= 32;
  }
}
static Big* two_complement(const Big* a, u32 size) {
  Big* out = big_new(size);
  memcpy(out->limbs, a->limbs, (size_t)(a->cell.length < size ? a->cell.length : size) * 4);
  complement(out->limbs, size, a->cell.flags);
  return out;
}

static Value big_shift(const Big* a, const Big* by, bool left) {
  if (by->cell.flags) left = !left;
  const u32 length = a->cell.length;
  u32 bits = by->cell.length > 1 || (by->cell.length && by->limbs[0] > MOST_LIMBS * 32) ? MOST_LIMBS * 32 : by->cell.length ? by->limbs[0] : 0;
  const u32 limbs = bits / 32, bit = bits % 32;
  if (left) {
    if (!length) return bigint_from(0);
    Big* out = big_new(length + limbs + 1);
    for (u32 i = 0; i < length; i++) {
      const u64 moved = (u64)a->limbs[i] << bit;
      out->limbs[i + limbs] |= moved;
      out->limbs[i + limbs + 1] = moved >> 32;
    }
    return big_value(out, a->cell.flags);
  }
  // Rounds towards minus infinity, so a negative number which loses a bit moves one further.
  bool lost = false;
  for (u32 i = 0; i < limbs && i < length; i++) lost |= a->limbs[i] != 0;
  Big* out = big_new(limbs < length ? length - limbs + 1 : 1);
  for (u32 i = limbs; i < length; i++) {
    const u64 pair = a->limbs[i] | (i + 1 < length ? (u64)a->limbs[i + 1] << 32 : 0);
    out->limbs[i - limbs] = pair >> bit;
  }
  if (limbs < length) lost |= (a->limbs[limbs] & ((1u << bit) - 1)) != 0;
  if (lost && a->cell.flags) multiply_add(out, 1, 1);
  return big_value(out, a->cell.flags);
}

static Value big_power(Value base, const Big* by) {
  if (by->cell.flags) js_error(PROTO_RANGE_ERROR, "Exponent must be non-negative");
  if (!by->cell.length) return bigint_from(1);
  const Big* b = BIG(base);
  // 0, 1 and -1 stay small however large the exponent.
  if (!b->cell.length || (b->cell.length == 1 && b->limbs[0] == 1)) return b->cell.flags && !(by->limbs[0] & 1) ? bigint_from(1) : base;
  if (by->cell.length > 1 || by->limbs[0] > MOST_LIMBS * 32) js_error(PROTO_RANGE_ERROR, "Maximum BigInt size exceeded");
  Value result = bigint_from(1);
  for (u32 left = by->limbs[0];; base = multiply(BIG(base), BIG(base))) {
    if (left & 1) result = multiply(BIG(result), BIG(base));
    if (!(left >>= 1)) return result;
  }
}

static Value bigint_arithmetic(Value a, Value b, enum Operator op) {
  if (!is_bigint(a) || !is_bigint(b)) js_type_error("Cannot mix BigInt and other types, use explicit conversions");
  const Big *x = BIG(a), *y = BIG(b);
  switch (op) {
    case OP_ADD: return add_signed(x, x->cell.flags, y, y->cell.flags);
    case OP_SUB: return add_signed(x, x->cell.flags, y, !y->cell.flags);
    case OP_MUL: return multiply(x, y);
    case OP_DIV: case OP_MOD: return divide(x, y, op == OP_MOD);
    case OP_POW: return big_power(a, y);
    case OP_SHL: case OP_SHR: return big_shift(x, y, op == OP_SHL);
    case OP_USHR: js_type_error("BigInts have no unsigned right shift, use >> instead");
    default: {
      const u32 size = (x->cell.length > y->cell.length ? x->cell.length : y->cell.length) + 1;
      Big *out = two_complement(x, size), *other = two_complement(y, size);
      for (u32 i = 0; i < size; i++) out->limbs[i] = op == OP_AND ? out->limbs[i] & other->limbs[i] : op == OP_OR ? out->limbs[i] | other->limbs[i] : out->limbs[i] ^ other->limbs[i];
      const bool negative = out->limbs[size - 1] >> 31;
      complement(out->limbs, size, negative);
      return big_value(out, negative);
    }
  }
}

static Value to_bigint(Value v) {
  v = js_primitive(v, 1);
  if (is_bigint(v)) return v;
  if (is_bool(v)) return bigint_from(v & 1);
  if (!is_string(v)) js_type_error("Cannot convert to a BigInt");
  const Value parsed = bigint_parse(STR(v));
  if (parsed == HOLE) js_error(PROTO_SYNTAX_ERROR, "Cannot convert string to a BigInt");
  return parsed;
}

//: new BigInt(1) BIGINT G
static Value bigint_construct(Function* f, Value self, u32 argc, const Value* argv) {
  if (self == HOLE) js_type_error("BigInt is not a constructor");
  const Value v = js_primitive(argv[0], 1);
  if (!is_number(v)) return to_bigint(v);
  const double d = to_double(v);
  if (!isfinite(d) || trunc(d) != d) js_error(PROTO_RANGE_ERROR, "The number cannot be converted to a BigInt because it is not an integer");
  return bigint_of_double(d);
}

// `asIntN` and `asUintN`: the value modulo 2 to the power of `bits`.
static Value bigint_wrap(const Value* argv, bool is_signed) {
  const double bits = to_integer(argv[0]);
  if (bits < 0 || bits > 9007199254740991.0) js_error(PROTO_RANGE_ERROR, "Invalid value: not a valid index");
  const Value v = to_bigint(argv[1]);
  const Big* a = BIG(v);
  if (!bits) return bigint_from(0);
  // It already fits.
  if (bits > a->cell.length * 32.0 && (is_signed || !a->cell.flags)) return v;
  if (bits > MOST_LIMBS * 32.0) js_error(PROTO_RANGE_ERROR, "Maximum BigInt size exceeded");
  const u32 count = bits, size = (count + 31) / 32, top = (count - 1) % 32;
  Big* out = two_complement(a, size);
  out->limbs[size - 1] &= 0xffffffffu >> (31 - top);
  const bool negative = is_signed && out->limbs[size - 1] >> top & 1;
  if (negative) {
    out->limbs[size - 1] |= ~(0xffffffffu >> (31 - top));
    complement(out->limbs, size, true);
  }
  return big_value(out, negative);
}
//: BigInt.asIntN(2) G
static Value bigint_as_int_n(Function* f, Value self, u32 argc, const Value* argv) { return bigint_wrap(argv, true); }
//: BigInt.asUintN(2) G
static Value bigint_as_uint_n(Function* f, Value self, u32 argc, const Value* argv) { return bigint_wrap(argv, false); }

static Value bigint_this(Value self) {
  const Value v = unboxed(self);
  if (!is_bigint(v)) js_type_error("Not a BigInt");
  return v;
}
//= BigInt.prototype.@toStringTag "BigInt"
//: BigInt.prototype.toString(0) S
static Value bigint_to_string(Function* f, Value self, u32 argc, const Value* argv) {
  const Value v = bigint_this(self);
  const double radix = is_undefined(argv[0]) ? 10 : to_integer(argv[0]);
  if (radix < 2 || radix > 36) js_error(PROTO_RANGE_ERROR, "toString() radix must be between 2 and 36");
  return string(bigint_text(v, radix));
}
//: BigInt.prototype.toLocaleString(0) S
static Value bigint_to_locale_string(Function* f, Value self, u32 argc, const Value* argv) {
  return locale_call(LOCALE_NUMBER, 3, (Value[]){ bigint_this(self), argv[0], argv[1] });
}
//: BigInt.prototype.valueOf(0) G
static Value bigint_value_of(Function* f, Value self, u32 argc, const Value* argv) { return bigint_this(self); }
