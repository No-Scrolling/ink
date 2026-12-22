import {
  BehaviorSubject, Subject, catchError, combineLatest, concatMap, debounceTime, defer, delay, firstValueFrom, from, interval,
  lastValueFrom, map, filter, mergeMap, of, reduce, retry, shareReplay, switchMap, take, takeUntil, throwError, timer, toArray, Observable,
} from "rxjs";

export const checks = {
  operators: () => lastValueFrom(from([1, 2, 3, 4, 5]).pipe(filter(n => n % 2 === 1), map(n => n * n), toArray())),
  combine: () => {
    const a = new BehaviorSubject(1);
    const b = new BehaviorSubject("x");
    const seen: string[] = [];
    const subscription = combineLatest([a, b]).subscribe(([n, s]) => seen.push(`${n}${s}`));
    a.next(2);
    b.next("y");
    subscription.unsubscribe();
    a.next(3);
    return [seen, a.observed, a.value];
  },
  time: async () => {
    const input = new Subject<string>();
    const debounced = firstValueFrom(input.pipe(debounceTime(10), take(1)));
    input.next("a");
    input.next("ab");
    const ticks = await lastValueFrom(interval(2).pipe(take(4), toArray()));
    const cancelled: number[] = [];
    const latest = await lastValueFrom(of(1, 2, 3).pipe(
      switchMap(n => new Observable<number>(subscriber => {
        const handle = setTimeout(() => { subscriber.next(n); subscriber.complete(); }, 5);
        return () => { clearTimeout(handle); cancelled.push(n); };
      })),
      toArray(),
    ));
    const ordered = await lastValueFrom(of(15, 1).pipe(concatMap(ms => of(ms).pipe(delay(ms))), toArray()));
    const merged = await lastValueFrom(of(100, 1).pipe(mergeMap(ms => timer(ms).pipe(map(() => ms))), toArray()));
    const stopped = await lastValueFrom(interval(1).pipe(takeUntil(timer(30)), reduce(count => count + 1, 0)));
    return [await debounced, ticks, latest, cancelled, ordered, merged, stopped > 0];
  },
  errors: async () => {
    let attempts = 0;
    const flaky = defer(() => (++attempts < 3 ? throwError(() => new Error(`attempt ${attempts}`)) : of("ok")));
    const value = await firstValueFrom(flaky.pipe(retry(2)));
    const caught = await firstValueFrom(throwError(() => new TypeError("bad")).pipe(catchError(error => of(error.name))));
    let subscriptions = 0;
    const shared = defer(() => of(++subscriptions)).pipe(shareReplay(1));
    return [value, attempts, caught, await firstValueFrom(shared), await firstValueFrom(shared)];
  },
};
