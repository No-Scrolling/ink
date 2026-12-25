// `Number`, `Boolean`, `Math` and the global functions on numbers.

static double number_this(Value self) {
  const Value v = unboxed(self);
  if (is_number(v)) return to_double(v);
  if (self == S->protos[PROTO_NUMBER]) return 0;
  js_type_error("Not a number");
}

//: new Number(1) NUMBER D
static Value number_construct(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = js_take_new_target();
  Value v = integer(0);
  if (argc) {
    v = js_numeric(argv[0]);
    if (is_bigint(v)) v = number(bigint_double(v));  //? BIGINT
  }
  return self == HOLE ? boxed_new(v, target, PROTO_NUMBER) : v;
}
//= Number.EPSILON 2.220446049250313e-16
//= Number.MAX_SAFE_INTEGER 9007199254740991
//= Number.MAX_VALUE 1.7976931348623157e+308
//= Number.MIN_SAFE_INTEGER -9007199254740991
//= Number.MIN_VALUE 5e-324
//= Number.NaN NaN
//= Number.NEGATIVE_INFINITY -Infinity
//= Number.POSITIVE_INFINITY Infinity

//: Number.isFinite(1) B
static Value number_is_finite(Function* f, Value self, u32 argc, const Value* argv) { return boolean(is_number(argv[0]) && isfinite(to_double(argv[0]))); }
//: Number.isNaN(1) B
static Value number_is_nan(Function* f, Value self, u32 argc, const Value* argv) { return boolean(is_number(argv[0]) && isnan(to_double(argv[0]))); }
static bool is_whole(Value v) { return is_number(v) && isfinite(to_double(v)) && trunc(to_double(v)) == to_double(v); }
//: Number.isInteger(1) B
static Value number_is_integer(Function* f, Value self, u32 argc, const Value* argv) { return boolean(is_whole(argv[0])); }
//: Number.isSafeInteger(1) B
static Value number_is_safe_integer(Function* f, Value self, u32 argc, const Value* argv) { return boolean(is_whole(argv[0]) && fabs(to_double(argv[0])) <= 9007199254740991.0); }
//: isNaN(1) B
static Value global_is_nan(Function* f, Value self, u32 argc, const Value* argv) { return boolean(isnan(js_number(argv[0]))); }
//: isFinite(1) B
static Value global_is_finite(Function* f, Value self, u32 argc, const Value* argv) { return boolean(isfinite(js_number(argv[0]))); }

// The text of a string after its leading space, and whether it starts with `-`.
static const Str* number_start(Value v, u32* at, bool* negative) {
  const Str* s = js_string(v);
  u32 i = 0;
  while (i < s->cell.length && is_space(str_at(s, i))) i++;
  *at = i;
  *negative = i < s->cell.length && str_at(s, i) == '-';
  return s;
}

//: parseFloat(1) D
//: Number.parseFloat(1) D
static Value parse_float(Function* f, Value self, u32 argc, const Value* argv) {
  u32 at;
  bool negative;
  const Str* s = number_start(argv[0], &at, &negative);
  return number(read_decimal(s, &at));
}

//: parseInt(2) D
//: Number.parseInt(2) D
static Value parse_int(Function* f, Value self, u32 argc, const Value* argv) {
  u32 at;
  bool negative;
  const Str* s = number_start(argv[0], &at, &negative);
  i32 radix = to_int32(js_number(argv[1]));
  if (at < s->cell.length && (str_at(s, at) == '+' || str_at(s, at) == '-')) at++;
  if ((radix == 0 || radix == 16) && at + 1 < s->cell.length && str_at(s, at) == '0' && (str_at(s, at + 1) | 32) == 'x') { at += 2; radix = 16; }
  if (!radix) radix = 10;
  if (radix < 2 || radix > 36) return number(NAN);
  const double d = read_radix(s, &at, radix);
  return number(negative ? -d : d);
}

// Any radix but ten: digits of the fraction until they tell the number from its neighbours.
static Str* number_radix(double d, u32 radix) {
  static const char digits[] = "0123456789abcdefghijklmnopqrstuvwxyz";
  if (!isfinite(d) || radix == 10) return number_text(d);
  char text[2200];
  u32 point = sizeof text / 2, end = point;
  const bool negative = d < 0;
  d = fabs(d);
  double whole = floor(d), fraction = d - whole, margin = 0.5 * (nextafter(d, INFINITY) - d);
  if (margin < 5e-324) margin = 5e-324;
  if (fraction >= margin) {
    text[end++] = '.';
    do {
      fraction *= radix;
      margin *= radix;
      u32 digit = fraction;
      text[end++] = digits[digit];
      fraction -= digit;
      if ((fraction > 0.5 || (fraction == 0.5 && digit & 1)) && fraction + margin > 1) {
        // Rounds up, carrying into earlier digits.
        for (;;) {
          if (--end == point) { whole += 1; break; }
          digit = digit_of(text[end]);
          if (digit + 1 < radix) { text[end++] = digits[digit + 1]; break; }
        }
        break;
      }
    } while (fraction >= margin);
  }
  u32 start = point;
  // Digits below the precision of a large number are zeros.
  while (whole / radix >= 9007199254740992.0) { whole /= radix; text[--start] = '0'; }
  do {
    const double rest = fmod(whole, radix);
    text[--start] = digits[(u32)rest];
    whole = (whole - rest) / radix;
  } while (whole > 0);
  if (negative) text[--start] = '-';
  return str_latin(text + start, end - start);
}

//: Number.prototype.toString(1) S
static Value number_to_string(Function* f, Value self, u32 argc, const Value* argv) {
  const double d = number_this(self);
  const double radix = is_undefined(argv[0]) ? 10 : to_integer(argv[0]);
  if (radix < 2 || radix > 36) js_error(PROTO_RANGE_ERROR, "toString() radix must be between 2 and 36");
  return string(number_radix(d, radix));
}
//: Number.prototype.toLocaleString(0) S
static Value number_to_locale_string(Function* f, Value self, u32 argc, const Value* argv) {
  return locale_call(LOCALE_NUMBER, 3, (Value[]){ number(number_this(self)), argv[0], argv[1] });
}
//: Number.prototype.valueOf(0) D
static Value number_value_of(Function* f, Value self, u32 argc, const Value* argv) { return number(number_this(self)); }

// The language rounds an exact half away from zero and `printf` to even, so a half is moved up first.
// `kept` is how many digits stay. A double has at most 767 significant digits.
static double round_half_up(double d, int kept) {
  char text[800];
  if (kept < 0) return d;
  snprintf(text, sizeof text, "%.780e", d);
  // The digits, without the point after the first.
  text[1] = text[0];
  const char* at = text + 1 + kept;
  if (*at++ != '5') return d;
  while (*at == '0') at++;
  return *at == 'e' ? nextafter(d, INFINITY) : d;
}

//: Number.prototype.toFixed(1) S
static Value number_to_fixed(Function* f, Value self, u32 argc, const Value* argv) {
  double d = number_this(self);
  const double places = to_integer(argv[0]);
  if (!(places >= 0 && places <= 100)) js_error(PROTO_RANGE_ERROR, "toFixed() digits argument must be between 0 and 100");
  if (!(fabs(d) < 1e21)) return string(number_text(d));
  char text[132];
  char* to = text;
  if (d < 0) { *to++ = '-'; d = -d; }
  // Loses the sign of -0, which `printf` would write.
  d += 0.0;
  if (d) {
    char scientific[16];
    snprintf(scientific, sizeof scientific, "%.0e", d);
    int exponent = atoi(strchr(scientific, 'e') + 1);
    // That was rounded, which may have carried into the exponent.
    if (d < pow(10, exponent)) exponent--;
    // Only a number with few binary places can be exactly half way.
    const double doubled = ldexp(d, (int)places + 1);
    if (doubled == trunc(doubled) && fmod(doubled, 2) == 1) d = round_half_up(d, exponent + 1 + (int)places);
  } else d = 0;
  to += snprintf(to, sizeof text - 1, "%.*f", (int)places, d);
  return string(str_latin(text, to - text));
}

// `toExponential` and `toPrecision`: `count` significant digits, or the shortest with none.
static Value number_digits(double d, int count, bool precision) {
  char text[128], digits[128];
  char* to = text;
  int exponent = 0;
  if (d < 0) { *to++ = '-'; d = -d; }
  d += 0.0;
  if (!count) {
    if (d) count = shortest(d, digits, &exponent);
    else digits[0] = '0', count = 1;
  } else {
    char scientific[128];
    if (d) d = round_half_up(d, count);
    snprintf(scientific, sizeof scientific, "%.*e", count - 1, d);
    digits[0] = scientific[0];
    if (count > 1) memcpy(digits + 1, scientific + 2, count - 1);
    exponent = atoi(strchr(scientific, 'e') + 1);
  }
  if (!precision || exponent < -6 || exponent >= count) {
    *to++ = digits[0];
    if (count > 1) { *to++ = '.'; memcpy(to, digits + 1, count - 1); to += count - 1; }
    to += snprintf(to, 8, "e%c%d", exponent < 0 ? '-' : '+', abs(exponent));
  } else {
    if (exponent < 0) {
      *to++ = '0'; *to++ = '.';
      for (int zero = exponent + 1; zero < 0; zero++) *to++ = '0';
    }
    for (int i = 0; i < count; i++) {
      *to++ = digits[i];
      if (i == exponent && i + 1 < count) *to++ = '.';
    }
  }
  return string(str_latin(text, to - text));
}

//: Number.prototype.toExponential(1) S
static Value number_to_exponential(Function* f, Value self, u32 argc, const Value* argv) {
  const double d = number_this(self), places = to_integer(argv[0]);
  if (!isfinite(d)) return string(number_text(d));
  if (!(places >= 0 && places <= 100)) js_error(PROTO_RANGE_ERROR, "toExponential() argument must be between 0 and 100");
  return number_digits(d, is_undefined(argv[0]) ? 0 : (int)places + 1, false);
}
//: Number.prototype.toPrecision(1) S
static Value number_to_precision(Function* f, Value self, u32 argc, const Value* argv) {
  const double d = number_this(self);
  if (is_undefined(argv[0])) return string(number_text(d));
  const double count = to_integer(argv[0]);
  if (!isfinite(d)) return string(number_text(d));
  if (!(count >= 1 && count <= 100)) js_error(PROTO_RANGE_ERROR, "toPrecision() argument must be between 1 and 100");
  return number_digits(d, count, true);
}

// Boolean

//: new Boolean(1) BOOLEAN B
static Value boolean_construct(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = js_take_new_target();
  const Value v = boolean(js_truthy(argv[0]));
  return self == HOLE ? boxed_new(v, target, PROTO_BOOLEAN) : v;
}
static Value boolean_this(Value self) {
  const Value v = unboxed(self);
  if (is_bool(v)) return v;
  if (self == S->protos[PROTO_BOOLEAN]) return JS_FALSE;
  js_type_error("Not a boolean");
}
//: Boolean.prototype.toString(0) S
static Value boolean_to_string(Function* f, Value self, u32 argc, const Value* argv) { return string(js_string(boolean_this(self))); }
//: Boolean.prototype.valueOf(0) B
static Value boolean_value_of(Function* f, Value self, u32 argc, const Value* argv) { return boolean_this(self); }
