import { Document, Index } from "flexsearch";

export const checks = {
  index: () => {
    const index = new Index({ tokenize: "forward" });
    index.add(1, "John Doe").add(2, "Johnny Cash");
    index.add(3, "the cat sat");
    index.remove(3);
    return [[...index.search("john") as number[]].sort(), index.search("cash john"), index.search("cat"), index.contain(3)];
  },
  document: () => {
    const documents = new Document({ document: { id: "id", index: ["title", "body:text"] } });
    documents.add({ id: 1, title: "hello world", body: { text: "first" } });
    documents.add({ id: 2, title: "goodbye", body: { text: "hello" } });
    return documents.search("hello");
  },
};
