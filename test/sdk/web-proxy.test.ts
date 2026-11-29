import { afterAll, expect, test } from "bun:test";
import { proxy } from "../../platform/web/proxy.js";

const upstream = Bun.serve({
  port: 0,
  fetch: request => new Response(`${request.method} ${new URL(request.url).pathname}`, { status: 201, headers: { "x-upstream": "yes" } }),
});
afterAll(() => upstream.stop());

const target = new URL("/feed", upstream.url).href;
const request = (headers: Record<string, string>) =>
  new Request(`https://demo.example/__ink/fetch?url=${encodeURIComponent(target)}`, { headers });
// The settings a deployed web demo uses: anyone can reach its Worker, so it serves only the
// demo's own page and only reads.
const deployed = { methods: ["GET", "HEAD"], sameOrigin: true };

test("a deployed demo's proxy forwards reads from its own page", async () => {
  const response = await proxy(request({ "sec-fetch-site": "same-origin" }), deployed);
  expect(response.headers.get("x-ink-status")).toBe("201");
  expect(JSON.parse(response.headers.get("x-ink-headers")!)).toContainEqual(["x-upstream", "yes"]);
  expect(await response.text()).toBe("GET /feed");
});

test("a deployed demo's proxy refuses other sites and requests without fetch metadata", async () => {
  for (const headers of [{ "sec-fetch-site": "cross-site" }, {}]) {
    const response = await proxy(request(headers), deployed);
    expect(response.status).toBe(403);
    expect(response.headers.get("x-ink-status")).toBeNull();
  }
});

test("a deployed demo's proxy refuses writes", async () => {
  const response = await proxy(request({ "sec-fetch-site": "same-origin", "x-ink-method": "POST" }), deployed);
  expect(response.headers.get("x-ink-error")).toBe("POST requests are not available in this demo");
  expect(response.headers.get("x-ink-status")).toBeNull();
});

test("the local proxy forwards writes and reports failures to the app", async () => {
  const written = await proxy(new Request(`http://127.0.0.1/__ink/fetch?url=${encodeURIComponent(target)}`, {
    method: "POST", headers: { "x-ink-method": "POST" }, body: "data",
  }));
  expect(await written.text()).toBe("POST /feed");
  const refused = await proxy(new Request("http://127.0.0.1/__ink/fetch?url=file%3A%2F%2F%2Fetc%2Fpasswd"));
  expect(refused.headers.get("x-ink-error")).toBe("Only HTTP and HTTPS URLs are supported");
});
