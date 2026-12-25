// `body` of a request or response, which a release leaves out, and with it streams, unless the app can reach it.
import { Body } from "./fetch";

Object.defineProperty(Body.prototype, "body", { configurable: true, get(this: Body) { return this.openBody(); } });
