type App = { readonly name: string; readonly package: string; readonly version: string };
declare const globalThis: { __INK_APP__?: App };

/** The app's `name`, `package` and `version` from `ink.toml`, filled in by Ink's compiler. */
export const app: App = globalThis.__INK_APP__ ?? { name: "", package: "", version: "" };
