//! Reads Android's font configuration. Linking a general XML parser into every app for this one
//! system file costs more than the rest of font selection.

pub(super) struct Element<'a> {
    pub(super) name: &'a str,
    attributes: Vec<(&'a str, String)>,
    pub(super) children: Vec<Element<'a>>,
    /// The element's own character data, without that of its children.
    pub(super) text: String,
}

impl Element<'_> {
    pub(super) fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.iter().find(|(known, _)| *known == name).map(|(_, value)| value.as_str())
    }
}

/// The root element, or nothing if the document is not well formed.
pub(super) fn parse(xml: &str) -> Option<Element<'_>> {
    let mut open: Vec<Element> = Vec::new();
    let mut root = None;
    let mut rest = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.split_once("-->")?.1;
        } else if let Some(after) = rest.strip_prefix("<?") {
            rest = after.split_once("?>")?.1;
        } else if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let (text, after) = after.split_once("]]>")?;
            open.last_mut()?.text.push_str(text);
            rest = after;
        } else if let Some(after) = rest.strip_prefix("</") {
            let (name, after) = after.split_once('>')?;
            let element = open.pop().filter(|element| element.name == name.trim_end())?;
            close(element, &mut open, &mut root)?;
            rest = after;
        } else if let Some(after) = rest.strip_prefix('<') {
            let (element, empty, after) = start_tag(after)?;
            if root.is_some() {
                return None;
            }
            if empty {
                close(element, &mut open, &mut root)?;
            } else {
                open.push(element);
            }
            rest = after;
        } else {
            let (text, after) = rest.split_at(rest.find('<').unwrap_or(rest.len()));
            match open.last_mut() {
                Some(element) => unescape(text, &mut element.text)?,
                None if text.trim().is_empty() => {}
                None => return None,
            }
            rest = after;
        }
    }
    if open.is_empty() { root } else { None }
}

fn close<'a>(element: Element<'a>, open: &mut [Element<'a>], root: &mut Option<Element<'a>>) -> Option<()> {
    match open.last_mut() {
        Some(parent) => parent.children.push(element),
        None if root.is_none() => *root = Some(element),
        None => return None,
    }
    Some(())
}

/// The element which starts `source`, whether it closes itself, and what follows its tag.
fn start_tag(source: &str) -> Option<(Element<'_>, bool, &str)> {
    let (name, mut rest) = source.split_at(source.find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')?);
    // A name cannot start with `!`, so this also rejects document type definitions.
    if name.is_empty() || name.starts_with('!') || name.contains('<') {
        return None;
    }
    let mut element = Element { name, attributes: Vec::new(), children: Vec::new(), text: String::new() };
    loop {
        let trimmed = rest.trim_ascii_start();
        if let Some(after) = trimmed.strip_prefix("/>") {
            return Some((element, true, after));
        }
        if let Some(after) = trimmed.strip_prefix('>') {
            return Some((element, false, after));
        }
        // Attributes are separated from the name and from each other.
        if trimmed.len() == rest.len() {
            return None;
        }
        let (name, after) = trimmed.split_once('=')?;
        let name = name.trim_ascii_end();
        if name.is_empty() || name.contains(['<', '>', '/', '"', '\'', ' ']) || element.attribute(name).is_some() {
            return None;
        }
        let after = after.trim_ascii_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, after) = after[1..].split_once(quote)?;
        let mut decoded = String::new();
        if value.contains('<') {
            return None;
        }
        unescape(value, &mut decoded)?;
        element.attributes.push((name, decoded));
        rest = after;
    }
}

fn unescape(mut text: &str, into: &mut String) -> Option<()> {
    while let Some((plain, after)) = text.split_once('&') {
        into.push_str(plain);
        let (entity, after) = after.split_once(';')?;
        into.push(match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let number = entity.strip_prefix('#')?;
                let (digits, radix) = match number.strip_prefix('x') {
                    Some(hex) => (hex, 16),
                    None => (number, 10),
                };
                char::from_u32(u32::from_str_radix(digits, radix).ok()?)?
            }
        });
        text = after;
    }
    into.push_str(text);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_keep_their_own_text_and_attributes() {
        let root = parse(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!-- <family> -->\n\
             <familyset version='23'>\n <family name = \"a&amp;b\" lang=\"und-Zsye,und-Zsym\">\n\
             <font weight=\"400\">One<!-- note -->.ttf<axis tag=\"wght\"/></font></family >\n</familyset>\n",
        )
        .unwrap();
        assert_eq!((root.name, root.attribute("version")), ("familyset", Some("23")));
        let [family] = &root.children[..] else { panic!("one family") };
        assert_eq!(family.attribute("name"), Some("a&b"));
        assert_eq!(family.attribute("lang"), Some("und-Zsye,und-Zsym"));
        let font = &family.children[0];
        assert_eq!(font.text.trim(), "One.ttf");
        assert_eq!(font.children[0].attribute("tag"), Some("wght"));
    }

    #[test]
    fn malformed_documents_are_rejected() {
        for xml in [
            "", "<a>", "<a></b>", "<a/><b/>", "text<a/>", "<a b=c/>", "<a b=\"c\"d=\"e\"/>",
            "<a b=\"1\" b=\"2\"/>", "<a>&unknown;</a>", "<!DOCTYPE a><a/>", "<a><!-- </a>",
        ] {
            assert!(parse(xml).is_none(), "{xml:?}");
        }
    }
}
