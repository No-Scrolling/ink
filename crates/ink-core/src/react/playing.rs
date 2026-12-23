use super::*;

impl ReactTree {
    pub(super) fn prepare_playing(&mut self, id: usize, props: &Map) -> Result<()> {
        let count = 9 + props.get("artists").and_then(Json::as_array).map_or(0, Vec::len)
            + props.get("actions").and_then(Json::as_array).map_or(0, Vec::len);
        ensure!(count <= 4096, "too many player controls");
        let mut ids = self.playing_ids.remove(&id).unwrap_or_default();
        while ids.len() < count { ids.push(self.native_id()?); }
        self.playing_ids.insert(id, ids);
        Ok(())
    }

    pub(super) fn render_playing(&self, id: usize, host: &HostNode) -> Result<Option<Node>> {
        let props = &host.props;
        let ids = self.playing_ids.get(&id).context("player is not mounted")?;
        let action = |part: usize, name: &'static str, args: Vec<Json>| {
            let mut operation = event_operation(id, name, args);
            operation.event_target = Some((ids[part], name));
            Action::Native { operation: operation.into() }
        };
        let pressable = |part, child: Node, action, long_action, selected| Node {
            identity: NodeIdentity(ids[part]), kind: NodeKind::Pressable {
                children: vec![child], action, long_action, selected, haptic: true, gestures: Default::default(),
            }.into(),
        };
        let icon = |name: &str, size, muted| -> Result<Node> {
            let mask = self.icon(name)?;
            let (key, filled) = icon_reference(name);
            let variants = self.icons.get(key).context("missing icon variants")?;
            let cache = if filled { &variants.filled_bounds } else { &variants.outlined_bounds };
            let bounds = *cache.get_or_init(|| mask.content_bounds());
            Ok(Node { identity: NodeIdentity(0), kind: NodeKind::Icon {
                mask, size, tone: if muted { Tone::Muted } else { Tone::Primary }, bounds,
            }.into() })
        };
        let vertical = |children, gap, align| Node::stack(children, Axis::Vertical, Some(gap), align, Justification::Start);
        let mut content = Vec::new();
        let image = string(props, "image").filter(|image| !image.is_empty());
        if let Some(image) = image {
            let mut node = Node::image(super::super::image_support()?, image_source(image)?, None, false, false, 200.0, 200.0, ImageFit::Cover);
            node.identity = NodeIdentity(ids[8]);
            if let NodeKind::Image { preload, retain_while_loading, .. } = node.kind_mut() {
                *retain_while_loading = true;
                if let Some(images) = props.get("preloadImages").and_then(Json::as_array) {
                    *preload = images.iter().take(2).map(|image| image_source(image.as_str().context("invalid preload image")?)).collect::<Result<_>>()?;
                }
            }
            content.push(vertical(vec![node], 0.0, Alignment::Centre));
        }
        let mut labels = vec![pressable(0, Node { identity: NodeIdentity(ids[4]), kind: NodeKind::PlayingLabel {
            text: string(props, "title").unwrap_or_default().to_owned(), size: 22.0,
        }.into() }, (props.get("onTitlePress") == Some(&Json::Bool(true))).then(|| action(0, "onTitlePress", vec![])), None, false)];
        let artists = props.get("artists").and_then(Json::as_array).context("player requires artists")?;
        for (index, artist) in artists.iter().enumerate() {
            let part = 9 + index;
            labels.push(pressable(part, Node { identity: NodeIdentity(ids[part]), kind: NodeKind::PlayingLabel {
                text: artist.get("name").and_then(Json::as_str).context("artist requires a name")?.to_owned(), size: 14.0,
            }.into() }, (artist.get("interactive") == Some(&Json::Bool(true))).then(|| action(part, "onArtistPress", vec![index.into()])), None, false));
        }
        content.push(vertical(labels, 0.0, Alignment::Centre));
        let position = playback_seconds(props, "position", 1000.0)?;
        let duration = playback_seconds(props, "duration", 1000.0)?;
        let playing = props.get("playing") == Some(&Json::Bool(true));
        let loading = props.get("loading") == Some(&Json::Bool(true));
        let style = match props.get("progress") {
            Some(Json::Bool(false)) => ProgressStyle::Space,
            Some(Json::Array(labels)) => {
                let label = |index: usize| labels.get(index).and_then(Json::as_str).map(str::to_owned).context("progress labels must be two strings");
                ProgressStyle::Labels(Box::new([label(0)?, label(1)?]))
            }
            _ => ProgressStyle::Times,
        };
        content.push(Node { identity: NodeIdentity(id), kind: NodeKind::PlayingProgress {
            position: position.min(duration), duration,
            clock: props.get("clock").and_then(Json::as_u64), speed: playback_speed(props)?,
            playing: playing && !loading && props.get("buffering") != Some(&Json::Bool(true)),
            seek: props.get("onSeek") == Some(&Json::Bool(true)), style,
        }.into() });
        let control = |part, prefix: &str, press, long_press| -> Result<Node> {
            // A hidden control keeps its slot so play and pause stay centred.
            let Some(name) = string(props, &format!("{prefix}Icon")) else { return Ok(vertical(Vec::new(), 0.0, Alignment::Centre)) };
            let disabled = props.get(&format!("{prefix}Disabled")) == Some(&Json::Bool(true));
            Ok(pressable(part, icon(name, 56.0, disabled)?,
                (!disabled).then(|| action(part, press, vec![])),
                (!disabled && props.get(long_press) == Some(&Json::Bool(true))).then(|| action(part, long_press, vec![])), false))
        };
        let transport = vec![
            control(1, "previous", "onPreviousPress", "onPreviousLongPress")?,
            pressable(2, icon(string(props, if playing { "pauseIcon" } else { "playIcon" }).context("missing play icon")?, 56.0, false)?, Some(action(2, "onPlayPause", vec![])), None, false),
            control(3, "next", "onNextPress", "onNextLongPress")?,
        ];
        content.push(Node { identity: NodeIdentity(ids[5]), kind: NodeKind::PlayingTransport { children: transport, loading }.into() });
        let mut actions = Vec::new();
        if let Some(items) = props.get("actions").and_then(Json::as_array) {
            for (index, item) in items.iter().enumerate() {
                let part = 9 + artists.len() + index;
                let child = if let Some(label) = item.get("label").and_then(Json::as_str) {
                    Node::text(label.into(), Some(22.0), TextAlign::Start, None, TextStyle::tabular(true))
                } else { icon(item.get("icon").and_then(Json::as_str).context("action requires a label or icon")?, 44.0, false)? };
                actions.push(pressable(part, child, (item.get("disabled") != Some(&Json::Bool(true))).then(|| action(part, "onActionPress", vec![index.into()])), None,
                    item.get("selected") == Some(&Json::Bool(true))));
            }
        }
        let layout = Node { identity: NodeIdentity(ids[6]), kind: NodeKind::PlayingLayout {
            children: vec![vertical(content, 16.0, Alignment::Stretch), Node { identity: NodeIdentity(ids[7]), kind: NodeKind::PlayingTransport { children: actions, loading: false }.into() }],
            centred: image.is_none(), hide_controls: false, bleed: false,
        }.into() };
        let mut screen = Node::screen(vec![layout], None, false);
        screen.identity = NodeIdentity(id);
        Ok(Some(screen))
    }
}

#[cfg(test)]
#[path = "../../../../test/unit/core-playing.rs"]
mod tests;
