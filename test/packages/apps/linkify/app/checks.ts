import { LinkifyIt } from "linkify-it";

// Links without a scheme are off by default.
const linkify = new LinkifyIt({ fuzzyLink: true });
const links = (text: string) => (linkify.match(text) ?? []).map(match => [match.raw, match.url, match.index]);

export const checks = {
  links: () => links("See www.example.com/a?q=1, mail me@example.org and http://a.co/(b)!"),
  wide: () => links("见 https://example.jp/テスト。（http://пример.рф）"),
  none: () => [linkify.test("no links here"), linkify.test("a.b"), links("file.txt v1.2")],
  schemas: () => new LinkifyIt()
    .add("git:", { validate: (text: string, position: number) => /^\/\/[^\s]+/.exec(text.slice(position))?.[0].length ?? 0 })
    .match("clone git://host/repo.git now")?.[0].url,
};
