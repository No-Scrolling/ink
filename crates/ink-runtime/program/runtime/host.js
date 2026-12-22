// The host functions Ink's SDK calls, as in the QuickJS runtime.
const check = status => {
  if (status == 0) return;
  let message;
  Porffor.c`${message} = ink_error_text();`;
  if (status == 2) throw new TypeError(message);
  if (status == 3) throw new RangeError(message);
  throw new Error(message);
};

const string = (value, name) => {
  if (typeof value !== "string") throw new TypeError("Error converting from js '" + typeof value + "' into type 'string'");
  return value;
};

export const __inkPost = message => {
  string(message);
  let status = 0;
  Porffor.c`${status} = ink_post(porf_jv_ptr(${message}), porf_jv_type(${message}));`;
  check(status);
};

export const __inkPostBytes = (message, bytes) => {
  string(message);
  if (!(bytes instanceof Uint8Array)) throw new TypeError("Expected Uint8Array");
  let status = 0;
  const length = bytes.length;
  Porffor.c`${status} = ink_post_bytes(porf_jv_ptr(${message}), porf_jv_type(${message}), porf_jv_ptr(${bytes}), (u32)porf_jv_val(${length}));`;
  check(status);
};

// JSON.stringify escapes only unpaired surrogates, which the host cannot read.
const replaceLoneSurrogates = json => {
  let out = "", from = 0;
  for (let at = json.indexOf("\\ud"); at >= 0; at = json.indexOf("\\ud", at + 3)) {
    let slashes = 0;
    while (json[at - slashes - 1] === "\\") slashes++;
    // After an odd number, this backslash is itself escaped and the rest is text.
    if (slashes % 2 !== 0) continue;
    out += json.slice(from, at) + "\uFFFD";
    from = at + 6;
  }
  return out + json.slice(from);
};

export const __inkCommit = batch => {
  if (!Array.isArray(batch)) throw new TypeError("Expected an array of React operations");
  let operations = batch;
  const paths = [];
  for (let i = 0; i < batch.length; i++) {
    const operation = batch[i];
    if (operation?.op !== "canvaspath") continue;
    const points = operation.points;
    if (points === undefined || points === null) continue;
    if (!(points instanceof Float32Array)) throw new TypeError("CanvasPath points must be a Float32Array");
    if (points.buffer.detached) throw new TypeError("CanvasPath points buffer is detached");
    if (points.length % 2) throw new TypeError("CanvasPath points must be x, y pairs");
    if (operations === batch) operations = batch.slice();
    operations[i] = { ...operation, points: true };
    paths.push(points);
  }
  let json = JSON.stringify(operations);
  if (json.includes("\\ud")) json = replaceLoneSurrogates(json);
  let status = 0;
  for (const points of paths) {
    const length = points.length;
    Porffor.c`${status} = ink_path(porf_jv_ptr(${points}), (u32)porf_jv_val(${length}));`;
    check(status);
  }
  Porffor.c`${status} = ink_commit(porf_jv_ptr(${json}), porf_jv_type(${json}));`;
  check(status);
};

export const __inkSchedule = (id, delay) => {
  Porffor.c`ink_schedule(porf_jv_val(${id}), porf_jv_val(${delay}));`;
};

export const __inkCancelTimer = id => {
  Porffor.c`ink_cancel(porf_jv_val(${id}));`;
};

export const __inkNow = () => {
  let now = 0;
  Porffor.c`${now} = ink_now();`;
  return now;
};

export const __inkNextId = () => {
  let id = 0;
  let status = 0;
  Porffor.c`{ double next = 0; ${status} = ink_next_id(&next); ${id} = next; }`;
  check(status);
  return id;
};

export const __inkUrl = (operation, input, base) => {
  string(input);
  let href;
  if (base === undefined) Porffor.c`${href} = ink_url((u32)porf_jv_val(${operation}), porf_jv_ptr(${input}), porf_jv_type(${input}), 0, 0);`;
  else {
    string(base);
    Porffor.c`${href} = ink_url((u32)porf_jv_val(${operation}), porf_jv_ptr(${input}), porf_jv_type(${input}), porf_jv_ptr(${base}), porf_jv_type(${base}));`;
  }
  return href;
};

export const __inkIsProxy = value => Porffor.type(value) === Porffor.TYPES.proxy;

const isArray = value => !__inkIsProxy(value) && Array.isArray(value);

// Whether the elements are all stored in the array itself, so none is a hole or an accessor.
const packed = (array, from, count) => {
  let result = 0;
  Porffor.c`${result} = ink_packed(porf_jv_ptr(${array}), (u32)porf_jv_val(${from}), (u32)porf_jv_val(${count}));`;
  return result === 1;
};

const hasData = (array, index) => {
  const descriptor = Object.getOwnPropertyDescriptor(array, index);
  return descriptor !== undefined && Object.hasOwn(descriptor, "value");
};

export const __inkIsDenseArray = value => {
  if (!isArray(value)) return false;
  const length = value.length;
  if (packed(value, 0, length)) return true;
  for (let i = 0; i < length; i++) if (!hasData(value, i)) return false;
  return true;
};

export const __inkSameArrayRange = (before, earlier, after, later, count) => {
  earlier >>>= 0;
  later >>>= 0;
  count >>>= 0;
  if (earlier + count > 4294967295 || later + count > 4294967295 || !isArray(before) || !isArray(after)) return false;
  const quick = packed(before, earlier, count) && packed(after, later, count);
  for (let i = 0; i < count; i++) {
    const a = earlier + i, b = later + i;
    if (!quick && (!hasData(before, a) || !hasData(after, b))) return false;
    if (!Object.is(before[a], after[b])) return false;
  }
  return true;
};

export const __inkEncodeUtf8 = source => {
  const text = String(source);
  let length = 0;
  Porffor.c`${length} = ink_utf8_length(porf_jv_ptr(${text}), porf_jv_type(${text}));`;
  const bytes = new Uint8Array(length);
  Porffor.c`ink_utf8_write(porf_jv_ptr(${text}), porf_jv_type(${text}), porf_jv_ptr(${bytes}));`;
  return bytes;
};

export const __inkDecodeUtf8 = (input, fatal, stream) => {
  const length = input.length;
  let text;
  let consumed = 0;
  const strict = fatal ? 1 : 0;
  const partial = stream ? 1 : 0;
  Porffor.c`{ u32 used = 0; ${text} = ink_utf8_decode(porf_jv_ptr(${input}), (u32)porf_jv_val(${length}), (int)porf_jv_val(${strict}), (int)porf_jv_val(${partial}), &used); ${consumed} = used; }`;
  if (text === undefined) throw new TypeError("Invalid UTF-8 data");
  return [text, consumed];
};
