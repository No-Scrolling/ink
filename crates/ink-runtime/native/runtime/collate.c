// `localeCompare`, and what `modules/collator.js` needs of the host.

static Value compare_text(u32 collator, const Str* a, const Str* b) {
  const InkText x = { str_chars(a), a->cell.length, a->cell.flags & STR_WIDE }, y = { str_chars(b), b->cell.length, b->cell.flags & STR_WIDE };
  return integer(HOST(compare, collator, &x, &y));
}

//: String.prototype.localeCompare(1) I
static Value string_locale_compare(Function* f, Value self, u32 argc, const Value* argv) {
  const Str* a = this_text(self);
  const Str* b = js_string(argv[0]);
  if (is_undefined(argv[1]) && is_undefined(argv[2])) return compare_text(0, a, b);
  // `link.ts` adds the module that sets this to programs which can give more than one argument.
  const Value with[] = { string(a), string(b), argv[1], argv[2] };
  return js_call(js_get(S->global, A___inkCompareWith), UNDEFINED, 4, with);
}

//: __inkSetCompare(1) U
static Value host_set_compare(Function* f, Value self, u32 argc, const Value* argv) {
  js_define(S->global, A___inkCompareWith, argv[0], 0);
  return UNDEFINED;
}
//: __inkLocale(2) SN
static Value host_locale(Function* f, Value self, u32 argc, const Value* argv) {
  const InkBytes answer = HOST(locale, (u32)js_number(argv[0]), host_text(host_string(argv[1])));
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
