import type { IconAsset } from "./assets";
import {
  Activity, Children, Fragment, createElement, isValidElement, useContext, useLayoutEffect, useMemo, type ReactElement, type ReactNode,
} from "./react";
import { LayoutContext } from "./layout";
import { navigate, withParams, type Entry, type Router } from "./navigation";
import { parameterNames } from "./route-path";

type TabScreenProps = { name: string; icon: IconAsset };
function TabScreen(_props: TabScreenProps): ReactNode {
  throw new Error("Tabs.Screen must be a direct child of Tabs");
}

type TabActionProps = { icon: IconAsset; onPress: () => void };
function TabAction(_props: TabActionProps): ReactNode {
  throw new Error("Tabs.Action must be a direct child of Tabs");
}

function actionItem(action: ReactElement<TabActionProps>) {
  return createElement("Tab", {
    key: `action:${action.key}`, icon: action.props.icon, onPress: action.props.onPress,
  });
}

// Tab membership belongs to the route table, even while its layout is covered or unmounted.
function register(router: Router, group: object, paths: readonly string[], ownsStart: boolean) {
  const groups = router.tabGroups ??= new Map<object, readonly string[]>();
  for (const path of paths) {
    if (!router.routes.has(path)) throw new Error(`Unknown tab route: ${path}`);
    if ([...groups].some(([owner, members]) => owner !== group && members.includes(path))) {
      throw new Error(`Route belongs to more than one tab layout: ${path}`);
    }
  }
  router.place = (current: Entry[], entry: Entry) => {
    const owner = [...groups].find(([, members]) => members.includes(entry.path))?.[0];
    if (!owner) return entry;
    const index = current.findIndex(other => other.tabGroup === owner);
    return index < 0 ? { ...entry, tabGroup: owner }
      : [...current.slice(0, index), { ...current[index], path: entry.path, params: entry.params }];
  };
  const previous = groups.get(group);
  if (previous?.length === paths.length && previous.every((path, index) => path === paths[index])) return;
  groups.set(group, paths);
  // Coalesce visits made before the tab layout registered.
  router.setEntries(current => {
    const members = current.filter(entry => !entry.page && !entry.unavailable && (
      entry.tabGroup === group || paths.includes(entry.path) || ownsStart && entry.key === 0
    ));
    if (!members.length) return current;
    const first = members[0];
    const last = members[members.length - 1];
    const retained = paths.includes(last.path);
    return [...current.slice(0, current.indexOf(first)), { ...first, tabGroup: group, path: retained ? last.path : paths[0], params: retained ? last.params : {} }, ...current.slice(current.indexOf(last) + 1)];
  });
}

function TabLayout({ children }: { children: ReactNode }) {
  const layout = useContext(LayoutContext);
  if (!layout) throw new Error("Tabs.Screen belongs in an app/_layout.tsx file");
  const { group, local, router } = layout;
  if (group.children.length) throw new Error(`Tab layouts support neighbouring page files only. Move detail directories outside this tab group: ${group.children.map(child => child.name).join(", ")}`);
  // Made once for each render of the layout, so that a page renders again only when its router does.
  const pages = useMemo(() => new Map(group.pages.map(route => {
    const entry = local.filter(entry => entry.path === route.path).at(-1);
    return [route.name, { path: route.path, page: withParams(entry?.params ?? {}, createElement(route.component)) }];
  })), [layout]);
  const names = new Set<string>();
  const items: ({ action: ReactElement<TabActionProps> } | { name: string; icon: IconAsset; path: string; page: ReactNode })[] = [];
  Children.toArray(children).forEach(child => {
    if (isValidElement<TabActionProps>(child) && child.type === TabAction) {
      items.push({ action: child });
      return;
    }
    if (!isValidElement<TabScreenProps>(child) || child.type !== TabScreen) throw new Error("Use Tabs.Screen or Tabs.Action in a file-based tab layout");
    const { name, icon } = child.props;
    if (names.has(name)) throw new Error(`Duplicate tab: ${name}`);
    names.add(name);
    const page = pages.get(name);
    if (!page) throw new Error(`No neighbouring page for tab: ${name}`);
    if (parameterNames(page.path).length) throw new Error(`Tabs need static paths. Move ${page.path} outside the tab group`);
    items.push({ name, icon, ...page });
  });
  const tabs = items.filter(item => "path" in item);
  if (!tabs.length) throw new Error("Tabs requires at least one Tabs.Screen");
  const paths = tabs.map(tab => tab.path);
  const ownsStart = group.pages.some(page => page.path === "/");
  useLayoutEffect(() => {
    register(router, group, paths, ownsStart);
  }, [group, paths.join("\0"), ownsStart, router]);
  // The implicit startup entry belongs to its tabs before registration commits.
  const tabPath = local.find(entry => entry.tabGroup === group || entry.key === 0)?.path;
  const selected = tabs.find(tab => tab.path === (tabPath ?? layout.activePath)) ?? tabs[0];
  const active = items.indexOf(selected);
  const visible = paths.includes(layout.activePath) || tabPath === layout.activePath;
  const bar = createElement("Tabs", { active }, items.map((tab, index) => {
    if ("action" in tab) return actionItem(tab.action);
    return createElement("Tab", {
      key: tab.name, icon: tab.icon, onPress: () => navigate(tab.path),
    }, createElement(Activity, { mode: index === active ? "visible" : "hidden", children: tab.page }));
  }));
  const ordinary = group.pages.flatMap(route => local.filter(entry =>
    entry.path === route.path && entry.key !== 0 && entry.tabGroup !== group && !paths.includes(entry.path)).map(entry => layout.renderPage(route, entry)));
  return createElement(Fragment, null,
    createElement(Activity, { mode: visible ? "visible" : "hidden", children: bar }),
    createElement(Fragment, null, ordinary, layout.fallback));
}

export const Tabs = /* @__PURE__ */ Object.assign(TabLayout, { Screen: TabScreen, Action: TabAction });
