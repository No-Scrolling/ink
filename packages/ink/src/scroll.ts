import type { ReactElement, ReactNode } from "react";

/** A list installs this, so it can ask its screen to scroll to the end. */
export const scrolling: { useScreen?: () => { requests: number; provide: (screen: ReactElement) => ReactNode } } = {};
