(() => {
  const timers = new Map();
  const uncurry = fn => Function.prototype.call.bind(fn);
  const get = uncurry(Map.prototype.get), set = uncurry(Map.prototype.set);
  const remove = uncurry(Map.prototype.delete), has = uncurry(Map.prototype.has);
  const number = Number, min = Math.min, max = Math.max, apply = Reflect.apply;
  const scheduleNative = __inkSchedule, cancelNative = __inkCancelTimer;
  let nextTimer = 1;

  function schedule(callback, delay, repeat, args) {
    if (typeof callback !== "function") throw new TypeError("Expected a timer callback");
    const milliseconds = max(0, min(number(delay) || 0, 2147483647));
    const id = nextTimer++;
    if (nextTimer > 4294967295) nextTimer = 1;
    set(timers, id, { callback, milliseconds, repeat, args });
    scheduleNative(id, milliseconds);
    return id;
  }

  globalThis.setTimeout = (callback, delay = 0, ...args) => schedule(callback, delay, false, args);
  globalThis.setInterval = (callback, delay = 0, ...args) => schedule(callback, delay, true, args);
  globalThis.clearTimeout = globalThis.clearInterval = id => {
    id = number(id);
    if (remove(timers, id)) cancelNative(id);
  };
  globalThis.__inkFireTimer = id => {
    const timer = get(timers, id);
    if (!timer) return;
    if (!timer.repeat) remove(timers, id);
    try {
      apply(timer.callback, timer, timer.args);
    } finally {
      if (timer.repeat && has(timers, id)) scheduleNative(id, max(1, timer.milliseconds));
    }
  };
  globalThis.queueMicrotask = callback => {
    if (typeof callback !== "function") throw new TypeError("Expected a microtask callback");
    Promise.resolve().then(callback);
  };
  globalThis.performance = { now: __inkNow, timeOrigin: Date.now() };

  const { getOwnPropertyDescriptor, getPrototypeOf, keys } = Object, { isArray } = Array, isView = ArrayBuffer.isView;
  const getter = (type, name) => uncurry(getOwnPropertyDescriptor(type.prototype, name).get);
  const mapSize = getter(Map, "size"), setSize = getter(Set, "size"), timeOf = uncurry(Date.prototype.getTime);
  const eachOfMap = uncurry(Map.prototype.forEach), eachOfSet = uncurry(Set.prototype.forEach), iso = uncurry(Date.prototype.toISOString);
  const works = (read, value) => { try { read(value); return true; } catch { return false; } };
  const DEEPEST = 5, MOST = 1000, WIDEST = 72;

  // What `console` writes of a value, and what is said of one that nothing caught. Compiled apps have a smaller
  // form of the same in `native/runtime/show.c`.
  function show(value, around, state) {
    if (typeof value === "string") return around.length ? JSON.stringify(value) : value;
    if (typeof value === "bigint") return `${value}n`;
    if (Object.is(value, -0)) return "-0";
    if (typeof value === "function") {
      const name = getOwnPropertyDescriptor(value, "name")?.value;
      return typeof name === "string" && name ? `[Function ${name}]` : "[Function]";
    }
    if (typeof value !== "object" || value === null) return String(value);
    if (value instanceof RegExp) return String(value);
    if (works(timeOf, value)) return timeOf(value) === timeOf(value) ? iso(value) : "Invalid Date";
    if (value instanceof String || value instanceof Number || value instanceof Boolean) return show(value.valueOf(), around, state);
    if (around.includes(value)) return "[Circular]";
    if (around.length >= DEEPEST) return isArray(value) ? "[Array]" : "[Object]";
    const inside = [...around, value], isError = value instanceof Error;
    // Whether there is room for another item. The last one says that there is not.
    const add = (items, item) => {
      if (state.left < 0) return false;
      items.push(state.left-- ? item() : "...");
      return state.left >= 0;
    };
    const members = (own, items = []) => {
      for (const key of own) {
        if (isError && key === "name") continue;
        // Reading an accessor could do anything.
        const property = getOwnPropertyDescriptor(value, key);
        if (!add(items, () => `${/^[\w$]+$/.test(key) ? key : JSON.stringify(key)}: ${property && "value" in property ? show(property.value, inside, state) : "[Getter]"}`)) break;
      }
      return items;
    };
    if (isError) {
      // QuickJS does not repeat the message in the stack.
      let text = `${Error.prototype.toString.call(value)}\n${value.stack ?? ""}`.trimEnd();
      const own = members(keys(value));
      if (own.length) text += `\n    ${own.join(", ")}`;
      const cause = getOwnPropertyDescriptor(value, "cause");
      return cause && "value" in cause ? `${text}\nCaused by: ${show(cause.value, inside, state)}` : text;
    }
    const constructor = getOwnPropertyDescriptor(getPrototypeOf(value) ?? {}, "constructor")?.value, type = typeof constructor === "function" ? constructor.name : "";
    let items = [], name = type && type !== "Object" && type !== "Array" ? `${type} ` : "";
    const list = isArray(value) || isView(value) && typeof value.length === "number";
    if (list) { for (let index = 0; index < value.length; index++) if (!add(items, () => show(value[index], inside, state))) break; }
    else if (works(mapSize, value)) eachOfMap(value, (item, key) => { add(items, () => `${show(key, inside, state)} => ${show(item, inside, state)}`); });
    else if (works(setSize, value)) eachOfSet(value, item => { add(items, () => show(item, inside, state)); });
    else items = members(keys(value));
    const [open, close, space] = list ? ["[", "]", ""] : ["{", "}", items.length ? " " : ""];
    const line = `${name}${open}${space}${items.join(", ")}${space}${close}`;
    if (line.length <= WIDEST && !line.includes("\n") || !items.length) return line;
    return `${name}${open}\n${items.map(item => `  ${item.replaceAll("\n", "\n  ")}`).join(",\n")}\n${close}`;
  }
  /** Says what nothing caught. */
  globalThis.__inkDescribe = (value, rejection) => `${value instanceof Error ? "" : rejection ? "Unhandled promise rejection: " : "Uncaught "}${show(value, [null], { left: MOST })}`;
  globalThis.console = Object.fromEntries(["log", "info", "warn", "error", "debug"].map(level => [
    level,
    (...values) => __inkPost({ type: "log", level, message: values.map(value => show(value, [], { left: MOST })).join(" ") }),
  ]));
})();
