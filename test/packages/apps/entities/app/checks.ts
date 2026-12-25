import { decodeHTML, decodeHTMLAttribute, decodeXML, encodeHTML, escapeUTF8 } from "entities";

export const checks = {
  decode: () => [
    decodeHTML("&amp;lt; &copy; &#x1F600; &notin; &nGg; &amp &ampx"),
    decodeHTMLAttribute("&ampx &amp="),
    decodeHTML("&#128;&#0;&#xD800;"),
    decodeXML("&apos;&#65;&lt;&copy;"),
  ],
  encode: () => [escapeUTF8(`<a href="x">&'é</a>`), encodeHTML("é©<😀")],
};
