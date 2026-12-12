import { Activity, createElement, useMemo, type ComponentType, type ReactNode } from "./react";
import { back, LayoutContext, NavigationStack, RouteContext, type Destination, type Entry } from "./navigation";

export type FileRoute = { name: string; path: string; component: ComponentType };
export type FileLayout = { name: string; layout?: ComponentType; pages: FileRoute[]; children: FileLayout[] };

function paths(group: FileLayout): string[] {
  return [...group.pages.map(page => page.path), ...group.children.flatMap(paths)];
}

function LayoutBranch({ group, groupPaths, entries, active, selectTab, root = false }: {
  group: FileLayout;
  groupPaths: ReadonlySet<string>;
  entries: Entry[];
  active: Entry;
  selectTab: (path: string) => void;
  root?: boolean;
}) {
  const children = useMemo(() => group.children.map(child => ({
    group: child, paths: new Set(paths(child)),
  })), [group]);
  const local = entries.filter(entry => groupPaths.has(entry.path) && !entry.unavailable && !entry.page);
  const last = local.at(-1);
  function renderPages(tabPaths?: readonly string[]) {
    const result: ReactNode[] = [];
    for (const route of group.pages) {
      if (tabPaths?.includes(route.path)) continue;
      for (const entry of local) {
        if (entry.path !== route.path || tabPaths && (entry.key === 0 || entry.tabGroup === group)) continue;
        result.push(
          <Activity key={entry.key} mode={entry.key === active.key ? "visible" : "hidden"}>
            <RouteContext.Provider value={entry.params}><route.component /></RouteContext.Provider>
          </Activity>
        );
      }
    }
    return result;
  }
  // Only tab layouts need elements for pages outside the navigation stack.
  let pages: Map<string, { path: string; page: ReactNode }> | undefined;
  const fallback = root && entries.filter(entry => entry.page || entry.unavailable).map(entry => (
    <Activity key={entry.key} mode={entry.key === active.key ? "visible" : "hidden"}>
      <RouteContext.Provider value={entry.params}>
        {entry.page ?? createElement("Screen", { title: "Page unavailable" },
          createElement("Text", null, "This notification links to a page that is no longer available."),
          createElement("Button", { onPress: back }, "Go back"))}
      </RouteContext.Provider>
    </Activity>
  ));
  let content: ReactNode;
  const renderContent = () => <>
    {renderPages()}
    {children.map(child => local.some(entry => child.paths.has(entry.path)) &&
      <LayoutBranch key={child.group.name} group={child.group} groupPaths={child.paths} entries={local} active={active} selectTab={selectTab} />)}
    {fallback}
  </>;
  const value = {
    group, selectTab,
    get content() { return content ??= renderContent(); },
    ordinaryPages: (tabPaths: readonly string[]) => <>{renderPages(tabPaths)}{fallback}</>,
    get pages() {
      if (pages) return pages;
      const latest = new Map(local.map(entry => [entry.path, entry]));
      pages = new Map(group.pages.map(route => {
        const entry = latest.get(route.path);
        return [route.name, {
          path: route.path,
          page: <RouteContext.Provider value={entry?.params ?? {}}><route.component /></RouteContext.Provider>,
        }];
      }));
      return pages;
    },
    // The implicit startup entry belongs to its tabs before registration commits.
    tabPath: local.find(entry => entry.tabGroup === group || entry.key === 0)?.path,
    directories: group.children.map(child => child.name),
    activePath: root && (active.page || active.unavailable) ? active.path : last?.path ?? active.path,
  };
  return <Activity mode={root || groupPaths.has(active.path) && !active.page && !active.unavailable ? "visible" : "hidden"}>
    <LayoutContext.Provider value={value}>
      <RouteContext.Provider value={last?.params ?? active.params}>
        {group.layout ? createElement(group.layout) : value.content}
      </RouteContext.Provider>
    </LayoutContext.Provider>
  </Activity>;
}

export function FileNavigator({ tree, initialDestination }: { tree: FileLayout; initialDestination?: Destination }) {
  const routes = useMemo(() => new Set(paths(tree)), [tree]);
  return <NavigationStack routes={routes} initialDestination={initialDestination} renderEntries={(entries, selectTab) => (
    <LayoutBranch group={tree} groupPaths={routes} entries={entries} active={entries[entries.length - 1]} selectTab={selectTab} root />
  )} />;
}
