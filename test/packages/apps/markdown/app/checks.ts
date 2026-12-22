import MarkdownIt from "markdown-it";

export const checks = {
  blocks: () => new MarkdownIt().render("# Title\n\nHello **world** and `a<b`\n\n- one\n- two\n\n> quoted\n\n```js\nx && y\n```\n"),
  table: () => new MarkdownIt().render("| a | b |\n|:--|--:|\n| 1 | 2 |\n"),
  linkify: () => {
    const markdown = new MarkdownIt({ linkify: true, typographer: true });
    markdown.linkify.set({ fuzzyLink: true });
    return markdown.renderInline('"go" to www.example.com (c) -- &copy;');
  },
  escaping: () => new MarkdownIt().render("<script>x</script> [x](javascript:alert(1))"),
  tokens: () => new MarkdownIt().parse("## a *b*", {}).map(token => [token.type, token.tag, token.nesting]),
};
