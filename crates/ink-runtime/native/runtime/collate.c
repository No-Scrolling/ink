// `localeCompare`, and what `modules/collation.js` needs of the host.

static Value compare_text(u32 collator, const Str* a, const Str* b) {
  const InkText x = { str_chars(a), a->cell.length, a->cell.flags & STR_WIDE }, y = { str_chars(b), b->cell.length, b->cell.flags & STR_WIDE };
  return integer(HOST(compare, collator, &x, &y));
}

static Value compare_for(const Str* a, const Str* b, const Value* argv) {
  const Value with[] = { string(a), string(b), argv[1], argv[2] };
  return locale_call(LOCALE_TEXT, 4, with);
}

//: String.prototype.localeCompare(1) I
static Value string_locale_compare(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* a = this_text(self);
  const Str* b = js_string(argv[0]);
  // `link.ts` adds `modules/collation.js` to programs which can give more than one argument.
  if (!is_undefined(argv[1]) || !is_undefined(argv[2])) return compare_for(a, b, argv); //? locale_set
  return compare_text(0, a, b);
}

//: __inkLocale(2) SN
static Value host_locale(Function* f, Value self, u32 argc, const Value* argv) {
  const InkBytes answer = HOST(locale, (u32)js_number(argv[0]), host_text(host_string(argv[1])));
  return answer.data ? string(str_utf8(answer.data, answer.length)) : JS_NULL;
}
//: __inkOrders(1) SN
static Value host_orders(Function* f, Value self, u32 argc, const Value* argv) {
  const InkBytes answer = HOST(orders, host_text(host_string(argv[0])));
  return answer.data ? string(str_utf8(answer.data, answer.length)) : JS_NULL;
}
//: __inkCollator(1) I
static Value host_collator(Function* f, Value self, u32 argc, const Value* argv) {
  return integer(HOST(collator, host_text(host_string(argv[0]))));
}
//: __inkCompare(3) I
static Value host_compare(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* a = js_string(argv[1]);
  return compare_text((u32)js_number(argv[0]), a, js_string(argv[2]));
}
