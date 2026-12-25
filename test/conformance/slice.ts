// The part of test262 that Ink promises to support. Everything under `included` is in the
// slice unless a rule below excludes it. A failing test belongs in `expected/`, not here.

export const commit = "3bdf15a6e251c469fea90cc613486b84272785a7";

export const included = ["test/language", "test/built-ins", "test/intl402"];

/** Directories left out, each with the reason. */
export const excludedDirectories: Record<string, string> = {
  "test/language/eval-code": "apps do not run source at run time",
  "test/language/export": "Ink's bundler resolves modules before an engine sees them",
  "test/language/import": "Ink's bundler resolves modules before an engine sees them",
  "test/language/module-code": "Ink's bundler resolves modules before an engine sees them",
  "test/language/expressions/dynamic-import": "Ink's bundler resolves modules before an engine sees them",
  "test/language/expressions/import.meta": "Ink's bundler resolves modules before an engine sees them",
  "test/built-ins/AbstractModuleSource": "Ink's bundler resolves modules before an engine sees them",
  "test/built-ins/eval": "apps do not run source at run time",
  "test/built-ins/Atomics": "apps have no shared memory between threads",
  "test/built-ins/SharedArrayBuffer": "apps have no shared memory between threads",
  "test/built-ins/ShadowRealm": "a proposal that is not in the standard",
  "test/built-ins/Temporal": "not yet in either engine or in Ink's bundle",
  "test/intl402/DisplayNames": "Ink has no Intl.DisplayNames",
  "test/intl402/DurationFormat": "Ink has no Intl.DurationFormat",
  "test/intl402/ListFormat": "Ink has no Intl.ListFormat",
  "test/intl402/Locale": "Ink has no Intl.Locale",
  "test/intl402/Segmenter": "Ink has no Intl.Segmenter",
  "test/intl402/String/prototype/toLocaleLowerCase": "Ink changes case the same way in every locale",
  "test/intl402/String/prototype/toLocaleUpperCase": "Ink changes case the same way in every locale",
  "test/intl402/Temporal": "not yet in either engine or in Ink's bundle",
};

/** Tests that declare one of these features are left out, each with the reason. */
export const excludedFeatures: Record<string, string> = {
  "cross-realm": "an app has one realm",
  "Atomics": "apps have no shared memory between threads",
  "Atomics.pause": "apps have no shared memory between threads",
  "Atomics.waitAsync": "apps have no shared memory between threads",
  "SharedArrayBuffer": "apps have no shared memory between threads",
  "Temporal": "not yet in either engine or in Ink's bundle",
  "IsHTMLDDA": "exists only for web browsers",
  "tail-call-optimization": "neither engine implements it, and no package can rely on it",
  "dynamic-import": "Ink's bundler resolves modules before an engine sees them",
  "import-attributes": "Ink's bundler resolves modules before an engine sees them",
  "json-modules": "Ink's bundler resolves modules before an engine sees them",
  "top-level-await": "apps are bundled into one classic script",
  "decorators": "a proposal that Ink's bundler transforms",
  "ShadowRealm": "a proposal that is not in the standard",
  "source-phase-imports": "a proposal that is not in the standard",
  "source-phase-imports-module-source": "a proposal that is not in the standard",
  "import-defer": "a proposal that is not in the standard",
  "export-defer": "a proposal that is not in the standard",
  "import-text": "a proposal that is not in the standard",
  "import-bytes": "a proposal that is not in the standard",
  "immutable-arraybuffer": "a proposal that is not in the standard",
  "nonextensible-applies-to-private": "a proposal that is not in the standard",
  "await-dictionary": "a proposal that is not in the standard",
  "error-stack-accessor": "a proposal that is not in the standard",
  "Iterator.prototype.join": "a proposal that is not in the standard",
  "regexp-buffer-boundaries": "a proposal that is not in the standard",
  "legacy-regexp": "a proposal that is not in the standard",
};

/** Tests with one of these flags are left out, each with the reason. */
export const excludedFlags: Record<string, string> = {
  noStrict: "both engines run an app in strict mode",
  module: "Ink's bundler resolves modules before an engine sees them",
  CanBlockIsTrue: "apps have no shared memory between threads",
  CanBlockIsFalse: "apps have no shared memory between threads",
};

/** Tests whose code, comments removed, matches one of these are left out. */
export const excludedCode: [RegExp, string][] = [
  [/(?<![.\w$])eval\s*\(/, "apps do not run source at run time"],
  [/(?<![.\w$])Function\s*\(/, "apps do not build functions from source"],
  [/\$262\s*\.\s*(createRealm|evalScript|agent|IsHTMLDDA)\b/, "needs a second realm, a second agent or a browser"],
];

export const excludedParse = "tests that a syntax error is rejected: Ink's bundler parses first";
