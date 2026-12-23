import { configureStore, createAsyncThunk, createEntityAdapter, createListenerMiddleware, createSelector, createSlice } from "@reduxjs/toolkit";

interface Book { id: number; title: string }
const books = createEntityAdapter<Book>({ sortComparer: (a, b) => a.title < b.title ? -1 : 1 });
const load = createAsyncThunk("books/load", async (id: number, { rejectWithValue }) => {
  await null;
  return id < 0 ? rejectWithValue("negative") : [{ id, title: `t${id}` }];
});
const slice = createSlice({
  name: "books",
  initialState: books.getInitialState({ status: "idle" }),
  reducers: { added: books.addOne, renamed: (state, { payload }: { payload: Book }) => { state.entities[payload.id].title = payload.title; } },
  extraReducers: builder => builder
    .addCase(load.pending, state => { state.status = "loading"; })
    .addCase(load.fulfilled, (state, { payload }) => { state.status = "ready"; books.upsertMany(state, payload); })
    .addCase(load.rejected, (state, { payload }) => { state.status = String(payload); }),
});

export const checks = {
  store: async () => {
    const heard: string[] = [], listener = createListenerMiddleware();
    listener.startListening({ actionCreator: slice.actions.added, effect: ({ payload }) => { heard.push(payload.title); } });
    const store = configureStore({ reducer: { books: slice.reducer }, middleware: defaults => defaults().prepend(listener.middleware) });
    store.dispatch(slice.actions.added({ id: 1, title: "z" }));
    store.dispatch(slice.actions.added({ id: 2, title: "a" }));
    const before = store.getState().books;
    store.dispatch(slice.actions.renamed({ id: 1, title: "y" }));
    const waiting = store.dispatch(load(3)), during = store.getState().books.status;
    await waiting;
    const { ids, entities, status } = store.getState().books;
    await store.dispatch(load(-1));
    return [heard, ids, entities[1].title, before.entities[1].title, during, status, store.getState().books.status];
  },
  selectors: () => {
    let runs = 0;
    const sum = createSelector([(state: { a: number; b: number }) => state.a, state => state.b], (a, b) => (runs++, a + b));
    return [sum({ a: 1, b: 2 }), sum({ a: 1, b: 2 }), sum({ a: 2, b: 2 }), runs];
  },
};
