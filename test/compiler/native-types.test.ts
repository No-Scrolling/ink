import { test } from "bun:test";
import { expectPosts, minute } from "./native-program";

const compiled = test.skipIf(process.arch !== "arm64");

compiled("new Object and new Proxy can give a list or a function", () => expectPosts(`
  const list = [1, 2], call = () => 4;
  const object = new Object(list), called = new Object(call), proxy = new Proxy(call, {});
  post([object === list, Array.isArray(object), called === call, typeof called, typeof proxy, proxy(), Array.isArray(new Proxy(list, {}))].join());
`, "true,true,true,function,function,4,true"), minute);

compiled("a program that never writes BigInt can get one from a view of bytes", () => expectPosts(`
  const view = new DataView(new ArrayBuffer(8));
  view.setUint8(7, 3);
  const three = view.getBigInt64(0);
  post([typeof three === "bigint", String(-three), String(three * three)].join());
`, "true,-3,9"), minute);
