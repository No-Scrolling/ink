import Fuse from "fuse.js";

const books = [
  { title: "Old Man's War", author: { name: "John Scalzi" } },
  { title: "The Lock Artist", author: { name: "Steve Hamilton" } },
  { title: "JavaScript Guide", author: { name: "David Flanagan" } },
  { title: "Crème de la Crème", author: { name: "Zoë" } },
];
const titles = (fuse: Fuse<(typeof books)[number]>, query: string) => fuse.search(query).map(result => result.item.title);

export const checks = {
  fuzzy: () => {
    const fuse = new Fuse(books, { keys: ["title", "author.name"], includeScore: true });
    return [fuse.search("jvascript")[0].item.title, fuse.search("Hamiltn")[0].item.title, fuse.search("qqqqqqqq").length, fuse.search("The Lock Artist")[0].score! < 0.001];
  },
  extended: () => {
    const fuse = new Fuse(books, { keys: ["title"], useExtendedSearch: true });
    return [titles(fuse, '="The Lock Artist"'), titles(fuse, "^Old"), titles(fuse, "Guide$"), titles(fuse, "!a 'Lock")];
  },
  diacritics: () => titles(new Fuse(books, { keys: ["title"], ignoreDiacritics: true, threshold: 0.1 }), "creme de la"),
  changes: () => {
    const fuse = new Fuse(books.slice(0, 1), { keys: ["title"] });
    fuse.add(books[2]);
    fuse.remove(book => book.title.startsWith("Old"));
    return titles(fuse, "guide");
  },
};
