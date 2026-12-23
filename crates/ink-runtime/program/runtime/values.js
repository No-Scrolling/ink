// Values cross to and from the host in the binary form `README.md` describes. Writing one keeps what
// `JSON.stringify` would, and reading one gives what `JSON.parse` would.
const END = 0, NULL = 1, FALSE = 2, TRUE = 3, UNSIGNED = 4, NEGATIVE = 5, FLOAT = 6, STRING = 7, ARRAY = 8, OBJECT = 9;
const MAX_DEPTH = 512;

const byte = value => {
  Porffor.c`ink_out_byte((u8)porf_jv_val(${value}));`;
};

const number = value => {
  Porffor.c`ink_out_number(porf_jv_val(${value}));`;
};

const string = value => {
  Porffor.c`ink_out_string(porf_jv_ptr(${value}), porf_jv_type(${value}));`;
};

const key = name => {
  Porffor.c`ink_out_key(porf_jv_ptr(${name}), porf_jv_type(${name}));`;
};

const omitted = value => value === undefined || typeof value === "function" || typeof value === "symbol";

// What stands for a value under `name`: its `toJSON` result, and a boxed primitive's primitive.
const convert = (value, name) => {
  if (value === null || typeof value !== "object" && typeof value !== "function" && typeof value !== "bigint") return value;
  const toJSON = value.toJSON;
  if (typeof toJSON === "function") value = toJSON.call(value, String(name));
  const type = Porffor.type(value);
  if (type === Porffor.TYPES.numberobject) return Number(value);
  if (type === Porffor.TYPES.stringobject) return String(value);
  if (type === Porffor.TYPES.booleanobject) return Boolean.prototype.valueOf.call(value);
  return value;
};

const put = (value, ancestors) => {
  if (typeof value === "string") return string(value);
  if (typeof value === "number") return number(value);
  if (typeof value === "boolean") return byte(value ? TRUE : FALSE);
  if (typeof value === "bigint") throw new TypeError("Cannot serialize BigInts");
  if (value === null || omitted(value)) return byte(NULL);
  if (ancestors.includes(value)) throw new TypeError("Converting circular structure to JSON");
  if (ancestors.length >= MAX_DEPTH) throw new RangeError("value is nested too deeply");
  ancestors.push(value);
  if (Array.isArray(value)) {
    byte(ARRAY);
    const length = value.length;
    for (let i = 0; i < length; i++) put(convert(value[i], i), ancestors);
  } else {
    byte(OBJECT);
    const names = Object.keys(value);
    for (let i = 0; i < names.length; i++) {
      const name = names[i];
      const item = convert(value[name], name);
      if (omitted(item)) continue;
      key(name);
      put(item, ancestors);
    }
  }
  byte(END);
  ancestors.pop();
};

export const discard = mark => {
  Porffor.c`ink_out_length = (size_t)porf_jv_val(${mark});`;
};

// Appends a value to the outgoing buffer and returns where it starts, for the host call to send it
// from and `discard` to drop it. A message written while this one is, as from a getter, follows it.
export const write = value => {
  const top = convert(value, "");
  if (omitted(top)) throw new TypeError("the value has no JSON form");
  let mark = 0;
  Porffor.c`${mark} = (f64)ink_out_length;`;
  try {
    put(top, []);
  } catch (error) {
    discard(mark);
    throw error;
  }
  return mark;
};

const next = () => {
  let value = 0;
  Porffor.c`${value} = ink_in_byte();`;
  return value;
};

const varint = () => {
  let value = 0;
  Porffor.c`${value} = ink_in_varint();`;
  return value;
};

const text = length => {
  let value;
  Porffor.c`${value} = ink_in_text((size_t)porf_jv_val(${length}));`;
  return value;
};

const take = tag => {
  if (tag === STRING) return text(varint());
  if (tag === UNSIGNED) return varint();
  if (tag === OBJECT) {
    const object = {};
    for (let length = varint(); length !== 0; length = varint()) {
      const name = text(length - 1);
      const item = take(next());
      if (name === "__proto__") Object.defineProperty(object, name, { value: item, writable: true, enumerable: true, configurable: true });
      else object[name] = item;
    }
    return object;
  }
  if (tag === ARRAY) {
    const array = [];
    for (let item = next(); item !== END; item = next()) array.push(take(item));
    return array;
  }
  if (tag === TRUE) return true;
  if (tag === FALSE) return false;
  if (tag === NEGATIVE) return -varint() - 1;
  if (tag === FLOAT) {
    let value = 0;
    Porffor.c`${value} = ink_in_float();`;
    return value;
  }
  return null;
};

// The message being delivered.
export const read = () => take(next());
