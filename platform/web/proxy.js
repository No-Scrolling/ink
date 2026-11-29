// `/__ink/fetch`: fetches URLs for the app's network module, so requests reach any origin as they do
// on a device. The local server and exported Workers share it.

// Hop-by-hop and encoding headers describe the upstream connection, not the decoded body.
const DROPPED = new Set(["connection", "content-encoding", "content-length", "keep-alive", "transfer-encoding"]);
const ascii = text => text.replace(/[\u007f-￿]/g, character => `\\u${character.charCodeAt(0).toString(16).padStart(4, "0")}`);
const failure = message => new Response(null, { headers: { "x-ink-error": ascii(message) } });

/**
 * `sameOrigin` refuses requests from other sites' pages. Browsers always send `Sec-Fetch-Site`, but
 * other clients can set it, so a public proxy also limits `methods` to reads.
 */
export async function proxy(request, { methods, sameOrigin = false } = {}) {
  const target = new URL(request.url).searchParams.get("url") ?? "";
  const method = request.headers.get("x-ink-method") ?? "GET";
  if (sameOrigin && request.headers.get("sec-fetch-site") !== "same-origin") {
    return new Response("Forbidden", { status: 403 });
  }
  if (methods && !methods.includes(method)) return failure(`${method} requests are not available in this demo`);
  try {
    if (!/^https?:/i.test(target)) throw new Error("Only HTTP and HTTPS URLs are supported");
    const headers = JSON.parse(request.headers.get("x-ink-headers") ?? "{}");
    const upstream = await fetch(target, {
      method, headers, redirect: "follow",
      body: method === "GET" || method === "HEAD" ? undefined : await request.arrayBuffer(),
    });
    const forwarded = [...upstream.headers].filter(([name]) => !DROPPED.has(name));
    return new Response(method === "HEAD" ? null : upstream.body, { headers: {
      "cache-control": "no-store",
      "x-ink-status": String(upstream.status),
      "x-ink-status-text": ascii(upstream.statusText),
      "x-ink-url": ascii(upstream.url),
      "x-ink-headers": ascii(JSON.stringify(forwarded)),
    } });
  } catch (error) {
    return failure(String(error?.message ?? error));
  }
}
