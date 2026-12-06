// The app's JavaScript thread. Like QuickJS on Android, the app has its own global scope:
// Ink's network package replaces globals such as fetch and URL, and the page keeps its own.

const urls = new URL(location.href).searchParams;
const app = urls.get("app");
const assets = new URL("ink-assets/", app).href;
let nextId = 1;

self.__inkCommit = batch => {
  const operations = batch.map(operation => {
    if (operation.op === "canvaspath" && operation.points) {
      const { points } = operation;
      return {
        ...operation,
        points: Array.from({ length: points.length / 2 }, (_, index) =>
          [points[index * 2], points[index * 2 + 1]]),
      };
    }
    const { changes } = operation;
    if (operation.op !== "text" || !changes) return operation;
    // The engine's JSON protocol uses separate arrays for text IDs and values.
    const ids = [], values = [];
    for (let index = 0; index < changes.length; index += 2) {
      ids.push(changes[index]);
      values.push(changes[index + 1]);
    }
    return { op: "text", ids, values };
  });
  postMessage({ type: "commit", batch: JSON.stringify(operations) });
};
self.__inkPost = message => postMessage({ type: "post", message });
self.__inkPostBytes = (message, bytes) => {
  const copy = bytes.slice();
  postMessage({ type: "post", message, bytes: copy }, [copy.buffer]);
};
self.__inkNextId = () => nextId++;
self.__inkIsProxy = () => false;
self.__inkLoadWeb = () => importScripts(urls.get("web"));
self.__inkLoadAsset = name => {
  importScripts(assets + name);
  const asset = self.__inkAsset;
  delete self.__inkAsset;
  return asset;
};

const report = error => postMessage({ type: "error", message: error?.stack ?? String(error) });
self.addEventListener("error", event => report(event.error ?? event.message));
self.addEventListener("unhandledrejection", event => report(event.reason));

self.onmessage = ({ data }) => {
  if (data.type === "receive") self.__inkReceive(data.source, data.bytes);
  else if (data.type === "refresh") importScripts(data.source);
};

importScripts(app);
postMessage({ type: "ready" });
