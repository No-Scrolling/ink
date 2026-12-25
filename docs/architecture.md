---
title: "How Ink works"
description: "How Ink builds and runs apps."
---

Ink runs React-compatible TypeScript apps on Android with its own React runtime. Release builds compile the JavaScript to machine code, and development builds run it with QuickJS-ng. Rust handles layout, input and rendering through Vulkan.

## Building an app

Ink checks TypeScript, transforms JSX, bundles JavaScript and prepares assets. It reads package dependencies from `package.json` and Android settings from `ink.toml`.

```toml
# ink.toml
name = "Weather"
package = "com.example.weather"
version = "1.0.0"
version_code = 1
```

Release APKs contain no JavaScript engine and no app JavaScript. The CLI bundles the app, compiles the bundles to C in `.ink/program/` with its native compiler (`crates/ink-runtime/native`), and the Android NDK compiles that C into `libink_android.so`. General code splitting and downloading executable code after installation are not supported.

The app, its [background worker](/background) and its [overlay](/overlays) compile into one program, `app.c`, so the library carries the runtime, the built-ins and the code they share once. Each run of one of them is an instance with its own memory and globals, and all of them can run at once. A worker or overlay adds only the code and built-ins that nothing else uses to the size of the library.

A release cannot load script while it runs, so the program includes the web APIs from `@ink/network`. It includes only the APIs that the app, worker or overlay names, as [Network](/network#what-a-release-includes) describes. Development builds and `ink web` load those APIs for the app when it first uses them.

Development builds package JavaScript source, which QuickJS-ng runs, for debugging and refresh.

Icons load directly in Rust from APK assets.

### Native release builds

Android releases use the `ink-release` Cargo profile, which optimises for size except where Ink draws and rasterises text, and rebuild Rust's standard library to match. Release APKs compress native libraries and `classes.dex`, because people download the APK as it is. Android unpacks them when it installs the app, so launches read them uncompressed. Development APKs keep native libraries uncompressed, so repeated installs do not unpack them.

Gradle uses its configured Android NDK and the app's minimum Android API level for native compilation. Missing native symbols fail at link time instead of producing an APK that fails to load.

### Native modules

Packages declare native requirements in `ink-native.json`. Ink combines these with capabilities configured by the app. A shared catalogue tells the compiler and Gradle which dependencies, permissions and Android sources to include.

In `ink-native.json`, `modules` lists the capabilities of each source file, and the optional `calls` lists those that depend on the native operations a file calls. A development build includes everything in `modules` for the files it bundles. A release reads the finished bundle instead: a capability named in `calls` is included only if a remaining call needs it. An operation that `calls` does not list, or that the compiler cannot determine, includes every capability in `calls`. List any new operation there when it needs less than all of them.

Unused JavaScript can be removed from the bundle. Native SDKs may need to be included as a whole. Pure JavaScript packages need no Ink registration; third-party native modules do not yet have a general extension API.

For app-local Android code, an `android/build.gradle.kts` library can supply resources and a manifest. Ink compiles `android/kotlin/` with its Android host; that code provides `createAppNativeAdapters` for calls from `ink/native`. Adapters can send their own messages with `activity.emit`; listen for them with `onNativeMessage`, using a `type` that does not clash with Ink's own messages. Overlays run without an activity; expose adapters to them with `createAppOverlayAdapters` (see [Overlays](/overlays/#use-native-code)). To add views to the activity, use the Android view classes in this code or declare a library in `dependencies`; Ink then draws into a `SurfaceView` below them. This integration uses internal Android interfaces and is not a portable package API.

### App-local Rust

Put the app's Rust library in `android/rust/Cargo.toml` and provide an `rlib`:

```toml
[lib]
crate-type = ["rlib"]
```

Ink generates a wrapper crate in `.ink/android/rust/` that links the app and Ink
into `libink_android.so`. Export JNI functions with their existing names and load
the combined library from Kotlin:

```kotlin
System.loadLibrary("ink_android")
```

Ink uses the same wrapper build for apps without local Rust. Its host crate is an
`rlib`, so dependencies use Cargo's hashed cache files. The wrapper has a distinct
internal library name for each app and native configuration, then Gradle packages
it as `libink_android.so`. Switching between apps or capabilities cannot reuse a
different configuration's shared library.

When migrating a separate `cdylib`, remove its Cargo task and `jniLibs` source
directory from the app's Gradle script. Replace calls that load the old library
name. Ink rejects literal calls to the old name in `android/kotlin/` with migration
guidance. Code that calculates a library name must also use `ink_android`.

The app crate's default features remain enabled. Cargo unifies compatible shared
dependencies and their features; incompatible versions can remain separate Rust
dependencies inside the one library. Ink combines both workspace lockfiles,
selecting the newer compatible version of shared dependencies and retaining pins
for app-only dependencies, then asks Cargo to validate and resolve the graph.
Gradle builds that graph with `--locked`. Keep the app's
lockfile in version control and review dependency changes when updating either
the app or Ink.

The generated workspace combines both workspaces' Cargo patches, resolves patch
paths relative to their original workspace, and rejects conflicting patches.
The app workspace's profile settings override Ink's settings, including nested
package and build overrides. For example, the app's `opt-level = "s"` and
`lto = "thin"` apply to the combined release build. Without overrides, Ink uses
its `ink-release` profile, which optimises for size. One final link allows LTO across Ink and app code.
JNI symbol names must be unique across both crates. A combined library has one
`JNI_OnLoad`; apps that define it must initialise all their JNI registration there.

## Running an app

The app and Ink’s React runtime run on a dedicated JavaScript thread. It manages app state and sends UI changes to Rust. Native API calls return promises so file and network operations do not block that thread.

Rust schedules store and read-only SQLite requests on worker threads. A Kotlin backend calls Android's built-in SQLite synchronously on those threads, and Rust sends results directly to the JavaScript queue. Android APKs do not bundle a SQLite engine. Encryption runs as a Rust native function. These modules retain the native request timeouts, cancellation and result-size limits. Android services such as Keystore, networking, camera and location use Kotlin adapters.

In development builds, QuickJS-ng manages its small-object allocation directly. Ink uses the standard runtime allocator, with a 64 MiB JavaScript memory limit and a 512 KiB stack limit.

The workspace pins `rquickjs-sys` to upstream commit `7a23f6f02f5396b41283b25a0d72f34d8982778e`, which bundles QuickJS-ng 0.17.0. The high-level bindings remain at rquickjs 0.14.0. Remove the Cargo patch when a published binding release includes this engine version.

`Text` and `Stack` are typed host elements, so neither needs a component wrapper. JSX and `createElement` use the same path; these exports are host names, not callable component functions. Primitive Text content lives on its host node, while mixed and nested text use child nodes. The renderer resolves Text's `href` into a press handler and checks that links do not also supply `onPress`. Native Stack handles its optional press behaviour.

Rust measures text, positions components, handles gestures and draws the screen. It keeps the UI tree between updates and applies the runtime’s changes in batches.

```text
Component state changes
        ↓
Batched UI updates
        ↓
Rust layout and input handling
        ↓
Vulkan rendering
```

Scrolling continues natively while JavaScript is busy. New content and actions that need JavaScript must wait for it.

### JavaScript compatibility

Apps keep importing from `react` and using `@types/react`. The compiler aliases `react`, the JSX runtimes, `react/compiler-runtime` and `react-dom` to Ink’s runtime in `packages/ink/src`. React’s reconciler and scheduler are absent from app bundles.

The runtime reconciles elements straight into Ink’s host tree and sends the native operations. It renders, runs effects and class lifecycle methods, and attaches refs in React 19’s order, which `test/compiler/react-conformance.test.ts` checks against React itself. Function components, state, effects and host nodes are the core. Context, classes, `memo`, `Suspense`, `Activity` and portals are separate modules that an app links only if it uses them.

The React Compiler still targets React 19. Ink supplies its per-component memo cache.

Fast refresh uses Ink’s runtime with Oxc’s refresh registrations and hook signatures. Component body edits retain state; changing the hook signature resets it. The existing development module cache and full-reload compatibility checks remain in place. Ink defers the development root update until refresh has replaced mounted component types.

Renders run to completion on the JavaScript thread. As in React, more than 50 nested updates from layout effects or `componentDidUpdate` throw an error that a boundary can catch. Updates from `useEffect` have no limit: Ink handles input between them, renders an endless loop at most once per frame, and logs a warning in development builds.

These behaviours differ from React:

- There is no concurrent scheduling. Transitions render as ordinary batched updates, and `useDeferredValue` returns the new value at once. State that an asynchronous action sets appears immediately, not when the action ends.
- `useOptimistic` drops an update when the action that made it ends. React waits for all actions in progress.
- A transition that suspends shows the `Suspense` fallback instead of the previous content.
- An error that no boundary catches stops the app and leaves the last screen, instead of unmounting the tree. This includes errors from `startTransition` outside a component, which React passes to `reportError`.
- `getSnapshotBeforeUpdate` runs before refs and effects change, but Ink’s host nodes already have their new props.
- `react-dom` provides only `createPortal`, `flushSync` and `unstable_batchedUpdates`. A portal’s container is a host node from a ref.
- `cache` calls its function every time, as it does in React outside Server Components.
- `act`, `cacheSignal` and `captureOwnerStack` are not available. The build fails if your app uses an export of `react` or `react-dom` that Ink does not have.
- Ink has no browser DOM, server rendering or React Server Components.

### Updating the screen

Changes to existing elements update the affected parts of the native tree. Structural and navigation changes rebuild the tree. Layout reuses measurements and scene ranges for unchanged static subtrees when their available rectangles and drawing context match. Changed content, bounds, clipping, scale or appearance takes the normal layout path.

Lists, images, text inputs, platform surfaces and animated readouts retain their layout side effects. Static children inside these compositions can still reuse their output. Ink keeps the previous primitive buffers and remaps cached text indices and copies hit regions as it builds the next scene.

Text changes send just the node ID and new text. Rust combines overlapping updates so rebuilding a parent also handles its changed children, then replaces the affected branches in one tree traversal. Text input synchronisation runs when inputs or the tree structure change, rather than on every text update.

JavaScript compares native-relevant props before constructing an outgoing prop object. Changes to children or callback identity alone do not require that object; callback references still update in JavaScript so events use the latest handler.

Adjacent text edits share one bridge operation. Native layout can measure a fixed-width, single-line text box without wrapping its contents first; drawing still handles wrapping, truncation and font fallback. Wrapped lines and prepared text share immutable strings to avoid copying them between caches and scenes.

Images with fixed bounds can finish loading without recalculating layout.

Lists render rows around the visible area and measure their heights automatically. Stable keys keep the scroll position when rows change. See [Lists](/lists).

The renderer reuses prepared text and image geometry. Text, icons and images share one textured pipeline. It combines adjacent draws of the same image without changing their order. A completed update can replace a queued frame callback and render as soon as the GPU is ready. Active gestures, flings and scene animations stay paced by Android’s frame scheduler. Submission still goes through Android’s presentation pipeline; rendering immediately does not bypass the display’s refresh rate.

Input activation, haptic feedback and scene changes are separate signals. A tap that only dispatches a JavaScript callback does not redraw the old scene; the completed commit requests its frame.

An unchanged screen requests no rendering frames. Timers, network connections and media can still use CPU and power.

### Text and image caches

Text and icons share a texture cache that starts at 1 MiB. When it fills, Ink clears cached entries and rebuilds the current scene. If the scene needs more space, the cache grows to 4 MiB, then 16 MiB. Exceeding that limit reports a rendering error. Images use a separate cache.

## Leaving a screen

| Data or work | When it ends |
| --- | --- |
| Component state | Component unmounts. |
| Effects and subscriptions from Ink hooks or `react` | Screen is hidden or removed. |
| Camera, microphone and foreground location | According to the module’s rules for hidden screens and app backgrounding. |
| Shared JavaScript state | App runtime stops. |
| Detached audio | Playback is stopped or Android terminates it. |
| Saved settings and queued jobs | Data is deleted or app storage is cleared. |

Ink keeps hidden screens mounted and sends native visibility changes without adding layout nodes. Ink hooks and app or library calls to `useEffect`, `useLayoutEffect`, `useSyncExternalStore` and `useImperativeHandle` from `react` disconnect while hidden and reconnect when shown. State and native nodes are retained. Hidden parent prop changes are applied when shown. Layout effects run before passive effects; hiding cleans up parents before children, and showing restarts children before parents. Hiding also detaches refs and calls `componentWillUnmount` on class components, and showing attaches them and calls `componentDidMount` again, as React does.

Putting the app in the background does not unsubscribe its screen from resources. Native modules handle backgrounding separately; check the module’s page for its behaviour.

At engine creation, a Vulkan worker prepares the instance, device, pipelines and glyph atlas while JavaScript starts. Android attaches its window and swapchain when preparation finishes. The UI thread checks readiness without waiting for the worker. If the prepared queue or preferred sRGB format cannot present to the window, a worker creates a window-specific renderer.

When the Android surface disappears, Ink releases its window and swapchain but keeps the Vulkan device, pipelines, glyph atlas and image textures while the activity remains alive. Returning to the app recreates the surface resources. Destroying the activity releases the renderer and cancels delivery of pending preparation. Pipeline cache data is saved in Android’s code cache for later launches.

Ink draws into the activity window's own surface, so Android draws no views in that window. A focused text field is still an Android `EditText` in the window, with the keyboard, selection and clipboard that Android gives it. Whenever it changes, Ink draws it into a bitmap of its own size and shows that in the same frame as the page. The camera, videos and maps are Android views in a second window, which exists only while one of them is visible.

Hooks release native resources when their effects end. For handles opened directly, call `close()` or unsubscribe when finished. Garbage collection does not close cameras, sockets or players. Reopen saved files by ID; old connection handles cannot be reused.

## Background work

[Background tasks](/background) run in separate JavaScript runtimes. They cannot access the foreground app’s variables or UI.

[Audio](/audio) and [Downloads](/downloads) run through native services and jobs without a continuous JavaScript loop. Android can stop them, so save the data needed to resume or retry.

## Dependencies and permissions

Packages share the app’s runtime, APIs and Android permissions. They are not isolated from each other. Review dependencies before adding them and keep the lockfile in version control.

Use [Secure store](/secure-store) for credentials protected by Android Keystore. For JavaScript hashing, use [`@noble/hashes`](https://github.com/paulmillr/noble-hashes).

[LightOS integration](/light-sdk) provides access to host services and preferences. Distribution approval is separate.
