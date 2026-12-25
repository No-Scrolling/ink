import { Activity, createElement, useMemo, type ComponentType } from "./react";
import { back, provide, withParams, NavigationStack, type Destination, type Entry, type Router } from "./navigation";
import type { Layout } from "./layout";

export type FileRoute = { name: string; path: string; component: ComponentType };
export type FileLayout = { name: string; layout?: ComponentType; pages: FileRoute[]; children: FileLayout[] };

function paths(group: FileLayout): string[] {
  return [...group.pages.map(page => page.path), ...group.children.flatMap(paths)];
}

function LayoutBranch({ group, entries, active, router, root = false }: {
  group: FileLayout;
  entries: Entry[];
  active: Entry;
  router: Router;
  root?: boolean;
}) {
  const groupPaths = useMemo(() => new Set(paths(group)), [group]);
  const local = entries.filter(entry => groupPaths.has(entry.path) && !entry.unavailable && !entry.page);
  const last = local.at(-1);
  if (!root && !last) return null;
  const renderPage = (route: FileRoute, entry: Entry) => (
    <Activity key={entry.key} mode={entry.key === active.key ? "visible" : "hidden"}>
      {withParams(entry.params, <route.component />)}
    </Activity>
  );
  const fallback = root && entries.filter(entry => entry.page || entry.unavailable).map(entry => (
    <Activity key={entry.key} mode={entry.key === active.key ? "visible" : "hidden"}>
      {withParams(entry.params, entry.page ?? createElement("Screen", { title: "Page unavailable" },
        createElement("Text", null, "This notification links to a page that is no longer available."),
        createElement("Button", { onPress: back }, "Go back")))}
    </Activity>
  ));
  const content = <>
    {group.pages.flatMap(route => local.filter(entry => entry.path === route.path).map(entry => renderPage(route, entry)))}
    {group.children.map(child => <LayoutBranch key={child.name} group={child} entries={entries} active={active} router={router} />)}
    {fallback}
  </>;
  let page = withParams(last?.params ?? active.params, group.layout ? createElement(group.layout) : content);
  if (provide.layout) page = provide.layout({
    content, group, local, renderPage, fallback, router,
    activePath: root && (active.page || active.unavailable) ? active.path : last?.path ?? active.path,
  } satisfies Layout, page);
  return <Activity mode={root || groupPaths.has(active.path) && !active.page && !active.unavailable ? "visible" : "hidden"}>
    {page}
  </Activity>;
}

export function FileNavigator({ tree, initialDestination }: { tree: FileLayout; initialDestination?: Destination }) {
  const routes = useMemo(() => new Set(paths(tree)), [tree]);
  return <NavigationStack routes={routes} initialDestination={initialDestination} renderEntries={(entries, router) => (
    <LayoutBranch group={tree} entries={entries} active={entries[entries.length - 1]} router={router} root />
  )} />;
}
