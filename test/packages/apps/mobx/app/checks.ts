import { action, autorun, computed, configure, makeAutoObservable, observable, reaction, runInAction, toJS, when } from "mobx";

configure({ enforceActions: "always" });

class Todos {
  @observable accessor items: { title: string; done: boolean }[] = [];
  computations = 0;
  @computed get remaining() {
    this.computations++;
    return this.items.filter(item => !item.done).length;
  }
  @action add(title: string) {
    this.items.push({ title, done: false });
  }
  finish = action((index: number) => {
    this.items[index].done = true;
  });
}

class Base {
  count = 0;
  constructor() {
    makeAutoObservable(this);
  }
  get double() { return this.count * 2; }
  increment() { this.count++; }
}

export const checks = {
  decorators: () => {
    const todos = new Todos();
    const seen: number[] = [];
    const dispose = autorun(() => seen.push(todos.remaining));
    todos.add("a");
    todos.add("b");
    const { finish } = todos;
    finish(0);
    runInAction(() => { todos.add("c"); todos.items[1].done = true; });
    dispose();
    todos.add("d");
    return [seen, todos.computations, toJS(todos.items).map(item => item.title).join("")];
  },
  auto: async () => {
    const base = new Base();
    const changes: string[] = [];
    reaction(() => base.double, (value, previous) => changes.push(`${previous}>${value}`));
    const reached = when(() => base.count === 2).then(() => "reached");
    base.increment();
    base.increment();
    return [changes, await reached];
  },
  collections: () => {
    const map = observable.map<string, number>();
    const set = observable.set<number>();
    let runs = 0;
    autorun(() => { runs++; void [map.get("a"), set.size]; });
    runInAction(() => { map.set("a", 1); set.add(1); set.add(2); });
    runInAction(() => map.set("b", 2));
    return [runs, [...map.keys()], [...set]];
  },
};
