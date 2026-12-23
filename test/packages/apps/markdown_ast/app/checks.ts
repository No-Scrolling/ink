import { toString } from "mdast-util-to-string";
import remarkParse from "remark-parse";
import { micromark } from "micromark";
import { unified } from "unified";

export const checks = {
  // Examples 1, 14, 328, 350, 482 and 25 of CommonMark 0.31.2.
  html: () => ["\tfoo\tbaz\t\tbim\n", "+++\n", "`foo`\n", "*foo bar*\n", "[link](/uri \"title\")\n", "&nbsp; &amp; &copy; &AElig; &Dcaron;\n"].map(each => micromark(each)),
  tree: () => {
    const tree = unified().use(remarkParse).parse("# Title *here*\n\n- one\n- two\n");
    const [heading, list] = tree.children;
    return [tree.children.map(each => each.type), toString(heading), list.type === "list" && list.children.map(each => toString(each)), heading.position!.end.column];
  },
};
