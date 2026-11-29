// Ink's network module over the page's fetch. Sites that allow other pages to read them are fetched
// directly, from the user's own address. Other requests go through Ink's server, which fetches the
// URL itself, so apps reach any origin as they do on Android.

import { NativeError } from "./error.js";

const MAX_STREAMS = 32;

/** Bundled audio and video (`asset:///ink-assets/…`) are served beside the app. */
export const mediaUrl = src => src.startsWith("asset:///") ? new URL(`app/${src.slice(9)}`, location.href).href : src;

// Origins whose direct requests failed. A browser hides why a cross-origin request failed, so a
// failure means the site does not allow it, and later requests skip straight to the proxy.
const proxied = new Set();
// Headers a page cannot set. The browser drops them silently, so these requests use the proxy.
const BROWSER_HEADERS = /^(accept-charset|accept-encoding|access-control-request-.*|connection|content-length|cookie2?|date|dnt|expect|host|keep-alive|origin|referer|set-cookie|te|trailer|transfer-encoding|upgrade|user-agent|via|proxy-.*|sec-.*)$/i;

/** Fetch `url` directly when its site allows it, or through the server's proxy. */
export async function proxyFetch(url, options = {}) {
  const { method = "GET", headers = {}, signal } = options;
  const origin = /^https?:/i.test(url) ? URL.parse(url)?.origin : undefined;
  // Only reads are tried directly: a refused write may already have reached the site.
  if ((method === "GET" || method === "HEAD") && origin && !proxied.has(origin)
    && ![...new Headers(headers).keys()].some(name => BROWSER_HEADERS.test(name))) {
    try {
      const response = await fetch(url, { method, headers, signal, credentials: "omit", cache: "no-store" });
      return { status: response.status, statusText: response.statusText, url: response.url, headers: [...response.headers], body: response.body };
    } catch (error) {
      if (signal?.aborted) throw error;
      proxied.add(origin);
    }
  }
  return viaProxy(url, options);
}

/** Fetch `url` through the server's proxy, for requests the browser refuses or alters. */
export async function viaProxy(url, { method = "GET", headers = {}, body, signal } = {}) {
  const response = await fetch(`/__ink/fetch?url=${encodeURIComponent(url)}`, {
    method: method === "GET" || method === "HEAD" ? "GET" : "POST",
    headers: { "x-ink-method": method, "x-ink-headers": JSON.stringify(headers) },
    body, signal, cache: "no-store",
  });
  const error = response.headers.get("x-ink-error");
  if (error) throw new NativeError("unavailable", error, true);
  return {
    status: Number(response.headers.get("x-ink-status")),
    statusText: response.headers.get("x-ink-status-text") ?? "",
    url: response.headers.get("x-ink-url") ?? url,
    headers: JSON.parse(response.headers.get("x-ink-headers") ?? "[]"),
    body: response.body,
  };
}

export function networkModule() {
  const streams = new Map();
  const uploads = new Map();
  let next = 1;
  return {
    async "stream-upload-open"() {
      const key = `upload-${next++}`;
      uploads.set(key, []);
      return key;
    },
    async "stream-upload-write"({ upload }, { bytes }) {
      const parts = uploads.get(upload);
      if (!parts) throw new NativeError("unavailable", "Upload is closed");
      parts.push(bytes ?? new Uint8Array());
      return "null";
    },
    async "stream-upload-close"({ upload }) {
      uploads.delete(upload);
      return "null";
    },
    async "stream-open"({ url, method, headers, upload }, { signal }) {
      if (streams.size >= MAX_STREAMS) throw new NativeError("busy", "Too many open HTTP streams", true);
      const body = upload ? new Blob(uploads.get(upload) ?? []) : undefined;
      if (upload) uploads.delete(upload);
      const response = await proxyFetch(url, { method, headers, body, signal });
      const stream = `stream-${next++}`;
      streams.set(stream, response.body?.getReader() ?? null);
      return JSON.stringify({ status: response.status, statusText: response.statusText, url: response.url, headers: response.headers, stream });
    },
    async "stream-read-bytes"({ stream }) {
      if (!streams.has(stream)) throw new NativeError("unavailable", "HTTP stream is closed");
      const reader = streams.get(stream);
      const chunk = reader ? await reader.read() : { done: true };
      return chunk.done ? { value: '{"done":true}' } : { value: '{"done":false}', bytes: chunk.value };
    },
    async "stream-close"({ stream }) {
      const reader = streams.get(stream);
      streams.delete(stream);
      await reader?.cancel().catch(() => {});
      return "null";
    },
  };
}
