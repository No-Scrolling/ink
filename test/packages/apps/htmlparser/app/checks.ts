import { DomUtils, Parser, parseDocument } from "htmlparser2";

export const checks = {
  events: () => {
    const events: string[] = [];
    const parser = new Parser({
      onopentag: (name, attributes) => events.push(`<${name} ${JSON.stringify(attributes)}>`),
      ontext: text => events.push(text),
      onclosetag: name => events.push(`</${name}>`),
      oncomment: text => events.push(`!${text}`),
    });
    // Split inside a tag, an entity and a surrogate pair.
    for (const chunk of ['<DIV Class="a &am', 'p; b">x \ud83d', '\ude00<br><!--c-->', "</di", "v>"]) parser.write(chunk);
    parser.end();
    return events.join("");
  },
  tree: () => {
    const document = parseDocument("<ul><li>a<li>b &lt; c</ul><p>d");
    const items = DomUtils.getElementsByTagName("li", document);
    return [items.length, items.map(item => DomUtils.textContent(item)), DomUtils.getOuterHTML(document)];
  },
};
