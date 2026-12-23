import type * as React from "react";
import { createElement as element, jsx as automatic, isValidElement as valid, Fragment as fragment } from "./fiber/element";
import { createContext as context, useContext as contextValue } from "./fiber/context";
import { useState as state, useEffect as effect, useLayoutEffect as layout, useMemo as memoised, useCallback as callback, useRef as ref } from "./fiber/core";
import { memo as memoise } from "./fiber/memo";

// Keep the public React declarations while executing Ink's runtime.
export const createElement = element as unknown as typeof React.createElement;
/** As `createElement`, but the props object becomes the element's, children and all, without a copy. */
export const jsx = automatic as unknown as (type: string | React.ElementType, props: object) => React.ReactElement;
export const createContext = context as unknown as typeof React.createContext;
export const useContext = contextValue as unknown as typeof React.useContext;
export const isValidElement = valid as unknown as typeof React.isValidElement;
export const Fragment = fragment as unknown as typeof React.Fragment;
export const useState = state as unknown as typeof React.useState;
export const useEffect = effect as unknown as typeof React.useEffect;
export const useLayoutEffect = layout as unknown as typeof React.useLayoutEffect;
export const useMemo = memoised as typeof React.useMemo;
export const useCallback = callback as typeof React.useCallback;
export const useRef = ref as typeof React.useRef;
export const memo = memoise as unknown as <P extends object>(render: (props: P) => React.ReactNode) => (props: P) => React.ReactNode;
export { Children } from "./fiber/children";
export { Activity } from "./fiber/activity";
export { useSyncExternalStore } from "./fiber/store";
export type { ComponentProps, ComponentType, ReactElement, ReactNode } from "react";
