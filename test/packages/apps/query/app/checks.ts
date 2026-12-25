import { MutationObserver, QueryClient, QueryObserver } from "@tanstack/query-core";

const client = () => new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 1000 } } });

export const checks = {
  caching: async () => {
    const queries = client();
    let fetches = 0;
    const options = { queryKey: ["user", { id: 1 }], queryFn: async () => ++fetches, staleTime: 10_000 };
    const first = await queries.fetchQuery(options);
    const cached = await queries.fetchQuery(options);
    await queries.invalidateQueries({ queryKey: ["user"] });
    const refetched = await queries.fetchQuery(options);
    queries.setQueryData(options.queryKey, 41);
    const result = [first, cached, refetched, queries.getQueryData(options.queryKey)];
    queries.clear();
    return result;
  },
  observer: async () => {
    const queries = client();
    let count = 0;
    const observer = new QueryObserver(queries, { queryKey: ["n"], queryFn: async () => ++count });
    const seen: string[] = [];
    await new Promise<void>(resolve => {
      const unsubscribe = observer.subscribe(result => {
        seen.push(`${result.status} ${result.fetchStatus} ${result.data}`);
        if (result.data === 2 && result.fetchStatus === "idle") { unsubscribe(); resolve(); }
        else if (result.data === 1 && result.fetchStatus === "idle") void observer.refetch();
      });
    });
    queries.clear();
    return seen;
  },
  retry: async () => {
    const queries = client();
    let attempts = 0;
    const value = await queries.fetchQuery({
      queryKey: ["flaky"], retry: 3, retryDelay: 1,
      queryFn: async () => { if (++attempts < 3) throw new Error("no"); return "yes"; },
    });
    queries.clear();
    return [value, attempts];
  },
  cancel: async () => {
    const queries = client();
    let aborted = false;
    const pending = queries.fetchQuery({
      queryKey: ["slow"],
      queryFn: ({ signal }) => new Promise((resolve, reject) => {
        const handle = setTimeout(resolve, 1000);
        signal.addEventListener("abort", () => { aborted = true; clearTimeout(handle); reject(signal.reason); });
      }),
    }).then(() => "resolved", error => error.constructor.name === "CancelledError" || "revert" in error ? "cancelled" : String(error));
    await queries.cancelQueries({ queryKey: ["slow"] });
    const outcome = await pending;
    queries.clear();
    return [aborted, outcome];
  },
  mutation: async () => {
    const queries = client();
    const events: string[] = [];
    const mutation = new MutationObserver(queries, {
      mutationFn: async (n: number) => n * 2,
      onMutate: n => { events.push(`mutate ${n}`); },
      onSuccess: data => { events.push(`success ${data}`); },
      onSettled: () => { events.push("settled"); },
    });
    const data = await mutation.mutate(4);
    queries.clear();
    return [data, events, mutation.getCurrentResult().isSuccess];
  },
};
