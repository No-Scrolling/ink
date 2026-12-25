---
title: "Run in a browser"
description: "Preview an app in a browser and publish it as a web demo."
---

`ink web` runs your app in a browser at the Light Phone III screen size. It requires a browser with WebGPU, such as Chrome, Edge or Safari.

## Preview an app

Start Ink from your app directory.

```sh
ink web
```

Ink opens the app at `http://127.0.0.1:4173`. Use `--port` to change the port or `--no-open` to start the server without opening a browser.

Saving a file updates the running app. Press <kbd>Escape</kbd> to go back.

## Supported modules

| Module | Browser support |
| --- | --- |
| [Network](/network) | Supported. |
| [Images](/images) | Network and bundled images. |
| [Audio](/audio) | Playback, queues, microphone measurements and recording. |
| [Video](/video) | Playback. |
| [Codes](/codes) | Supported. |
| [Barcode](/barcode) | Scanning with the computer’s camera. |
| [Store](/store) | Saved in the browser. |
| [Connectivity](/connectivity) | Supported. |
| [Location](/location) | No background tracking. |

Other modules return an `unavailable` error. LightOS features return an `unsupported` error.

The browser prompts for camera, microphone and location access. Other permissions return `blocked`.

## Use your own page

Add `web/index.html` to replace the page around your app, such as to set its title or draw a device around the screen. Other files in `web` are served beside it, so the page can use `web/device.webp` as `device.webp`. They cannot use the name of a file Ink publishes.

Copy Ink's [page](https://github.com/No-Scrolling/ink/blob/main/platform/web/index.html) to start. It must keep the `canvas`, `#keyboard`, `#caret` and `#status` elements and load `host.js`. Mark an element with `data-ink-screen` to fit the app into it instead of the window.

Ink fires `ink:ready` on `window`, and sets `data-ink="ready"` on `<html>`, once the app's first frame is on screen. Use it to show a loading state until then.

To set the volume, as a device's volume buttons do, dispatch `ink:volume` on `window` with a level from 0 to 1: `dispatchEvent(new CustomEvent("ink:volume", { detail: 0.5 }))`.

To add a Home button, send `{ type: "home" }` from `web/native.js`. It returns to `/` and keeps the pages beneath it, as a phone's Home button does.

```html title="web/index.html"
<div class="device">
  <img src="device.webp" alt="">
  <div class="screen" data-ink-screen></div>
</div>
<canvas width="1080" height="1240"></canvas>
```

## Add native modules

Export a function from `web/native.js` that returns your app’s browser modules.

```js title="web/native.js"
export default function modules({ NativeError, proxyFetch }) {
  return {
    "podcast-feeds": {
      async load({ url }, { signal }) {
        const response = await proxyFetch(url, { signal });
        if (response.status !== 200) throw new NativeError("unavailable", "Could not load the feed");
        return await new Response(response.body).text();
      },
    },
  };
}
```

Ink passes these values to the function.

| Name | Description |
| --- | --- |
| `NativeError` | Error class for failures. |
| `proxyFetch` | Fetches HTTP and HTTPS URLs, through Ink’s proxy when the site does not allow browsers to read it. |
| `emit` | Sends a value to a native controller. |
| `send` | Sends a native message to the app, such as `media-changed`. |
| `storeMediaPreview` | Stores the grid preview for an `ink-media://` source from an image `Blob`. |
| `namespace` | The app’s package identifier. |
| `modules` | Ink’s built-in browser modules. Use these to extend their operations. |

### Serve images and videos

To serve a module’s images, define an `image` operation that returns a URL or a `Blob`. To serve videos with custom sources such as an `ink-media://` URL, define a `video` operation in the `files` module that returns a URL.

```js title="web/native.js"
export default function modules({ modules }) {
  return {
    files: {
      async image({ source }) {
        return `https://example.com/photos/${new URL(source).pathname.slice(1)}.jpg`;
      },
      async video({ source }) {
        return `https://example.com/videos/${source.split("/").pop()}.webm`;
      },
    },
    permissions: {
      ...modules.permissions,
      async request(payload) {
        return payload.permission === "photos-and-videos" ? "granted" : modules.permissions.request(payload);
      },
    },
  };
}
```

## Publish a demo

From your app directory, export the demo and deploy it to Cloudflare.

```sh
ink web --export dist/web
npx wrangler deploy --cwd dist/web
```

Ink writes the app to `dist/web/public` and a Cloudflare Worker that forwards its network requests. The Worker only forwards `GET` and `HEAD` requests from the demo’s page. Other scripts can still use it to read public web pages.

You can also serve `dist/web/public` from a static host. Requests to sites that do not allow browsers to read them need the Worker.
