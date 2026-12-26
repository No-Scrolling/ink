/// <reference path="./assets.d.ts" />
import type { IconAsset } from "./assets";
import type { ReactElement, ReactNode } from "react";
import type {} from "react/jsx-runtime";
import type {} from "react/jsx-dev-runtime";
import { jsx } from "./react";
import { scrolling } from "./scroll";
import type { Destination } from "./navigation";
import { pressHandler, type GestureProps, type PressProps } from "./press";
export { useSnapshot, type Snapshot, type SnapshotSource } from "./snapshot";
export { resource, type ResourceSnapshot, type ResourceSource } from "./resource";
export { useAction, type Action } from "./action";
export { NativeError } from "./native";
export { app } from "./app";
export { navigate, replace, back, switchTo, useBeforeBack, type Destination } from "./navigation";
export { Tabs } from "./tabs";
export { Slot } from "./layout";
export { useRouteParams } from "./route-params";

export type ActionBarItem = { icon?: IconAsset; label?: string; onPress: () => void; disabled?: boolean } | null;

/** @internal Host props for a bottom action bar of up to three slots. */
export function actionBarProps(items: readonly ActionBarItem[] | undefined) {
  if (!items) return {};
  const press = (index: number) => { const item = items[index]; return item && !item.disabled ? item.onPress : undefined; };
  return {
    bottomActions: items.map(item => item && { icon: item.icon, label: item.label, disabled: item.disabled ?? false }),
    onAction0: press(0), onAction1: press(1), onAction2: press(2),
  };
}

export type FooterAction = { label: string; onPress: () => void; disabled?: boolean };

function footerProps(items: readonly FooterAction[] | undefined) {
  if (!items) return {};
  const press = (index: number) => items[index]?.disabled ? undefined : items[index]?.onPress;
  return {
    footerItems: items.map(item => item.label.toUpperCase()),
    onFooter0: press(0), onFooter1: press(1), onFooter2: press(2), onFooter3: press(3), onFooter4: press(4),
  };
}

export function Screen({ header, children, overlay, leftAction, rightAction, actionBar, footerActions, ...props }: {
  children?: ReactNode;
  header?: ReactNode;
  title?: string;
  background?: string;
  centered?: boolean;
  wide?: boolean;
  bottomInset?: boolean;
  /** `false` removes the Back button and gesture, for a page that only its own actions leave. `back()` still works. */
  back?: boolean;
  leftAction?: { icon: IconAsset; onPress: () => void };
  rightAction?: { icon: IconAsset; onPress: () => void };
  /** Up to three actions in equal slots along the bottom; `null` leaves a slot empty. A lone label spans the bar. */
  actionBar?: readonly ActionBarItem[];
  /** Up to five large actions along the bottom, as in `Confirmation`. Two share a row if they fit; more stack, and shrink to leave space for the page. */
  footerActions?: readonly FooterAction[];
  /** The space between the screen's children, in units. Defaults to Ink's content gap of 47. */
  gap?: number;
  /** The space between `header` and the scrolling content, in units. Defaults to the content gap. */
  headerGap?: number;
  /** `"auto"` hides the scrollbar until the page scrolls. */
  scrollBar?: "auto";
  /** Hides the header and action bar while keeping their space, so content stays in place. */
  immersive?: boolean;
  /** Lets content fill the screen, with the header and action bar drawn over it. */
  overlayBars?: boolean;
  /** Content above the bottom action bar, such as video progress. Hidden in immersive mode. */
  overlay?: ReactNode;
  /** Makes the title pressable, such as to choose what the page shows. */
  onTitlePress?: () => void;
  /** An icon after the title, such as a chevron for `onTitlePress`. */
  titleIcon?: IconAsset;
}) {
  const scroll = scrolling.useScreen?.();
  const screen = jsx("Screen", { ...props, ...actionBarProps(actionBar), ...footerProps(footerActions), scrollToEnd: scroll ? scroll.requests : 0, pinnedHeader: header != null, leftIcon: leftAction?.icon, onLeftPress: leftAction?.onPress, rightIcon: rightAction?.icon, onRightPress: rightAction?.onPress, children: [
    header != null && jsx(Stack, { gap: 47, children: header }),
    children,
    overlay != null && jsx("ScreenOverlay", { children: overlay }),
  ] });
  return scroll ? scroll.provide(screen) : screen;
}

export type StackProps = {
  children?: ReactNode;
  axis?: "vertical" | "horizontal";
  gap?: number;
  align?: "start" | "center" | "end" | "stretch";
  justify?: "start" | "center" | "end" | "space-between";
  onPress?: () => void;
  haptic?: boolean;
} & GestureProps;

export const Stack = "Stack";

export type TextProps<D extends Destination = Destination> = PressProps<D> & GestureProps & {
  width?: number;
  children?: ReactNode;
  size?: number;
  align?: "start" | "center" | "end" | "justify";
  maxLines?: number;
  tabularNumbers?: boolean;
  /** The font weight. Defaults to `"regular"`. */
  weight?: "extraLight" | "light" | "regular";
  /** Extra space around each character, in ems: `0.03` adds 3 % of the font size. Must be 0 or more. */
  letterSpacing?: number;
  /** The distance between lines, in ems: a multiple of `size`. Omit it for Ink's default spacing: 1.25 em, or 40 units at the default size of 30. */
  lineHeight?: number;
  /** Show one line that scrolls when it does not fit, instead of wrapping. */
  scroll?: boolean;
  strikethrough?: boolean;
}

// Keep text as a host element while checking literal route parameters in JSX.
export const Text = "Text" as "Text" & (<const D extends Destination>(props: TextProps<D>) => ReactElement);

declare module "react" {
  namespace JSX {
    interface IntrinsicElements {
      Text: TextProps;
      Stack: StackProps;
    }
  }
}

// The automatic JSX runtime can resolve a different React type instance in linked apps.
declare module "react/jsx-runtime" {
  namespace JSX {
    interface IntrinsicElements { Text: TextProps; Stack: StackProps; }
  }
}

declare module "react/jsx-dev-runtime" {
  namespace JSX {
    interface IntrinsicElements { Text: TextProps; Stack: StackProps; }
  }
}

export function Button<const D extends Destination>(props: PressProps<D> & {
  children?: ReactNode;
  onLongPress?: () => void;
  disabled?: boolean;
  selected?: boolean;
  icon?: IconAsset;
}) {
  const { href, url, onPress, ...rest } = props;
  return jsx("Button", { ...rest, onPress: pressHandler({ href, url, onPress }) });
}

export { Row, Image, Avatar } from "./image";
export { Canvas, Rectangle, CanvasPath, CanvasRange, CanvasText, CanvasIcon } from "./canvas";
export type { GestureProps, SwipeDirection } from "./press";

export function Field<const D extends Destination>(props: PressProps<D> & {
  label: string;
  disabled?: boolean;
  children?: ReactNode;
}) {
  const { href, url, onPress, ...rest } = props;
  return jsx("Field", { ...rest, onPress: pressHandler({ href, url, onPress }) });
}

export function Toggle(props: {
  label: string;
  subtitle?: string;
  value: boolean;
  disabled?: boolean;
  onChange: (value: boolean) => void;
}) {
  return jsx("Toggle", props);
}

export function Icon(props: {
  name: IconAsset;
  size?: number;
  tone?: "primary" | "muted";
}) {
  return jsx("Icon", props);
}

export { TextInput } from "./input";

export { List, type ListProps } from "./list";
export { ReorderList, type ReorderListProps } from "./reorder";
export { setColourScheme, useColourScheme, type ColourScheme } from "./appearance";
export {
  SettingsChoices, LoadingState, EmptyState, ErrorState, Confirmation,
  type SettingsChoice, type SettingsChoicesProps, type EmptyStateProps,
  type ErrorStateProps, type ConfirmationProps,
} from "./patterns";

export { findIcon, type IconAsset } from "./assets";
export { PlayingScreen, type PlayingScreenProps, type Playback, type TransportControl } from "./playing";
export { ConversationScreen, Message, type ConversationScreenProps, type ConversationMessage, type MessageProps, type MessageAction, type ReplyPreview } from "./conversation";
export { openURL, share } from "./external";
export { LinkPreview, type LinkPreviewData, type LinkPreviewProps } from "./link-preview";
