/** What `import ... from "react"` resolves to. */
import { createElement, cloneElement, createRef, isValidElement, Fragment, StrictMode, Profiler } from "./fiber/element";
import { useState, useReducer, useEffect, useLayoutEffect, useInsertionEffect, useMemo, useCallback, useRef, useDebugValue, flushSync, batched } from "./fiber/core";
import { createContext, useContext } from "./fiber/context";
import { Component, PureComponent } from "./fiber/class";
import { memo, forwardRef } from "./fiber/memo";
import { Activity } from "./fiber/activity";
import { Suspense, SuspenseList, lazy, use } from "./fiber/suspense";
import { useSyncExternalStore, useImperativeHandle, useEffectEvent } from "./fiber/store";
import { startTransition, useActionState, useDeferredValue, useId, useOptimistic, useTransition } from "./fiber/transitions";
import { Children } from "./fiber/children";

const version = "19.2.8";
/** React only remembers results in server components. */
const cache = (create: (...args: unknown[]) => unknown) => (...args: unknown[]) => create(...args);
export {
  Activity, Children, Component, Fragment, Profiler, PureComponent, StrictMode, Suspense, SuspenseList,
  cache, cloneElement, createContext, createElement, createRef, forwardRef, isValidElement, lazy, memo, startTransition, use,
  useActionState, useCallback, useContext, useDebugValue, useDeferredValue, useEffect, useEffectEvent, useId, useImperativeHandle,
  useInsertionEffect, useLayoutEffect, useMemo, useOptimistic, useReducer, useRef, useState, useSyncExternalStore, useTransition, version,
  flushSync, batched as unstable_batchedUpdates,
};
const React = /* @__PURE__ */ Object.assign({}, {
  Activity, Children, Component, Fragment, Profiler, PureComponent, StrictMode, Suspense, SuspenseList,
  cache, cloneElement, createContext, createElement, createRef, forwardRef, isValidElement, lazy, memo, startTransition, use,
  useActionState, useCallback, useContext, useDebugValue, useDeferredValue, useEffect, useEffectEvent, useId, useImperativeHandle,
  useInsertionEffect, useLayoutEffect, useMemo, useOptimistic, useReducer, useRef, useState, useSyncExternalStore, useTransition, version,
});
export default React;
