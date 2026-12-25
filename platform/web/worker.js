// The app's JavaScript thread. Like QuickJS on Android, the app has its own global scope:
// Ink's network package replaces globals such as fetch and URL, and the page keeps its own.

const urls = new URL(location.href).searchParams;
const app = urls.get("app");
const assets = new URL("ink-assets/", app).href;
let nextId = 1;

// The page passes the app's values on to the engine as JSON.
self.__inkCommit = batch => {
  const operations = batch.map(operation => operation.op === "canvaspath" && operation.points
    ? { ...operation, points: Array.from(operation.points) } : operation);
  postMessage({ type: "commit", batch: JSON.stringify(operations) });
};
self.__inkPost = value => postMessage({ type: "post", message: JSON.stringify(value) });
self.__inkPostBytes = (value, bytes) => {
  const copy = bytes.slice();
  postMessage({ type: "post", message: JSON.stringify(value), bytes: copy }, [copy.buffer]);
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
  if (data.type === "receive") self.__inkReceive(JSON.parse(data.source), data.bytes);
  else if (data.type === "refresh") importScripts(data.source);
};

importScripts(app);
postMessage({ type: "ready" });
