use super::*;

impl ReactTree {
    pub(super) fn render_row(&self, id: usize, props: &Props) -> Result<Node> {
        let title = string(props, prop!("title")).context("Row requires a title")?;
        let max_lines = props.get(prop!("titleMaxLines")).filter(|value| !value.is_null()).map(|value| {
            value.as_u64().and_then(|value| u32::try_from(value).ok()).context("invalid titleMaxLines")
        }).transpose()?;
        let icon = |name: &str, size| -> Result<Node> {
            Ok(Node { identity: NodeIdentity(0), kind: NodeKind::Icon { mask: self.icon(name)?, size, tone: Tone::Primary, bounds: None }.into() })
        };
        let mut content = vec![if let Some(name) = string(props, prop!("titleIcon")) {
            Node { identity: NodeIdentity(0), kind: NodeKind::RowTitle { support: super::super::included(supported!("row"))?, text: title.into(), size: 26.0, max_lines,
                children: vec![icon(name, 26.0)?] }.into() }
        } else { Node::text(title.into(), Some(26.0), TextAlign::Start, max_lines, TextStyle::default()) }];
        let mut subtitle = Vec::new();
        if let Some(name) = string(props, prop!("subtitleIcon")) { subtitle.push(icon(name, 16.0)?); }
        if let Some(text) = string(props, prop!("subtitle")) { subtitle.push(Node::text(text.into(), Some(16.0), TextAlign::Start, Some(1), TextStyle::tabular(true))); }
        if !subtitle.is_empty() { content.push(Node::stack(subtitle, Axis::Horizontal, Some(6.0), Alignment::Centre, Justification::Start)); }
        let mut children = Vec::new();
        let image = string(props, prop!("image"));
        if let Some(src) = image { children.push(Node::image(super::super::image_support()?, image_source(src)?, None, false, false, 50.0, 50.0, ImageFit::Cover)); }
        children.push(Node::stack(content, Axis::Vertical, Some(0.0), Alignment::Start, Justification::Start));
        Ok(Node { identity: NodeIdentity(id), kind: NodeKind::Row { support: super::super::included(supported!("row"))?, children, has_image: image.is_some(),
            selected: props.flag(prop!("selected"), false),
            action: handler(id, props, prop!("onPress")),
            long_action: handler(id, props, prop!("onLongPress")),
        }.into() })
    }

    pub(super) fn render_avatar(&self, id: usize, props: &Props) -> Result<Node> {
        let src = string(props, prop!("src")).unwrap_or_default();
        let fallback = super::super::ImageAsset::new(super::super::included(supported!("avatar"))?, u64::MAX - 1, 256, 256, include_bytes!("../avatar.rgba.zlib"));
        let source = if src.is_empty() { ImageSource::Asset(fallback.clone()) } else { image_source(src)? };
        let mut image = Node::image(super::super::image_support()?, source, Some(fallback), false, false, 72.0, 72.0, ImageFit::Cover);
        // Image retention and zoom state use the containing host's stable identity.
        image.identity = NodeIdentity(id);
        if let NodeKind::Image { avatar, .. } = image.kind_mut() { *avatar = Some(props.flag(prop!("unread"), false)); }
        Ok(Node { identity: NodeIdentity(id), kind: NodeKind::Pressable { children: vec![image], selected: false, haptic: true, gestures: Default::default(),
            action: handler(id, props, prop!("onPress")),
            long_action: handler(id, props, prop!("onLongPress")),
        }.into() })
    }
}
