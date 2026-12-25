/** The parts of `react-dom` which mean something without a DOM. */
import { flushSync, batched } from "./fiber/core";
import { createPortal } from "./fiber/portal";

export { createPortal, flushSync, batched as unstable_batchedUpdates };
export const version = "19.2.8";
export default /* @__PURE__ */ Object.assign({}, { createPortal, flushSync, unstable_batchedUpdates: batched, version });
