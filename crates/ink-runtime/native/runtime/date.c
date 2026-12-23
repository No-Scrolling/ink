// Date. A time is milliseconds since 1970 in UTC, or NaN. Local time follows the C library's zone rules.
#include <time.h>

typedef struct Date { Obj obj; double time; } Date;
enum { D_YEAR, D_MONTH, D_DATE, D_HOURS, D_MINUTES, D_SECONDS, D_MS, D_WEEKDAY, D_PARTS };
enum { DATE_FULL, DATE_DAY, DATE_TIME, DATE_UTC, DATE_ISO, DATE_LOCALE, DATE_LOCALE_DAY, DATE_LOCALE_TIME };

#define DAY_MS 86400000.0

// The days from 1970 to the first of a month, counting from a March so that leap days come last.
static double date_days(double year, int month) {
  const i64 y = (i64)year - (month < 2), era = (y >= 0 ? y : y - 399) / 400;
  const i64 of_era = y - era * 400, of_year = (153 * (month < 2 ? month + 10 : month - 2) + 2) / 5;
  return (double)(era * 146097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719468);
}

static void date_split(double time, double* parts) {
  const double days = floor(time / DAY_MS);
  u32 ms = time - days * DAY_MS;
  parts[D_MS] = ms % 1000; ms /= 1000;
  parts[D_SECONDS] = ms % 60; ms /= 60;
  parts[D_MINUTES] = ms % 60;
  parts[D_HOURS] = ms / 60;
  const i64 z = (i64)days + 719468, era = (z >= 0 ? z : z - 146096) / 146097;
  const u32 of_era = z - era * 146097, year = (of_era - of_era / 1460 + of_era / 36524 - of_era / 146096) / 365;
  const u32 of_year = of_era - (365 * year + year / 4 - year / 100), march = (5 * of_year + 2) / 153;
  parts[D_DATE] = of_year - (153 * march + 2) / 5 + 1;
  parts[D_MONTH] = march < 10 ? march + 2 : march - 10;
  parts[D_YEAR] = (double)(year + era * 400 + (march >= 10));
  parts[D_WEEKDAY] = ((i64)days % 7 + 11) % 7;
}

// MakeDate: the time of parts which may be out of their ranges.
static double date_join(const double* parts) {
  double whole[D_MS + 1];
  for (int i = 0; i <= D_MS; i++) {
    if (!isfinite(parts[i])) return NAN;
    whole[i] = trunc(parts[i]);
  }
  const double year = whole[D_YEAR] + floor(whole[D_MONTH] / 12);
  if (fabs(year) > 1e7) return NAN;
  double month = fmod(whole[D_MONTH], 12);
  if (month < 0) month += 12;
  const double day = date_days(year, month) + whole[D_DATE] - 1;
  return day * DAY_MS + (whole[D_HOURS] * 3600000.0 + whole[D_MINUTES] * 60000.0 + whole[D_SECONDS] * 1000.0 + whole[D_MS]);
}

static double date_clip(double time) { return fabs(time) <= 8.64e15 ? trunc(time) + 0.0 : NAN; }

// How far local time is ahead of UTC at a moment, in whole minutes.
static double date_offset(double time) {
  const time_t seconds = floor(time / 1000);
  struct tm local;
  return localtime_r(&seconds, &local) ? (local.tm_gmtoff / 60) * 60000.0 : 0;
}

// The moment at which clocks show this. One which they show twice means the first time, and one which
// they skip is read with the offset from before the change.
static double date_to_utc(double local) {
  if (!(fabs(local) <= 8.65e15)) return NAN;
  const double before = date_offset(local - DAY_MS), after = date_offset(local + DAY_MS);
  if (before == after || date_offset(local - before) == before || date_offset(local - after) != after) return local - before;
  return local - after;
}

static double date_now_ms(void) {
  struct timespec t;
  clock_gettime(CLOCK_REALTIME, &t);
  return t.tv_sec * 1000.0 + t.tv_nsec / 1000000;
}

// Parsing

typedef struct DateText { const char* at; double parts[D_MS + 1]; i32 offset; bool local; } DateText;

// Reads between `least` and `most` digits, or nothing.
static bool date_digits(DateText* t, int least, int most, double* value) {
  int count = 0;
  double found = 0;
  while (count < most && (u32)(t->at[count] - '0') < 10) found = found * 10 + t->at[count++] - '0';
  if (count < least) return false;
  t->at += count;
  *value = found;
  return true;
}

static bool date_skip(DateText* t, char c) { return *t->at == c ? (t->at++, true) : false; }

// `hh:mm`, with seconds and a fraction of one if they follow. The ISO form has two digits each.
static bool date_clock(DateText* t, int least) {
  if (!date_digits(t, least, 2, &t->parts[D_HOURS]) || !date_skip(t, ':') || !date_digits(t, least, 2, &t->parts[D_MINUTES])) return false;
  if (!date_skip(t, ':')) return true;
  if (!date_digits(t, least, 2, &t->parts[D_SECONDS])) return false;
  if ((*t->at != '.' && *t->at != ',') || (u32)(t->at[1] - '0') > 9) return true;
  t->at++;
  for (double unit = 100; (u32)(*t->at - '0') < 10; t->at++, unit /= 10) t->parts[D_MS] += floor((*t->at - '0') * unit);
  return true;
}

// `+hh`, `+hhmm` or `+hh:mm`. The loose form also has `+h`.
static bool date_zone(DateText* t, int least) {
  const char* start = t->at;
  const int sign = *t->at++ == '-' ? -1 : 1;
  double hours, minutes = 0;
  const char* digits = t->at;
  if (date_digits(t, least, 4, &hours)) {
    const int count = t->at - digits;
    bool fine = count != 3;
    if (count == 4) { minutes = fmod(hours, 100); hours = floor(hours / 100); }
    else if (date_skip(t, ':')) fine = date_digits(t, 2, 2, &minutes);
    if (fine && hours < 24 && minutes < 60) {
      t->offset = sign * (hours * 60 + minutes);
      t->local = false;
      return true;
    }
  }
  t->at = start;
  return false;
}

static bool date_parse_iso(DateText* t) {
  const char sign = *t->at;
  if (sign == '+' || sign == '-') {
    t->at++;
    if (!date_digits(t, 6, 6, &t->parts[D_YEAR]) || (sign == '-' && !t->parts[D_YEAR])) return false;
    if (sign == '-') t->parts[D_YEAR] = -t->parts[D_YEAR];
  } else if (!date_digits(t, 4, 4, &t->parts[D_YEAR])) return false;
  t->local = false;
  if (date_skip(t, '-')) {
    if (!date_digits(t, 2, 2, &t->parts[D_MONTH])) return false;
    if (date_skip(t, '-') && !date_digits(t, 2, 2, &t->parts[D_DATE])) return false;
  }
  if (date_skip(t, 'T')) {
    t->local = true;
    if (!date_clock(t, 2)) return false;
  }
  if (date_skip(t, 'Z')) t->local = false;
  else if ((*t->at == '+' || *t->at == '-') && !date_zone(t, 2)) return false;
  return !*t->at;
}

static bool date_word(DateText* t, const char* word) {
  size_t i = 0;
  for (; word[i]; i++) if ((t->at[i] | 32) != (word[i] | 32)) return false;
  t->at += i;
  return true;
}

// The loose form, of words and numbers in most orders.
static bool date_parse_loose(DateText* t) {
  static const char months[] = "janfebmaraprmayjunjulaugsepoctnovdec";
  static const struct { char name[5]; short offset; } zones[] = {
    { "gmt", 0 }, { "utc", 0 }, { "ut", 0 }, { "z", 0 }, { "edt", -240 }, { "est", -300 }, { "cdt", -300 }, { "cst", -360 }, { "mdt", -360 }, { "mst", -420 },
    { "pdt", -420 }, { "pst", -480 }, { "west", 60 }, { "wet", 0 }, { "cest", 120 }, { "cet", 60 }, { "eest", 180 }, { "eet", 120 },
  };
  bool has_year = false, has_month = false, has_time = false;
  int count = 0;
  double numbers[3];
  t->parts[D_YEAR] = 2001;
  t->local = true;
  for (;;) {
    while (*t->at == ' ' || (u32)(*t->at - 9) < 5) t->at++;
    const char c = *t->at, *start = t->at;
    if (!c) break;
    double value;
    int month = 12;
    if (c == '+' || c == '-') {
      if (!has_time || !date_zone(t, 1)) {
        t->at++;
        if (date_digits(t, 1, 9, &value)) {
          if (c == '-' && !value) return false;
          t->parts[D_YEAR] = c == '-' ? -value : value;
          has_year = true;
        }
      }
    } else if (date_digits(t, 1, 9, &value)) {
      if (*t->at == ':') {
        t->at = start;
        if (!date_clock(t, 1)) return false;
        has_time = true;
      } else if (t->at - start > 2) { t->parts[D_YEAR] = value; has_year = true; }
      else if (value < 1 || value > 31) { t->parts[D_YEAR] = value + (value < 100) * 1900 + (value < 50) * 100; has_year = true; }
      else {
        if (count == 3) return false;
        numbers[count++] = value;
      }
    } else {
      for (month = 0; month < 12; month++) {
        int i = 0;
        while (i < 3 && (t->at[i] | 32) == months[month * 3 + i]) i++;
        if (i == 3) break;
      }
      if (month < 12) {
        t->parts[D_MONTH] = month + 1;
        has_month = true;
        while (*t->at && !strchr("0123456789 -/(", *t->at)) t->at++;
      } else if (has_time && date_word(t, "pm")) {
        if (t->parts[D_HOURS] > 12) return false;
        if (t->parts[D_HOURS] < 12) t->parts[D_HOURS] += 12;
        continue;
      } else if (has_time && date_word(t, "am")) {
        if (t->parts[D_HOURS] > 12) return false;
        if (t->parts[D_HOURS] == 12) t->parts[D_HOURS] = 0;
        continue;
      } else {
        u32 zone = 0;
        while (zone < sizeof zones / sizeof *zones && !date_word(t, zones[zone].name)) zone++;
        if (zone < sizeof zones / sizeof *zones) { t->offset = zones[zone].offset; t->local = false; continue; }
        if (c == '(') {
          int level = 0;
          do {
            level += *t->at == '(' ? 1 : *t->at == ')' ? -1 : 0;
            t->at++;
          } while (level && *t->at);
          if (level) return false;
        } else {
          // Words before the date, such as the day of the week.
          if (c == ')' || has_year || has_month || has_time || count) return false;
          do t->at++; while (*t->at && !strchr(" -/(", *t->at));
        }
      }
    }
    while (*t->at && strchr("-/.,", *t->at)) t->at++;
  }
  if (count + has_year + has_month > 3 || (!count && !has_year)) return false;
  if (count == 1) t->parts[has_month ? D_DATE : D_MONTH] = numbers[0];
  else if (count) {
    const bool named = has_month && !has_year;
    if (count == 3 || named) {
      const double year = numbers[count - 1];
      t->parts[D_YEAR] = year + (year < 100) * 1900 + (year < 50) * 100;
    }
    if (named) t->parts[D_DATE] = numbers[0];
    else { t->parts[D_MONTH] = numbers[0]; t->parts[D_DATE] = numbers[1]; }
  }
  return true;
}

static double date_parse(const Str* s) {
  char text[128];
  if (s->cell.length >= sizeof text) return NAN;
  for (u32 i = 0; i < s->cell.length; i++) {
    const u32 c = str_at(s, i);
    text[i] = c == 0x2212 ? '-' : c && c < 128 ? c : '?';
  }
  text[s->cell.length] = 0;
  for (int loose = 0; loose < 2; loose++) {
    DateText t = { .at = text, .parts = { 0, 1, 1 } };
    if (!(loose ? date_parse_loose(&t) : date_parse_iso(&t))) continue;
    const double* p = t.parts;
    if (p[D_MONTH] < 1 || p[D_MONTH] > 12 || p[D_DATE] < 1 || p[D_DATE] > 31 || p[D_MINUTES] > 59 || p[D_SECONDS] > 59
      || p[D_HOURS] > 24 || (p[D_HOURS] == 24 && (p[D_MINUTES] || p[D_SECONDS] || p[D_MS]))) return NAN;
    t.parts[D_MONTH]--;
    const double time = date_join(t.parts);
    return date_clip(t.local ? date_to_utc(time) : time - t.offset * 60000.0);
  }
  return NAN;
}

// Formatting

static Value date_format(double time, u32 form) {
  if (isnan(time)) return string(str_latin("Invalid Date", 12));
  const bool utc = form == DATE_UTC || form == DATE_ISO;
  const double offset = utc ? 0 : date_offset(time);
  double p[D_PARTS];
  date_split(time + offset, p);
  static const char days[] = "SunMonTueWedThuFriSat", months[] = "JanFebMarAprMayJunJulAugSepOctNovDec";
  const char *day = days + (int)p[D_WEEKDAY] * 3, *month = months + (int)p[D_MONTH] * 3;
  const int year = p[D_YEAR], date = p[D_DATE], hours = p[D_HOURS], minutes = p[D_MINUTES], seconds = p[D_SECONDS], width = year < 0 ? 5 : 4;
  const int zone = fabs(offset) / 60000;
  char text[96];
  int length = 0;
  #define DATE_PRINT(...) length += snprintf(text + length, sizeof text - length, __VA_ARGS__)
  if (form == DATE_ISO) {
    DATE_PRINT(year >= 0 && year <= 9999 ? "%04d" : "%+07d", year);
    DATE_PRINT("-%02d-%02dT%02d:%02d:%02d.%03dZ", (int)p[D_MONTH] + 1, date, hours, minutes, seconds, (int)p[D_MS]);
  } else if (form >= DATE_LOCALE) {
    if (form != DATE_LOCALE_TIME) DATE_PRINT("%02d/%02d/%0*d", (int)p[D_MONTH] + 1, date, width, year);
    if (form == DATE_LOCALE) DATE_PRINT(", ");
    if (form != DATE_LOCALE_DAY) DATE_PRINT("%02d:%02d:%02d %cM", (hours + 11) % 12 + 1, minutes, seconds, hours < 12 ? 'A' : 'P');
  } else {
    if (form == DATE_UTC) DATE_PRINT("%.3s, %02d %.3s %0*d ", day, date, month, width, year);
    else if (form != DATE_TIME) DATE_PRINT("%.3s %.3s %02d %0*d", day, month, date, width, year);
    if (form == DATE_FULL) DATE_PRINT(" ");
    if (form != DATE_DAY) DATE_PRINT("%02d:%02d:%02d GMT", hours, minutes, seconds);
    if (form == DATE_FULL || form == DATE_TIME) DATE_PRINT("%c%02d%02d", offset < 0 ? '-' : '+', zone / 60, zone % 60);
  }
  #undef DATE_PRINT
  return string(str_latin(text, length));
}

// The object

static Date* date_this(Value self) {
  if (!is_kind(self, K_DATE)) js_type_error("this is not a Date object");
  return (Date*)OBJ(self);
}

//: new Date(7) DATE S
static Value date_construct(Function* f, Value self, u32 argc, const Value* argv) {
  const Value target = js_take_new_target();
  if (self != HOLE) return date_format(date_now_ms(), DATE_FULL);
  double time;
  if (!argc) time = date_now_ms();
  else if (argc == 1) {
    if (is_kind(argv[0], K_DATE)) time = ((Date*)OBJ(argv[0]))->time;
    else {
      const Value v = js_primitive(argv[0], 0);
      time = is_string(v) ? date_parse(STR(v)) : date_clip(js_number(v));
    }
  } else {
    double parts[D_MS + 1] = { 0, 0, 1 };
    for (u32 i = 0; i < argc && i <= D_MS; i++) parts[i] = js_number(argv[i]);
    if (trunc(parts[D_YEAR]) >= 0 && trunc(parts[D_YEAR]) <= 99) parts[D_YEAR] = 1900 + trunc(parts[D_YEAR]);
    time = date_clip(date_to_utc(date_join(parts)));
  }
  Obj* o = object_alloc(sizeof(Date), K_DATE, PROTO_DATE);
  o->shape = shape_for(target, PROTO_DATE);
  ((Date*)o)->time = time;
  return object(o);
}

//: Date.UTC(7) D
static Value date_utc(Function* f, Value self, u32 argc, const Value* argv) {
  double parts[D_MS + 1] = { NAN, 0, 1 };
  for (u32 i = 0; i < argc && i <= D_MS; i++) parts[i] = js_number(argv[i]);
  if (trunc(parts[D_YEAR]) >= 0 && trunc(parts[D_YEAR]) <= 99) parts[D_YEAR] = 1900 + trunc(parts[D_YEAR]);
  return number(date_clip(date_join(parts)));
}
//: Date.parse(1) D
static Value date_parse_string(Function* f, Value self, u32 argc, const Value* argv) { return number(date_parse(js_string(argv[0]))); }
//: Date.now(0) D
static Value date_now(Function* f, Value self, u32 argc, const Value* argv) { return number(date_now_ms()); }

// Getters

static Value date_get(Value self, u32 part, bool local) {
  const double time = date_this(self)->time;
  if (isnan(time)) return number(NAN);
  double parts[D_PARTS];
  date_split(local ? time + date_offset(time) : time, parts);
  return number(parts[part]);
}
//: Date.prototype.getFullYear(0) D
static Value date_get_year(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_YEAR, true); }
//: Date.prototype.getMonth(0) D
static Value date_get_month(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_MONTH, true); }
//: Date.prototype.getDate(0) D
static Value date_get_date(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_DATE, true); }
//: Date.prototype.getDay(0) D
static Value date_get_day(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_WEEKDAY, true); }
//: Date.prototype.getHours(0) D
static Value date_get_hours(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_HOURS, true); }
//: Date.prototype.getMinutes(0) D
static Value date_get_minutes(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_MINUTES, true); }
//: Date.prototype.getSeconds(0) D
static Value date_get_seconds(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_SECONDS, true); }
//: Date.prototype.getMilliseconds(0) D
static Value date_get_ms(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_MS, true); }
//: Date.prototype.getUTCFullYear(0) D
static Value date_get_utc_year(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_YEAR, false); }
//: Date.prototype.getUTCMonth(0) D
static Value date_get_utc_month(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_MONTH, false); }
//: Date.prototype.getUTCDate(0) D
static Value date_get_utc_date(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_DATE, false); }
//: Date.prototype.getUTCDay(0) D
static Value date_get_utc_day(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_WEEKDAY, false); }
//: Date.prototype.getUTCHours(0) D
static Value date_get_utc_hours(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_HOURS, false); }
//: Date.prototype.getUTCMinutes(0) D
static Value date_get_utc_minutes(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_MINUTES, false); }
//: Date.prototype.getUTCSeconds(0) D
static Value date_get_utc_seconds(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_SECONDS, false); }
//: Date.prototype.getUTCMilliseconds(0) D
static Value date_get_utc_ms(Function* f, Value self, u32 argc, const Value* argv) { return date_get(self, D_MS, false); }
//: Date.prototype.getYear(0) D
static Value date_get_short_year(Function* f, Value self, u32 argc, const Value* argv) { return number(to_double(date_get(self, D_YEAR, true)) - 1900); }

//: Date.prototype.getTime(0) D
static Value date_get_time(Function* f, Value self, u32 argc, const Value* argv) { return number(date_this(self)->time); }
//: Date.prototype.valueOf(0) D
static Value date_value_of(Function* f, Value self, u32 argc, const Value* argv) { return number(date_this(self)->time); }

//: Date.prototype.getTimezoneOffset(0) D
static Value date_timezone(Function* f, Value self, u32 argc, const Value* argv) {
  const double time = date_this(self)->time;
  return number(isnan(time) ? NAN : -date_offset(time) / 60000);
}

// Setters

// Replaces up to `most` parts from `first` with the arguments.
static Value date_set(Value self, u32 argc, const Value* argv, u32 first, u32 most, bool local) {
  Date* date = date_this(self);
  double time = date->time, parts[D_PARTS], values[4];
  const u32 count = argc > most ? most : argc ? argc : 1;
  for (u32 i = 0; i < count; i++) values[i] = js_number(argv[i]);
  if (isnan(time)) {
    // Only a new year can bring an invalid date back.
    if (first != D_YEAR) return number(NAN);
    time = 0;
  } else if (local) time += date_offset(time);
  date_split(time, parts);
  memcpy(parts + first, values, count * sizeof *values);
  time = date_join(parts);
  return number(date->time = date_clip(local ? date_to_utc(time) : time));
}
//: Date.prototype.setFullYear(3) D
static Value date_set_year(Function* f, Value self, u32 argc, const Value* argv) { return date_set(self, argc, argv, D_YEAR, 3, true); }
//: Date.prototype.setMonth(2) D
static Value date_set_month(Function* f, Value self, u32 argc, const Value* argv) { return date_set(self, argc, argv, D_MONTH, 2, true); }
//: Date.prototype.setDate(1) D
static Value date_set_date(Function* f, Value self, u32 argc, const Value* argv) { return date_set(self, argc, argv, D_DATE, 1, true); }
//: Date.prototype.setHours(4) D
static Value date_set_hours(Function* f, Value self, u32 argc, const Value* argv) { return date_set(self, argc, argv, D_HOURS, 4, true); }
//: Date.prototype.setMinutes(3) D
static Value date_set_minutes(Function* f, Value self, u32 argc, const Value* argv) { return date_set(self, argc, argv, D_MINUTES, 3, true); }
//: Date.prototype.setSeconds(2) D
static Value date_set_seconds(Function* f, Value self, u32 argc, const Value* argv) { return date_set(self, argc, argv, D_SECONDS, 2, true); }
//: Date.prototype.setMilliseconds(1) D
static Value date_set_ms(Function* f, Value self, u32 argc, const Value* argv) { return date_set(self, argc, argv, D_MS, 1, true); }
//: Date.prototype.setUTCFullYear(3) D
static Value date_set_utc_year(Function* f, Value self, u32 argc, const Value* argv) { return date_set(self, argc, argv, D_YEAR, 3, false); }
//: Date.prototype.setUTCMonth(2) D
static Value date_set_utc_month(Function* f, Value self, u32 argc, const Value* argv) { return date_set(self, argc, argv, D_MONTH, 2, false); }
//: Date.prototype.setUTCDate(1) D
static Value date_set_utc_date(Function* f, Value self, u32 argc, const Value* argv) { return date_set(self, argc, argv, D_DATE, 1, false); }
//: Date.prototype.setUTCHours(4) D
static Value date_set_utc_hours(Function* f, Value self, u32 argc, const Value* argv) { return date_set(self, argc, argv, D_HOURS, 4, false); }
//: Date.prototype.setUTCMinutes(3) D
static Value date_set_utc_minutes(Function* f, Value self, u32 argc, const Value* argv) { return date_set(self, argc, argv, D_MINUTES, 3, false); }
//: Date.prototype.setUTCSeconds(2) D
static Value date_set_utc_seconds(Function* f, Value self, u32 argc, const Value* argv) { return date_set(self, argc, argv, D_SECONDS, 2, false); }
//: Date.prototype.setUTCMilliseconds(1) D
static Value date_set_utc_ms(Function* f, Value self, u32 argc, const Value* argv) { return date_set(self, argc, argv, D_MS, 1, false); }

//: Date.prototype.setYear(1) D
static Value date_set_short_year(Function* f, Value self, u32 argc, const Value* argv) {
  date_this(self);
  double year = js_number(argv[0]);
  if (trunc(year) >= 0 && trunc(year) <= 99) year = 1900 + trunc(year);
  const Value full = number(year);
  return date_set(self, 1, &full, D_YEAR, 1, true);
}

//: Date.prototype.setTime(1) D
static Value date_set_time(Function* f, Value self, u32 argc, const Value* argv) {
  Date* date = date_this(self);
  return number(date->time = date_clip(js_number(argv[0])));
}

// Text

//: Date.prototype.toString(0) S
static Value date_to_string(Function* f, Value self, u32 argc, const Value* argv) { return date_format(date_this(self)->time, DATE_FULL); }
//: Date.prototype.toDateString(0) S
static Value date_to_day(Function* f, Value self, u32 argc, const Value* argv) { return date_format(date_this(self)->time, DATE_DAY); }
//: Date.prototype.toTimeString(0) S
static Value date_to_time(Function* f, Value self, u32 argc, const Value* argv) { return date_format(date_this(self)->time, DATE_TIME); }
//: Date.prototype.toUTCString(0) S
//: Date.prototype.toGMTString(0) S
static Value date_to_utc_string(Function* f, Value self, u32 argc, const Value* argv) { return date_format(date_this(self)->time, DATE_UTC); }
//: Date.prototype.toLocaleString(0) S
static Value date_to_locale(Function* f, Value self, u32 argc, const Value* argv) { return date_format(date_this(self)->time, DATE_LOCALE); }
//: Date.prototype.toLocaleDateString(0) S
static Value date_to_locale_day(Function* f, Value self, u32 argc, const Value* argv) { return date_format(date_this(self)->time, DATE_LOCALE_DAY); }
//: Date.prototype.toLocaleTimeString(0) S
static Value date_to_locale_time(Function* f, Value self, u32 argc, const Value* argv) { return date_format(date_this(self)->time, DATE_LOCALE_TIME); }

//: Date.prototype.toISOString(0) S
static Value date_to_iso(Function* f, Value self, u32 argc, const Value* argv) {
  const double time = date_this(self)->time;
  if (isnan(time)) js_error(PROTO_RANGE_ERROR, "Invalid time value");
  return date_format(time, DATE_ISO);
}

//: Date.prototype.toJSON(1) *
static Value date_to_json(Function* f, Value self, u32 argc, const Value* argv) {
  const Value o = js_object_of(self);
  const Value time = js_primitive(o, 1);
  if (is_number(time) && !isfinite(to_double(time))) return JS_NULL;
  const Value method = js_get(o, A_toISOString);
  if (!is_callable(method)) js_type_error("toISOString is not a function");
  return js_call0(method, o);
}

//: Date.prototype[Symbol.toPrimitive](1) *
static Value date_to_primitive(Function* f, Value self, u32 argc, const Value* argv) {
  if (!is_object(self)) js_type_error("Date.prototype[Symbol.toPrimitive] called on a non-object");
  const Str* hint = is_string(argv[0]) ? STR(argv[0]) : NULL;
  const bool as_number = hint && str_equal(hint, STR(TEXT(number)));
  if (!hint || !(as_number || str_equal(hint, STR(TEXT(string))) || str_equal(hint, STR(TEXT(default))))) js_type_error("Invalid hint");
  for (int i = 0; i < 2; i++) {
    const Value method = js_get(self, as_number == (i == 0) ? A_valueOf : A_toString);
    if (!is_callable(method)) continue;
    const Value result = js_call0(method, self);
    if (!is_object(result)) return result;
  }
  js_type_error("Cannot convert object to primitive value");
}
