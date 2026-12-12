#[cfg(feature = "ui-lists")]
use std::collections::HashSet;
use std::{
    collections::HashMap,
    num::NonZeroUsize,
    sync::{Arc, OnceLock},
};

use rustc_hash::{FxHashMap, FxHashSet};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use crate::ReactIcon;
use serde_json::{Map, Value as Json, json};

use super::{
    Action, Alignment, Axis, CaptureKind, ControllerId, Engine, ImageFit, ImageLoading, ImageSource,
    FontWeight, Justification, Mask, NativeOperation, Node, NodeIdentity, NodeKind, Tab,
    TextAlign, TextStyle, Tone,
};

#[cfg(feature = "camera")]
use super::CameraPreviewKind;
#[cfg(any(feature = "ui-playing", feature = "video"))]
use super::ProgressStyle;
#[cfg(feature = "text-input")]
use super::{StateId, StateValue, TextInputAction};

pub use ink_protocol::ReactCommit;
use ink_protocol::{HostKind, Operation};
#[cfg(feature = "ui-lists")]
mod native_list;
#[cfg(feature = "ui-lists")]
use native_list::{NativeList, RowEvent};
#[cfg(feature = "ui-playing")]
mod playing;
#[cfg(feature = "ui-messages")]
mod message;
mod row;
mod live;

#[cfg(feature = "ui-lists")]
#[derive(Clone, PartialEq)]
struct ListProps {
    props: Map<String, Json>,
    rows: super::list::ListRows,
}

#[cfg(feature = "ui-lists")]
impl ListProps {
    fn new(mut props: Map<String, Json>, previous: Option<&Self>) -> Result<Self> {
        use super::list::ListRows;
        let rows = if let Some(total) = props.get("windowTotal") {
            let total = total.as_u64().context("List requires a window size")?;
            let start = props.get("start").and_then(Json::as_u64).context("List requires start")?;
            let keys: Vec<String> = serde_json::from_value(props.remove("keys").context("List requires window keys")?)?;
            ensure!(total <= 1_000_000 && start <= total && keys.len() as u64 <= total - start, "invalid List window");
            ensure!(keys.iter().collect::<HashSet<_>>().len() == keys.len(), "List keys must be unique");
            ListRows::Window { total: total as usize, start: start as usize, keys: keys.into() }
        } else if !props.contains_key("keys") && !props.contains_key("contentVersions") {
            let previous = previous.context("List requires keys and contentVersions")?;
            ensure!(props.get("revision") == previous.props.get("revision"), "List metadata revision changed without keys");
            ensure!(matches!(previous.rows, ListRows::React { .. }), "List requires window metadata");
            previous.rows.clone()
        } else {
            let keys: Vec<String> = serde_json::from_value(props.remove("keys").context("List requires keys")?)?;
            let content_versions: Vec<u64> = serde_json::from_value(props.remove("contentVersions").context("List requires contentVersions")?)?;
            ensure!(keys.len() <= 1_000_000 && keys.len() == content_versions.len(), "invalid List metadata length");
            ensure!(keys.iter().collect::<HashSet<_>>().len() == keys.len(), "List keys must be unique");
            ListRows::React { keys: keys.into(), versions: content_versions.into() }
        };
        Ok(Self { props, rows })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum TextPress { None, Event, Live }

impl TextPress {
    fn action(self, id: usize) -> Option<Action> {
        match self {
            Self::None => None,
            Self::Event => Some(event(id, "onPress", vec![])),
            Self::Live => Some(Action::Live { id }),
        }
    }
}

#[derive(Clone, PartialEq)]
enum HostProps {
    RawText(super::SmolStr),
    Text {
        text: super::SmolStr,
        on_press: TextPress,
        width: Option<f32>,
        size: Option<f32>,
        align: TextAlign,
        max_lines: Option<u32>,
        style: TextStyle,
        strikethrough: bool,
        line_height: Option<f32>,
        scroll: bool,
        /// Whether `onDoubleTap` and `onSwipe` are set, which make the whole block pressable.
        double_tap: bool,
        swipe: bool,
        long_press: bool,
    },
    #[cfg(feature = "ui-lists")]
    List(Box<ListProps>),
    CanvasPath(CanvasPathProps),
    Other(Map<String, Json>),
}

#[derive(Clone)]
struct CanvasPathProps {
    points: Arc<[[f32; 2]]>,
    // Retain every field of a delta even if an invalid style prevents presenting it.
    width: Option<f32>,
    colour: Option<super::Colour>,
}

#[derive(Debug)]
pub enum InvalidCanvasPathStyle {
    Width,
    Stroke,
}

impl std::fmt::Display for InvalidCanvasPathStyle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Width => "invalid strokeWidth",
            Self::Stroke => "stroke must be a #RRGGBB colour",
        })
    }
}

impl std::error::Error for InvalidCanvasPathStyle {}

impl PartialEq for CanvasPathProps {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width && self.colour == other.colour
            && (Arc::ptr_eq(&self.points, &other.points) || self.points == other.points)
    }
}

impl CanvasPathProps {
    fn new(
        points: Option<Arc<[[f32; 2]]>>,
        props: Map<String, Json>,
        previous: Option<&Self>,
    ) -> Result<Self> {
        let points = points.or_else(|| previous.map(|path| path.points.clone()))
            .context("CanvasPath requires points")?;
        let props = HostProps::Other(props);
        let width = if props.get("strokeWidth").is_some() {
            number(&props, "strokeWidth").ok().flatten()
        } else {
            previous.map_or(Some(1.0), |path| path.width)
        };
        let colour = if props.get("stroke").is_some() {
            canvas_colour(&props, "stroke").ok().flatten()
        } else {
            previous.map_or(Some(super::Colour::WHITE), |path| path.colour)
        };
        Ok(Self { points, width, colour })
    }
}

impl Default for HostProps {
    fn default() -> Self {
        Self::Other(Map::new())
    }
}

impl HostProps {
    fn label(text: super::SmolStr, style: u32) -> Self {
        let size = style & 255;
        let width = (style >> 8) & 4095;
        let lines = (style >> 20) & 255;
        Self::Text {
            text,
            size: (size != 0).then_some(size as f32),
            width: (width != 0).then_some(width as f32),
            max_lines: (lines != 0).then_some(lines),
            style: TextStyle::tabular(style & (1 << 28) != 0),
            align: TextAlign::Start,
            line_height: None,
            on_press: TextPress::None,
            strikethrough: false,
            scroll: false,
            double_tap: false,
            swipe: false,
            long_press: false,
        }
    }

    fn new(kind: HostKind, mut props: Map<String, Json>) -> Result<Self> {
        #[cfg(feature = "ui-lists")]
        if kind == HostKind::List {
            return Ok(Self::List(Box::new(ListProps::new(props, None)?)));
        }
        if kind == HostKind::RawText {
            let Some(Json::String(text)) = props.remove("text") else {
                bail!("invalid React text");
            };
            return Ok(Self::RawText(text.into()));
        }
        if kind == HostKind::CanvasPath {
            let Some(Json::Array(coordinates)) = props.remove("points") else {
                bail!("CanvasPath requires points");
            };
            let (pairs, rest) = coordinates.as_chunks::<2>();
            ensure!(rest.is_empty(), "CanvasPath points must be x, y pairs");
            let points = pairs.iter().map(|[x, y]| {
                let coordinate = |value: &Json| value.as_f64().map(|n| n as f32)
                    .filter(|n| n.is_finite()).context("CanvasPath points must be finite numbers");
                Ok([coordinate(x)?, coordinate(y)?])
            }).collect::<Result<Vec<_>>>()?;
            return Ok(Self::CanvasPath(CanvasPathProps::new(Some(points.into()), props, None)?));
        }
        let props = Self::Other(props);
        if kind == HostKind::Text {
            let align = match string(&props, "align").unwrap_or("start") {
                "start" => TextAlign::Start,
                "center" => TextAlign::Centre,
                "end" => TextAlign::End,
                "justify" => TextAlign::Justify,
                value => bail!("unsupported text alignment {value}"),
            };
            let weight = match string(&props, "weight") {
                None => FontWeight::Regular,
                Some(value) => FontWeight::from_name(value).with_context(|| format!("unsupported text weight {value}"))?,
            };
            let max_lines = props
                .get("maxLines")
                .map(|value| {
                    value
                        .as_u64()
                        .and_then(|value| u32::try_from(value).ok())
                        .context("invalid maxLines")
                })
                .transpose()?;
            return Ok(Self::Text {
                text: string(&props, "text").unwrap_or("").into(),
                on_press: if props.get("inkAction").is_some() {
                    TextPress::Live
                } else if props.get("onPress") == Some(&Json::Bool(true)) {
                    TextPress::Event
                } else {
                    TextPress::None
                },
                width: number(&props, "width")?,
                size: number(&props, "size")?,
                align,
                max_lines,
                style: TextStyle {
                    weight,
                    tabular_numbers: props.get("tabularNumbers") == Some(&Json::Bool(true)),
                    letter_spacing: number(&props, "letterSpacing")?.unwrap_or_default(),
                },
                strikethrough: props.get("strikethrough") == Some(&Json::Bool(true)),
                line_height: number(&props, "lineHeight")?,
                scroll: props.get("scroll") == Some(&Json::Bool(true)),
                double_tap: props.get("onDoubleTap") == Some(&Json::Bool(true)),
                swipe: props.get("onSwipe") == Some(&Json::Bool(true)),
                long_press: props.get("onLongPress") == Some(&Json::Bool(true)),
            });
        }
        Ok(props)
    }

    fn object(&self) -> Option<&Map<String, Json>> {
        match self {
            Self::Other(props) => Some(props),
            #[cfg(feature = "ui-lists")]
            Self::List(list) => Some(&list.props),
            _ => None,
        }
    }

    fn get(&self, key: &str) -> Option<&Json> {
        self.object()?.get(key)
    }
}

#[derive(Clone, Default)]
struct HostNode {
    kind: HostKind,
    props: HostProps,
    children: HostChildren,
    parent: Option<usize>,
    siblings: Siblings,
    hidden: bool,
}

#[derive(Clone, Default)]
struct HostChildren {
    // The synthetic root (0) is never a child, so each optional link fits in one word.
    first: Option<NonZeroUsize>,
    last: Option<NonZeroUsize>,
    len: usize,
}

#[derive(Clone, Copy, Default)]
struct Siblings {
    previous: Option<NonZeroUsize>,
    next: Option<NonZeroUsize>,
}

#[cfg(feature = "ui-lists")]
#[derive(Clone, Copy, PartialEq)]
enum ListWindow {
    Anchor(u64),
    Rows(usize, usize, u64),
}

#[derive(Clone)]
pub struct ReactTree {
    nodes: FxHashMap<usize, HostNode>,
    scene_outdated: bool,
    live: live::LiveValues,
    icons: HashMap<String, IconVariants>,
    #[cfg(feature = "text-input")]
    inputs: FxHashMap<usize, InputBinding>,
    #[cfg(feature = "text-input")]
    free_input_states: Vec<StateId>,
    active_screen: Option<usize>,
    scroll_positions: FxHashMap<usize, f32>,
    pending_scroll_to_end: FxHashSet<usize>,
    pending_dismiss_keyboard: FxHashSet<usize>,
    #[cfg(feature = "ui-lists")]
    list_windows: FxHashMap<usize, ListWindow>,
    #[cfg(feature = "ui-lists")]
    native_lists: FxHashMap<usize, NativeList>,
    #[cfg(feature = "ui-lists")]
    list_pagination: FxHashMap<usize, super::list::ListPagination>,
    #[cfg(feature = "ui-lists")]
    native_events: FxHashMap<usize, RowEvent>,
    #[cfg(any(feature = "ui-lists", feature = "ui-playing", feature = "ui-messages"))]
    next_native_id: usize,
    #[cfg(feature = "ui-playing")]
    playing_ids: FxHashMap<usize, Vec<usize>>,
    #[cfg(feature = "ui-messages")]
    message_ids: FxHashMap<usize, Vec<usize>>,
}

#[derive(Clone, Default)]
struct IconVariants {
    outlined: Option<Mask>,
    filled: Option<Mask>,
    outlined_bounds: OnceLock<Option<crate::Rect>>,
    filled_bounds: OnceLock<Option<crate::Rect>>,
}

#[cfg(feature = "text-input")]
#[derive(Clone)]
struct InputBinding {
    state: StateId,
    value: String,
    event_count: u64,
}

impl Default for ReactTree {
    fn default() -> Self {
        Self {
            nodes: [(0, HostNode::default())].into_iter().collect(),
            scene_outdated: false,
            live: live::LiveValues::default(),
            icons: HashMap::new(),
            #[cfg(feature = "text-input")]
            inputs: FxHashMap::default(),
            #[cfg(feature = "text-input")]
            free_input_states: Vec::new(),
            active_screen: None,
            scroll_positions: FxHashMap::default(),
            pending_scroll_to_end: FxHashSet::default(),
            pending_dismiss_keyboard: FxHashSet::default(),
            #[cfg(feature = "ui-lists")]
            list_windows: FxHashMap::default(),
            #[cfg(feature = "ui-lists")]
            native_lists: FxHashMap::default(),
            #[cfg(feature = "ui-lists")]
            list_pagination: FxHashMap::default(),
            #[cfg(feature = "ui-lists")]
            native_events: FxHashMap::default(),
            #[cfg(any(feature = "ui-lists", feature = "ui-playing", feature = "ui-messages"))]
            next_native_id: usize::MAX,
            #[cfg(feature = "ui-playing")]
            playing_ids: FxHashMap::default(),
            #[cfg(feature = "ui-messages")]
            message_ids: FxHashMap::default(),
        }
    }
}

impl ReactTree {
    #[cfg(not(feature = "text-input"))]
    fn sync_inputs(&mut self, _engine: &mut Engine) -> Result<()> { Ok(()) }

    #[cfg(not(feature = "text-input"))]
    pub fn input_events(&mut self, _engine: &Engine) -> Vec<Json> { vec![] }

    #[cfg(not(feature = "text-input"))]
    pub fn submit_event(&self, _engine: &Engine) -> Option<Json> { None }

    #[cfg(any(feature = "ui-lists", feature = "ui-playing", feature = "ui-messages"))]
    pub(super) fn native_id(&mut self) -> Result<usize> {
        // Native identifiers count down from the top of usize; JavaScript's count up from 1.
        // 32-bit builds (browsers) keep the upper half for native nodes.
        const FLOOR: u64 = if usize::BITS == 64 { 9_007_199_254_740_991 } else { 1 << (usize::BITS - 1) };
        ensure!(self.next_native_id as u64 > FLOOR, "native identifiers exhausted");
        let id = self.next_native_id;
        self.next_native_id -= 1;
        Ok(id)
    }


    #[cfg(not(feature = "ui-lists"))]
    pub fn route_native_message(&self, message: String) -> Result<String> { Ok(message) }

    #[cfg(not(feature = "ui-lists"))]
    pub fn scroll_pending(&self, _engine: &Engine) -> bool { false }

    pub fn viewport_events(&mut self, engine: &mut Engine) -> Result<Vec<Json>> {
        if !engine.pending_live.is_empty() {
            self.apply(ReactCommit(Vec::new()), engine)?;
        }
        #[cfg(feature = "ui-lists")]
        return self.list_events(engine);
        #[cfg(not(feature = "ui-lists"))]
        Ok(vec![])
    }

    #[cfg(not(feature = "ui-lists"))]
    pub fn refresh_native_lists(&mut self, _engine: &mut Engine) -> Result<()> { Ok(()) }

    #[cfg(all(feature = "perf", not(feature = "ui-lists")))]
    fn native_list_storage_diagnostics(&self) -> Json { json!({}) }

    #[cfg(feature = "perf")]
    pub fn memory_diagnostics(&self) -> Json {
        let mut raw_text_nodes = 0;
        let mut raw_text_bytes = 0;
        let mut text_nodes = 0;
        let mut inline_text_bytes = 0;
        let mut other_property_nodes = 0;
        for (id, node) in &self.nodes {
            if *id == 0 {
                continue;
            }
            match &node.props {
                HostProps::RawText(text) => {
                    raw_text_nodes += 1;
                    raw_text_bytes += text.len();
                }
                HostProps::Text { text, .. } => {
                    text_nodes += 1;
                    inline_text_bytes += text.len();
                }
                HostProps::Other(_) | HostProps::CanvasPath(_) => other_property_nodes += 1,
                #[cfg(feature = "ui-lists")]
                HostProps::List(_) => other_property_nodes += 1,
            }
        }
        json!({
            "host_nodes": self.nodes.len().saturating_sub(1),
            "native_list_storage": self.native_list_storage_diagnostics(),
            "host_node_inline_bytes": self.nodes.len().saturating_sub(1) * size_of::<HostNode>(),
            "raw_text_nodes": raw_text_nodes,
            "raw_text_bytes": raw_text_bytes,
            "text_nodes": text_nodes,
            "inline_text_bytes": inline_text_bytes,
            "other_property_nodes": other_property_nodes,
            "child_id_capacity_bytes": 0,
        })
    }

    pub fn with_icons(bytes: &[u8]) -> Result<Self> {
        let mut tree = Self::default();
        ReactIcon::visit(bytes, |name, filled, id, width, height, pixels| {
            let variants = tree.icons.entry(name.to_owned()).or_default();
            let slot = if filled {
                &mut variants.filled
            } else {
                &mut variants.outlined
            };
            ensure!(slot.is_none(), "duplicate icon asset");
            *slot = Some(Mask::cropped(id, width, height, pixels));
            Ok(())
        })?;
        Ok(tree)
    }

    fn icon(&self, reference: &str) -> Result<Mask> {
        let (name, filled) = icon_reference(reference);
        self.icons.get(name).and_then(|variants| {
            if filled { variants.filled.as_ref() } else { variants.outlined.as_ref() }
        }).cloned()
            .with_context(|| format!("icon {name:?} was not bundled; import its reference from ink/icons"))
    }

    pub fn apply(&mut self, ReactCommit(operations): ReactCommit, engine: &mut Engine) -> Result<()> {
        #[cfg(feature = "ui-lists")]
        let operations = self.expand_native_lists(operations, engine)?;
        let structural = operations
            .iter()
            .any(|operation| !matches!(operation, Operation::Update { .. } | Operation::Text { .. } | Operation::Live { .. } | Operation::LiveStep { .. }
                | Operation::Label { create: false, .. } | Operation::CanvasPath { create: false, .. }));
        let target_count = operations.iter().map(|operation| match operation {
            Operation::Text { ids, .. } => ids.len(),
            Operation::Update { .. } | Operation::Label { create: false, .. } | Operation::CanvasPath { create: false, .. } => 1,
            _ => 0,
        }).sum();
        let mut targets = FxHashSet::with_capacity_and_hasher(target_count, Default::default());
        for button in engine.pending_live.drain(..) {
            self.step_live(button, &mut targets)?;
        }
        let mut inputs_changed = structural;
        for operation in operations {
            match operation {
                Operation::CollectionRows { .. } => bail!("collection rows require a native list"),
                Operation::LiveStep { id, step } => self.tick_live(id, step, &mut targets)?,
                Operation::Live { id, value } => self.publish_live(id, value, &mut targets)?,
                Operation::Create { id, r#type, mut props } => {
                    self.validate_create(id, r#type)?;
                    if matches!(r#type, HostKind::Text | HostKind::Button) { self.live.bind(id, &mut props)?; }
                    #[cfg(feature = "ui-playing")]
                    if r#type == HostKind::PlayingScreen { self.prepare_playing(id, &props)?; }
                    #[cfg(feature = "ui-messages")]
                    if r#type == HostKind::MessageContent { self.prepare_message(id, &props)?; }
                    self.nodes.insert(
                        id,
                        HostNode {
                            kind: r#type,
                            props: HostProps::new(r#type, props)?,
                            ..HostNode::default()
                        },
                    );
                }
                Operation::Label { id, create, text, style } => {
                    let props = HostProps::label(text, style);
                    if create {
                        self.validate_create(id, HostKind::Text)?;
                        self.nodes.insert(id, HostNode { kind: HostKind::Text, props, ..HostNode::default() });
                    } else {
                        ensure!(self.node(id)?.kind == HostKind::Text, "label update requires a Text node");
                        self.live.remove(id);
                        let node = self.node_mut(id)?;
                        if node.props == props { continue; }
                        node.props = props;
                        targets.insert(self.update_target(id)?);
                    }
                }
                Operation::CanvasPath { id, create, points, props } => {
                    if create {
                        self.validate_create(id, HostKind::CanvasPath)?;
                        self.nodes.insert(id, HostNode {
                            kind: HostKind::CanvasPath,
                            props: HostProps::CanvasPath(CanvasPathProps::new(points, props, None)?),
                            ..HostNode::default()
                        });
                    } else {
                        let node = self.node_mut(id)?;
                        let HostProps::CanvasPath(previous) = &node.props else {
                            bail!("CanvasPath update requires a CanvasPath node");
                        };
                        let next = CanvasPathProps::new(points, props, Some(previous))?;
                        if *previous == next { continue; }
                        node.props = HostProps::CanvasPath(next);
                        targets.insert(self.update_target(id)?);
                    }
                }
                Operation::Update { id, mut props } => {
                    if matches!(self.node(id)?.kind, HostKind::Text | HostKind::Button) { self.live.bind(id, &mut props)?; }
                    #[cfg(feature = "ui-lists")]
                    let native_list = self.native_lists.contains_key(&id);
                    #[cfg(not(feature = "ui-lists"))]
                    let native_list = false;
                    #[cfg(feature = "ui-playing")]
                    if self.node(id)?.kind == HostKind::PlayingScreen { self.prepare_playing(id, &props)?; }
                    #[cfg(feature = "ui-messages")]
                    if self.node(id)?.kind == HostKind::MessageContent { self.prepare_message(id, &props)?; }
                    let node = self.node_mut(id)?;
                    inputs_changed |= node.kind == HostKind::TextInput;
                    let dismiss_keyboard = node.kind == HostKind::Screen && props.get("dismissKeyboard").is_some()
                        && props.get("dismissKeyboard") != node.props.get("dismissKeyboard");
                    let scroll_to_end = node.kind == HostKind::Screen && props.get("scrollToEnd").is_some()
                        && props.get("scrollToEnd") != node.props.get("scrollToEnd");
                    let next = match &node.props {
                        #[cfg(feature = "ui-lists")]
                        HostProps::List(previous) => HostProps::List(Box::new(ListProps::new(props, Some(previous))?)),
                        _ => HostProps::new(node.kind, props)?,
                    };
                    if node.props == next && !native_list { continue; }
                    node.props = next;
                    if dismiss_keyboard { self.pending_dismiss_keyboard.insert(id); }
                    if scroll_to_end { self.pending_scroll_to_end.insert(id); }
                    targets.insert(self.update_target(id)?);
                }
                Operation::Text { ids, values } => {
                    ensure!(ids.len() == values.len(), "text update length mismatch");
                    for (id, text) in ids.into_iter().zip(values) {
                        let node = self.node_mut(id)?;
                        match &mut node.props {
                            HostProps::RawText(value) | HostProps::Text { text: value, .. } => {
                                if value == &text { continue; }
                                *value = text;
                            }
                            _ => bail!("text update requires a text node"),
                        }
                        targets.insert(self.update_target(id)?);
                    }
                }
                Operation::Hidden { id, value } => self.node_mut(id)?.hidden = value,
                Operation::Insert { id, parent, before } => self.insert(id, parent, before)?,
                Operation::Remove { id, parent } => {
                    let node = self.node(id)?;
                    ensure!(
                        node.parent == Some(parent),
                        "invalid React removal"
                    );
                    self.unlink(parent, node.siblings);
                    self.remove_subtree(id);
                }
            }
        }
        if structural {
            #[cfg(feature = "ui-lists")]
            engine.list_metrics.retain(|id, _| self.nodes.contains_key(id));
        }
        if inputs_changed { self.sync_inputs(engine)?; }
        let rebuild = structural || self.scene_outdated;
        let screen_requests_pending = !self.pending_scroll_to_end.is_empty() || !self.pending_dismiss_keyboard.is_empty();
        if !rebuild && targets.is_empty() && !screen_requests_pending { return Ok(()); }
        // A failed render can leave the scene behind the tree in more than one subtree.
        self.scene_outdated = true;
        if !rebuild && !screen_requests_pending
            && targets.iter().all(|id| {
                self.nodes
                    .get(id)
                    .is_some_and(|node| !matches!(node.kind, HostKind::Tabs | HostKind::Navigator | HostKind::Tab | HostKind::ScreenState))
            })
        {
            // Rebuilding a parent already includes its changed descendants.
            let mut roots = Vec::new();
            for &id in &targets {
                let mut parent = self.node(id)?.parent;
                while let Some(ancestor) = parent {
                    if targets.contains(&ancestor) { break; }
                    parent = self.node(ancestor)?.parent;
                }
                if parent.is_none() { roots.push(id); }
            }
            roots.sort_unstable();
            let mut patches = roots.iter()
                .map(|&id| self.render_node(id, self.node(id)?, 0))
                .collect::<Result<Vec<_>>>()?;
            if patches.iter().all(Option::is_some) {
                let text_patches = engine.text_patches(&patches, |id| self.stretches_text(id));
                replace_nodes(&mut engine.root, &roots, &mut patches);
                if patches.iter().all(Option::is_none) {
                    #[cfg(feature = "perf")]
                    {
                        engine.perf.incremental_rebuilds += 1;
                    }
                    if let Some(text_patches) = text_patches {
                        engine.patch_text_runs(text_patches);
                    } else { engine.relayout_scene(); }
                    self.scene_outdated = false;
                    return Ok(());
                }
            }
        }

        let roots = &self.node(0)?.children;
        ensure!(roots.len <= 1, "an Ink app must have one root screen");
        let first_root = roots.first.map(NonZeroUsize::get);
        let root = match first_root {
            Some(id) => self.render_node(id, self.node(id)?, 0)?.unwrap_or_else(empty_screen),
            None => empty_screen(),
        };
        engine.navigation_handler = match first_root {
            Some(id)
                if self.node(id)?.kind == HostKind::Navigator
                    && self.node(id)?.props.get("onBack") == Some(&Json::Bool(true)) =>
            {
                Some((
                    self.icon("arrow_back_ios")?,
                    event_operation(id, "onBack", vec![]),
                ))
            }
            _ => None,
        };
        let mut screen = &root;
        while let NodeKind::Tabs { value, tabs } = &screen.kind {
            let Some(index) = engine.active_tab_index(value, tabs.len()) else {
                break;
            };
            screen = &tabs[index].screen;
        }
        let screen_id = screen.identity.0;
        let screen_changed = self.active_screen != Some(screen_id);
        if screen_changed && let Some(previous) = self.active_screen {
            self.scroll_positions.insert(previous, engine.scroll_offset);
        }
        for id in &self.pending_scroll_to_end {
            self.scroll_positions.insert(*id, f32::MAX);
        }
        if screen_changed {
            engine.scroll_offset = self
                .scroll_positions
                .get(&screen_id)
                .copied()
                .unwrap_or_else(|| if self.nodes.get(&screen_id).is_some_and(|node| node.props.get("initialEnd") == Some(&Json::Bool(true))) { f32::MAX } else { 0.0 });
            #[cfg(feature = "ui-lists")]
            engine.react_list_positions.clear();
            engine.pointer_screen_changed();
            engine.focused_input = None;
            engine.native_editor_state = None;
            engine.auto_focus_node = None;
            self.active_screen = Some(screen_id);
        }
        if self.pending_scroll_to_end.contains(&screen_id) {
            engine.scroll_offset = f32::MAX;
            #[cfg(feature = "ui-lists")]
            engine.react_list_positions.clear();
        }
        if self.pending_dismiss_keyboard.contains(&screen_id) {
            engine.focused_input = None;
        }
        self.scroll_positions
            .retain(|id, _| self.nodes.contains_key(id));
        engine.root = root;
        engine.rebuild_scene();
        self.pending_scroll_to_end.clear();
        self.pending_dismiss_keyboard.clear();
        self.scene_outdated = false;
        Ok(())
    }

    fn validate_create(&self, id: usize, kind: HostKind) -> Result<()> {
        ensure!(id != 0 && !self.nodes.contains_key(&id), "duplicate React node {id}");
        ensure!(self.nodes.len() < 100_000, "React tree is too large");
        ensure!(host_enabled(kind), "native component is not included in this build");
        Ok(())
    }

    fn update_target(&self, mut id: usize) -> Result<usize> {
        let mut node = self.node(id)?;
        if node.kind == HostKind::ScreenOverlay {
            id = node.parent.context("Screen overlay requires a Screen parent")?;
            node = self.node(id)?;
        }
        if matches!(node.kind, HostKind::CanvasRectangle | HostKind::CanvasText | HostKind::CanvasIcon | HostKind::CanvasPath) {
            id = node.parent.context("Canvas item requires a Canvas parent")?;
            node = self.node(id)?;
        }
        while matches!(node.kind, HostKind::RawText | HostKind::Text) {
            let Some(parent) = node.parent else { break; };
            let parent_node = self.node(parent)?;
            if !matches!(parent_node.kind, HostKind::Text | HostKind::Button | HostKind::Field) { break; }
            id = parent;
            node = parent_node;
        }
        Ok(id)
    }

    #[cfg(feature = "text-input")]
    fn sync_inputs(&mut self, engine: &mut Engine) -> Result<()> {
        if !cfg!(feature = "text-input") { return Ok(()); }
        self.inputs.retain(|id, input| {
            if self.nodes.contains_key(id) {
                return true;
            }
            engine.state[input.state.0] = StateValue::String(String::new());
            engine.text_input_scroll_offsets.remove(&input.state);
            if engine.focused_input == Some(input.state) {
                engine.focused_input = None;
            }
            if engine.native_editor_state == Some(input.state) {
                engine.native_editor_state = None;
            }
            self.free_input_states.push(input.state);
            false
        });
        for (id, node) in &self.nodes {
            if node.kind != HostKind::TextInput {
                continue;
            }
            let value =
                string(&node.props, "value").context("TextInput requires a string value")?;
            let count = node
                .props
                .get("eventCount")
                .and_then(Json::as_u64)
                .context("TextInput requires an event count")?;
            ensure!(
                node.props.get("onChange") == Some(&Json::Bool(true)),
                "TextInput requires onChange"
            );
            let input = self.inputs.entry(*id).or_insert_with(|| {
                let state = self.free_input_states.pop().unwrap_or_else(|| {
                    let state = StateId(engine.state.len());
                    engine.state.push(StateValue::String(String::new()));
                    state
                });
                InputBinding {
                    state,
                    value: String::new(),
                    event_count: count,
                }
            });
            // A delayed React commit must not replace newer native keystrokes.
            if count >= input.event_count {
                if engine.focused_input == Some(input.state) {
                    engine.focused_input_cursor = super::text_cursor_boundary(
                        value,
                        engine.focused_input_cursor.min(value.len()),
                    );
                }
                engine.state[input.state.0] = StateValue::String(value.to_owned());
                input.value = value.to_owned();
            }
        }
        Ok(())
    }

    #[cfg(feature = "ui-lists")]
    pub fn scroll_pending(&self, engine: &Engine) -> bool {
        engine.react_list_positions.keys().any(|id| self.nodes.get(id)
            .is_some_and(|node| node.props.get("moreAvailable") == Some(&Json::Bool(true))))
    }

    #[cfg(feature = "ui-lists")]
    fn list_events(&mut self, engine: &mut Engine) -> Result<Vec<Json>> {
        self.refresh_native_lists(engine)?;
        self.list_windows
            .retain(|id, _| self.nodes.contains_key(id));
        let Some(clip) = engine.scene.scroll_clip else {
            return Ok(vec![]);
        };
        let mut events = Vec::new();
        for (id, top) in &engine.react_list_positions {
            let Some(metrics) = engine.list_metrics.get(id) else { continue; };
            let Some(node) = self.nodes.get(id) else { continue; };
            let more = node.props.get("onEndReached") == Some(&Json::Bool(true))
                && node.props.get("hasMore") != Some(&Json::Bool(false));
            let older = node.props.get("onStartReached") == Some(&Json::Bool(true))
                && node.props.get("hasOlder") == Some(&Json::Bool(true));
            let native = self.native_lists.get(id);
            if native.is_some() && !more && !older { continue; }
            let offset = clip.y + engine.scroll_offset - top;
            let (start, end) = metrics.window(offset, clip.height);
            if more || older {
                let grid = native.is_some_and(NativeList::is_media_grid);
                let ahead = if grid { 4.0 } else { 2.0 };
                let near_end = offset + clip.height * ahead >= metrics.total()
                    && (!grid || offset > 0.0 || metrics.total() <= clip.height);
                let (load_more, load_older) = self.list_pagination.entry(*id)
                    .or_insert_with(|| super::list::ListPagination::new(node.kind == HostKind::List))
                    .requests(&metrics.rows, start, near_end, more, older);
                if load_more {
                    let edge = json!([metrics.rows.len(), metrics.rows.last()]).to_string();
                    events.push(json!({"type":"event", "id":id, "name":"onEndReached", "args":[edge]}));
                }
                if load_older {
                    let edge = json!([metrics.rows.len(), metrics.rows.key(0)]).to_string();
                    events.push(json!({"type":"event", "id":id, "name":"onStartReached", "args":[edge]}));
                }
            }
            if native.is_some() { continue; }

            use ListWindow::{Anchor, Rows};
            let revision = metrics.revision;
            let mounted = &metrics.mounted;
            let covered = |from, to| mounted.start <= from && to <= mounted.end;
            let args = if let Some(request) = node.props.get("windowRequest").and_then(Json::as_u64) {
                // A live edit needs the exact visible key even after a scroll with no JS events.
                if self.list_windows.get(id) == Some(&Anchor(request)) { continue; }
                self.list_windows.insert(*id, Anchor(request));
                json!([start, end, request, metrics.index_at(offset.max(0.0))])
            } else {
                if matches!(metrics.rows, super::list::ListRows::Window { .. }) && covered(start, end) {
                    // On reversal, cancel a request that would replace this page.
                    let Some(Rows(from, to, sent)) = self.list_windows.remove(id) else { continue; };
                    if sent != revision || covered(from, to) { continue; }
                } else {
                    let previous = self.list_windows.get(id).copied();
                    if previous == Some(Rows(start, end, revision)) { continue; }
                    if previous == Some(Rows(mounted.start, mounted.end, revision))
                        && metrics.covers_viewport(offset, clip.height, 1.0) { continue; }
                    self.list_windows.insert(*id, Rows(start, end, revision));
                }
                json!([start, end, revision])
            };
            events.push(json!({"type":"event", "id": id, "name":"onWindow", "args":args}));
        }
        Ok(events)
    }

    #[cfg(feature = "text-input")]
    pub fn input_events(&mut self, engine: &Engine) -> Vec<Json> {
        let mut events = Vec::new();
        for (id, input) in &mut self.inputs {
            let Some(StateValue::String(value)) = engine.state.get(input.state.0) else {
                continue;
            };
            if *value != input.value {
                input.value.clone_from(value);
                input.event_count += 1;
                events.push(json!({ "type": "event", "id": id, "name": "onChange",
                    "args": [value, input.event_count] }));
            }
        }
        events
    }

    #[cfg(feature = "text-input")]
    pub fn submit_event(&self, engine: &Engine) -> Option<Json> {
        let state = engine.focused_input?;
        let (id, input) = self.inputs.iter().find(|(_, input)| input.state == state)?;
        (self.nodes.get(id)?.props.get("onSubmit") == Some(&Json::Bool(true))).then(
            || json!({ "type": "event", "id": id, "name": "onSubmit", "args": [input.value] }),
        )
    }

    fn node(&self, id: usize) -> Result<&HostNode> {
        self.nodes
            .get(&id)
            .with_context(|| format!("unknown React node {id}"))
    }

    fn node_mut(&mut self, id: usize) -> Result<&mut HostNode> {
        self.nodes
            .get_mut(&id)
            .with_context(|| format!("unknown React node {id}"))
    }

    fn insert(&mut self, id: usize, parent: usize, before: Option<usize>) -> Result<()> {
        let id = NonZeroUsize::new(id).context("cannot insert the React root")?;
        if before == Some(id.get()) {
            return Ok(());
        }
        let mut ancestor = Some(parent);
        let mut depth = 0;
        while let Some(current) = ancestor {
            ensure!(current != id.get(), "React tree contains a cycle");
            ensure!(depth < 256, "React tree is too deep");
            ancestor = self.node(current)?.parent;
            depth += 1;
        }
        if let Some(before) = before {
            ensure!(
                self.nodes.get(&before).is_some_and(|node| node.parent == Some(parent)),
                "invalid React insertion point"
            );
        }
        let node = self.node(id.get())?;
        if let Some(old_parent) = node.parent {
            self.unlink(old_parent, node.siblings);
        }
        // Read the insertion point after unlinking, since a move may change its predecessor.
        let next = before.and_then(NonZeroUsize::new);
        let previous = next.map(|next| {
            self.nodes.get_mut(&next.get()).unwrap().siblings.previous.replace(id)
        });
        let children = &mut self.nodes.get_mut(&parent).unwrap().children;
        let previous = previous.unwrap_or_else(|| children.last.replace(id));
        if previous.is_none() {
            children.first = Some(id);
        }
        children.len += 1;
        if let Some(previous) = previous {
            self.nodes.get_mut(&previous.get()).unwrap().siblings.next = Some(id);
        }
        let node = self.nodes.get_mut(&id.get()).unwrap();
        node.parent = Some(parent);
        node.siblings = Siblings { previous, next };
        Ok(())
    }

    fn unlink(&mut self, parent: usize, Siblings { previous, next }: Siblings) {
        let children = &mut self.nodes.get_mut(&parent).unwrap().children;
        if previous.is_none() {
            children.first = next;
        }
        if next.is_none() {
            children.last = previous;
        }
        children.len -= 1;
        if let Some(previous) = previous {
            self.nodes.get_mut(&previous.get()).unwrap().siblings.next = next;
        }
        if let Some(next) = next {
            self.nodes.get_mut(&next.get()).unwrap().siblings.previous = previous;
        }
    }

    fn remove_subtree(&mut self, id: usize) -> Option<NonZeroUsize> {
        let node = self.nodes.remove(&id).unwrap();
        self.live.remove(id);
        self.pending_scroll_to_end.remove(&id);
        self.pending_dismiss_keyboard.remove(&id);
        #[cfg(feature = "ui-lists")]
        self.native_lists.remove(&id);
        #[cfg(feature = "ui-lists")]
        self.list_pagination.remove(&id);
        #[cfg(feature = "ui-lists")]
        self.native_events.remove(&id);
        #[cfg(feature = "ui-playing")]
        self.playing_ids.remove(&id);
        #[cfg(feature = "ui-messages")]
        self.message_ids.remove(&id);
        let mut child = node.children.first;
        while let Some(id) = child {
            child = self.remove_subtree(id.get());
        }
        node.siblings.next
    }

    fn child_nodes<'a>(&'a self, host: &HostNode) -> impl Iterator<Item = (usize, &'a HostNode)> {
        let mut next = host.children.first;
        std::iter::from_fn(move || {
            let id = next?.get();
            let node = &self.nodes[&id];
            next = node.siblings.next;
            Some((id, node))
        })
    }

    fn append_text(&self, id: usize, node: &HostNode, depth: usize, text: &mut String, mut links: Option<&mut Vec<(std::ops::Range<usize>, Action)>>) -> Result<()> {
        ensure!(depth < 256, "React text is too deep");
        if node.hidden { return Ok(()); }
        let start = text.len();
        match &node.props {
            HostProps::RawText(content) => text.push_str(content),
            HostProps::Text { text: content, on_press, .. } => {
                text.push_str(content);
                for (id, child) in self.child_nodes(node) {
                    self.append_text(id, child, depth + 1, text, links.as_deref_mut())?;
                }
                if let Some(links) = links && let Some(action) = on_press.action(id) {
                    links.push((start..text.len(), action));
                }
            }
            _ => bail!("text children must be strings or Text components"),
        }
        Ok(())
    }

    // A hidden tab keeps its host rows, but does not run effects or participate in layout.
    // Read only an already mounted list at the start of the page.
    fn tab_covers(&self, tab: &HostNode) -> Vec<String> {
        // Seven standard album rows intersect the LP3 viewport, including the partial row.
        const COVER_ROWS: usize = 7;
        let Some((_, screen)) = self.child_nodes(tab).next() else { return Vec::new(); };
        if screen.kind != HostKind::Screen { return Vec::new(); }
        let Some((_, list)) = self.child_nodes(screen).take(4).find(|(_, child)| {
            !child.hidden && matches!(child.kind, HostKind::List | HostKind::NativeList)
        }) else { return Vec::new(); };
        self.child_nodes(list).take(COVER_ROWS).filter_map(|(_, mut row)| {
            while row.kind == HostKind::Stack && row.children.len == 1 && !row.hidden {
                row = self.child_nodes(row).next()?.1;
            }
            if row.hidden || row.kind != HostKind::RowContent { return None; }
            string(&row.props, "image").filter(|url| url.starts_with("https://")).map(str::to_owned)
        }).collect()
    }

    fn render_node(&self, id: usize, host: &HostNode, depth: usize) -> Result<Option<Node>> {
        ensure!(depth < 256, "React tree is too deep");
        if host.hidden {
            return Ok(None);
        }
        if let HostProps::Text {
            width,
            size,
            align,
            max_lines,
            style,
            strikethrough,
            line_height,
            scroll,
            text: content,
            on_press,
            double_tap,
            swipe,
            long_press,
        } = &host.props
        {
            let mut text_links = Vec::new();
            let text = if host.children.first.is_none() {
                if let Some(action) = on_press.action(id) {
                    text_links.push((0..content.len(), action));
                }
                content.clone()
            } else {
                let mut text = String::new();
                self.append_text(id, host, depth, &mut text, Some(&mut text_links))?;
                text.into()
            };
            let mut node = Node::text(text, *size, *align, *max_lines, *style);
            if let NodeKind::Text { width: node_width, links, strikethrough: node_strikethrough, line_height: node_line_height, scroll: node_scroll, .. } = &mut node.kind {
                *node_width = *width;
                *links = text_links;
                *node_strikethrough = *strikethrough;
                *node_line_height = *line_height;
                *node_scroll = *scroll;
            }
            node.identity = NodeIdentity(id);
            if *double_tap || *swipe || *long_press {
                // Gestures cover the whole text block, like a pressable Stack, so the block also
                // takes onPress. Link regions would sit above it without the gestures.
                if let NodeKind::Text { links, .. } = &mut node.kind { links.clear(); }
                return Ok(Some(Node { identity: NodeIdentity(0), kind: NodeKind::Pressable {
                    children: vec![node], selected: false, haptic: true,
                    long_action: long_press.then(|| event(id, "onLongPress", vec![])),
                    action: on_press.action(id),
                    gestures: super::Gestures {
                        double_action: double_tap.then(|| event(id, "onDoubleTap", vec![])),
                        swipe: swipe.then_some(NodeIdentity(id)),
                    },
                } }));
            }
            return Ok(Some(node));
        }
        let props = &host.props;
        let mut node = match host.kind {
            #[cfg(not(feature = "ui-canvas"))]
            HostKind::Canvas => bail!("native component is not included in this build"),
            #[cfg(feature = "ui-canvas")]
            HostKind::Canvas => {
                ensure!(cfg!(feature = "ui-canvas"), "native component is not included in this build");
                let width = number(props, "width")?.context("Canvas requires width")?;
                let height = number(props, "height")?.context("Canvas requires height")?;
                ensure!(width > 0.0 && height > 0.0, "Canvas dimensions must be positive");
                let mut drawings = Vec::with_capacity(host.children.len);
                for (child_id, child) in self.child_nodes(host) {
                    if child.hidden { continue; }
                    let props = &child.props;
                    if let HostProps::CanvasPath(path) = props {
                        drawings.push(super::canvas::Drawing::Path {
                            points: path.points.clone(),
                            width: path.width.context(InvalidCanvasPathStyle::Width)?,
                            colour: path.colour.context(InvalidCanvasPathStyle::Stroke)?,
                        });
                        continue;
                    }
                    let bounds = super::Rect {
                        x: number(props, "x")?.context("Canvas item requires x")?,
                        y: number(props, "y")?.context("Canvas item requires y")?,
                        width: number(props, "width")?.context("Canvas item requires width")?,
                        height: number(props, "height")?.context("Canvas item requires height")?,
                    };
                    let drawing = match child.kind {
                        HostKind::CanvasIcon => super::canvas::Drawing::Icon {
                            bounds,
                            mask: self.icon(string(props, "name").context("CanvasIcon requires a name")?)?,
                            colour: canvas_colour(props, "colour")?.unwrap_or(super::Colour::WHITE),
                        },
                        HostKind::CanvasRectangle if props.get("range").is_some() => {
                            let range = props.get("range").context("CanvasRange requires range")?;
                            let spec: super::canvas::RangeSpec = serde_json::from_value(range.clone())?;
                            ensure!(bounds.width > 0.0 && bounds.height > 0.0
                                && spec.total.is_finite() && spec.total > 0.0
                                && spec.span.is_finite() && spec.span > 0.0 && spec.span <= spec.total
                                && spec.initial_start.is_finite() && spec.step.is_finite() && spec.step > 0.0
                                && [spec.snap_distance, spec.tap_snap_distance, spec.hit_slop, spec.min_drag_width, spec.inset].iter().all(|n| n.is_finite() && *n >= 0.0)
                                && spec.progress.is_finite() && (0.0..=1.0).contains(&spec.progress)
                                && spec.progress_duration_ms.is_finite() && spec.progress_duration_ms >= 0.0
                                && spec.progress_duration_ms <= f64::from(f32::MAX)
                                && spec.snap_points.iter().all(|n| n.is_finite()), "Invalid CanvasRange");
                            let range_props = HostProps::Other(range.as_object().context("CanvasRange requires an object")?.clone());
                            super::canvas::Drawing::Range {
                                id: NodeIdentity(child_id), bounds, spec,
                                fill: canvas_colour(props, "fill")?.unwrap_or(super::Colour::WHITE),
                                inner_fill: canvas_colour(&range_props, "innerFill")?.unwrap_or(super::Colour::WHITE),
                                progress_fill: canvas_colour(&range_props, "progressFill")?.unwrap_or(super::Colour::WHITE),
                                seek_event: props.get("onRangeSeek") == Some(&Json::Bool(true)),
                                start_event: props.get("onRangeStart") == Some(&Json::Bool(true)),
                                commit_event: props.get("onRangeCommit") == Some(&Json::Bool(true)),
                                snapshot_event: props.get("onRangeSnapshot") == Some(&Json::Bool(true)),
                            }
                        },
                        HostKind::CanvasRectangle => super::canvas::Drawing::Rectangle {
                            bounds,
                            fill: canvas_colour(props, "fill")?,
                            stroke: canvas_colour(props, "stroke")?,
                            stroke_width: number(props, "strokeWidth")?.unwrap_or(1.0),
                            action: (props.get("onPress") == Some(&Json::Bool(true)))
                                .then(|| event(child_id, "onPress", vec![])),
                            long_action: (props.get("onLongPress") == Some(&Json::Bool(true)))
                                .then(|| event(child_id, "onLongPress", vec![])),
                            drag_action: (props.get("onDragEnter") == Some(&Json::Bool(true)))
                                .then(|| event(child_id, "onDragEnter", vec![])),
                            drag_start: (props.get("onDragStart") == Some(&Json::Bool(true)))
                                .then(|| event(child_id, "onDragStart", vec![])),
                            drag_end: (props.get("onDragEnd") == Some(&Json::Bool(true)))
                                .then(|| event(child_id, "onDragEnd", vec![])),
                            double_action: (props.get("onDoubleTap") == Some(&Json::Bool(true)))
                                .then(|| event(child_id, "onDoubleTap", vec![])),
                            swipe: (props.get("onSwipe") == Some(&Json::Bool(true))).then_some(NodeIdentity(child_id)),
                            haptic: props.get("haptic") != Some(&Json::Bool(false)),
                        },
                        HostKind::CanvasText => super::canvas::Drawing::Text {
                            bounds,
                            text: string(props, "text").unwrap_or_default().to_owned(),
                            size: number(props, "size")?.unwrap_or(26.0),
                            tabular_numbers: props.get("tabularNumbers") == Some(&Json::Bool(true)),
                            colour: canvas_colour(props, "colour")?.unwrap_or(super::Colour::WHITE),
                            align: match string(props, "align").unwrap_or("center") {
                                "start" => TextAlign::Start,
                                "center" => TextAlign::Centre,
                                "end" => TextAlign::End,
                                _ => bail!("unsupported CanvasText alignment"),
                            },
                        },
                        _ => bail!("Canvas accepts only Rectangle, CanvasPath, CanvasText and CanvasIcon children"),
                    };
                    drawings.push(drawing);
                }
                Node { identity: NodeIdentity(id), kind: NodeKind::Canvas { width, height, drawings } }
            }
            #[cfg(feature = "ui-lists")]
            HostKind::NativeList => {
                ensure!(cfg!(feature = "ui-lists"), "native component is not included in this build");
                return self.render_native_list(id, host, depth);
            },
            #[cfg(feature = "ui-playing")]
            HostKind::PlayingScreen => {
                ensure!(cfg!(feature = "ui-playing"), "native component is not included in this build");
                return self.render_playing(id, host);
            }
            #[cfg(feature = "ui-lists")]
            HostKind::List => {
                let HostProps::List(list) = props else { bail!("List requires metadata"); };
                let rows = list.rows.clone();
                let count = rows.len();
                if let super::list::ListRows::Window { keys, .. } = &rows {
                    ensure!(host.children.len == keys.len(), "List requires one child per window key");
                }
                let start = props.get("start").and_then(Json::as_u64).context("List requires start")? as usize;
                let revision = props.get("revision").and_then(Json::as_u64).context("List requires revision")?;
                let gap = number(props, "gap")?.unwrap_or(0.0);
                ensure!(gap >= 0.0 && ((40.0 + gap) * count as f32).is_finite()
                    && count <= 1_000_000 && start <= count && host.children.len <= count - start,
                    "invalid List dimensions");
                Node {
                    identity: NodeIdentity(id),
                    kind: NodeKind::ReactList {
                        children: self.children(host, depth)?, start, rows, revision, gap,
                        follow_end: props.get("followEnd") == Some(&Json::Bool(true)),
                    },
                }
            },

            HostKind::Navigator | HostKind::Tab => {
                let mut children = self.children(host, depth)?;
                ensure!(children.len() <= 1, "{:?} requires one screen", host.kind);
                return Ok(children.pop());
            }
            HostKind::Tabs => {
                let active = props
                    .get("active")
                    .and_then(Json::as_u64)
                    .context("Tabs requires an active index")?;
                ensure!(
                    active < host.children.len as u64,
                    "invalid active tab"
                );
                let mut tabs = Vec::with_capacity(host.children.len);
                for (id, tab) in self.child_nodes(host) {
                    ensure!(tab.kind == HostKind::Tab, "Tabs requires Tab children");
                    let mut page = Tab::new(
                        self.icon(string(&tab.props, "icon").context("Tab requires an icon")?)?,
                        event(id, "onPress", vec![]),
                        self.render_node(id, tab, depth + 1)?
                            .unwrap_or_else(empty_screen),
                    );
                    if tabs.len().abs_diff(active as usize) == 1 {
                        page.covers = self.tab_covers(tab);
                    }
                    tabs.push(page);
                }
                Node::tabs_with_value(active as usize, tabs)
            }
            HostKind::Confirmation => {
                let title = string(props, "title").context("Confirmation requires title")?;
                let label = string(props, "confirmLabel").context("Confirmation requires confirmLabel")?;
                ensure!(props.get("onConfirm") == Some(&Json::Bool(true)), "Confirmation requires onConfirm");
                let mut screen = Node::screen(
                    self.children(host, depth)?,
                    Some(title.to_owned()),
                    false,
                );
                if let NodeKind::Screen(screen) = &mut screen.kind {
                    screen.footer = Some((label.to_owned(),
                        (props.get("pending") != Some(&Json::Bool(true)))
                            .then(|| event(id, "onConfirm", vec![]))));
                }
                screen
            }
            #[cfg(feature = "ui-messages")]
            HostKind::ConversationComposer => {
                ensure!((2..=3).contains(&host.children.len), "Composer requires two or three children");
                Node { identity: NodeIdentity(id), kind: NodeKind::ConversationComposer { children: self.children(host, depth)? } }
            },
            #[cfg(feature = "ui-messages")]
            HostKind::MessageContent => {
                ensure!(cfg!(feature = "ui-messages"), "native component is not included in this build");
                return self.render_message(id, host);
            }
            #[cfg(feature = "ui-messages")]
            HostKind::Message => Node { identity: NodeIdentity(id), kind: NodeKind::Message { children: self.children(host, depth)?, outgoing: props.get("outgoing") == Some(&Json::Bool(true)) } },
            #[cfg(feature = "ui-messages")]
            HostKind::MessageQuote => Node { identity: NodeIdentity(id), kind: NodeKind::MessageQuote { children: self.children(host, depth)? } },
            HostKind::LinkPreview => Node { identity: NodeIdentity(id), kind: NodeKind::LinkPreview { children: self.children(host, depth)? } },
            #[cfg(feature = "ui-playing")]
            HostKind::PlayingTransport => {
                let loading = props.get("loading") == Some(&Json::Bool(true));
                ensure!(!loading || host.children.len == 3, "Loading transport requires three controls");
                Node { identity: NodeIdentity(id), kind: NodeKind::PlayingTransport { children: self.children(host, depth)?, loading } }
            },
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            HostKind::PlayingLayout => {
                ensure!(host.children.len == 2, "Playing layout requires content and actions");
                Node { identity: NodeIdentity(id), kind: NodeKind::PlayingLayout {
                    children: self.children(host, depth)?,
                    centred: props.get("centered") == Some(&Json::Bool(true)),
                    hide_controls: props.get("hideControls") == Some(&Json::Bool(true)),
                    bleed: props.get("bleed") == Some(&Json::Bool(true)),
                } }
            },
            #[cfg(feature = "ui-playing")]
            HostKind::PlayingLabel => Node { identity: NodeIdentity(id), kind: NodeKind::PlayingLabel {
                text: string(&host.props, "text").unwrap_or_default().to_owned(),
                size: number(&host.props, "size")?.unwrap_or(22.0),
            } },
            HostKind::Pressable => Node { identity: NodeIdentity(id), kind: NodeKind::Pressable {
                gestures: gestures(id, props),
                haptic: props.get("haptic") != Some(&Json::Bool(false)),
                selected: props.get("selected") == Some(&Json::Bool(true)),
                long_action: (props.get("onLongPress") == Some(&Json::Bool(true))).then(|| event(id, "onLongPress", vec![])),
                children: self.children(host, depth)?, action: (props.get("onPress") == Some(&Json::Bool(true))).then(|| event(id, "onPress", vec![])),
            } },
            HostKind::CaptureReadout => Node { identity: NodeIdentity(id), kind: NodeKind::CaptureReadout {
                controller: props.get("controller").and_then(Json::as_u64).filter(|id| *id > 0 && *id <= 9_007_199_254_740_991).context("Invalid capture controller")?,
                kind: match string(props, "kind") {
                    Some("recorder") => CaptureKind::Recording,
                    Some("level") => CaptureKind::Level,
                    Some("pitch") => CaptureKind::Pitch,
                    _ => bail!("Invalid capture readout"),
                },
            } },
            HostKind::PitchIndicator => Node { identity: NodeIdentity(id), kind: NodeKind::PitchIndicator {
                cents: props.get("cents").filter(|value| !value.is_null()).map(|value| {
                    let cents = value.as_f64().context("PitchIndicator requires numeric cents")?;
                    ensure!(cents.is_finite(), "PitchIndicator requires finite cents");
                    Ok(cents.clamp(-50.0, 50.0) as f32)
                }).transpose()?,
            } },
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            HostKind::PlayingProgress => Node { identity: NodeIdentity(id), kind: NodeKind::PlayingProgress {
                position: playback_seconds(props, "position", 1.0)?, duration: playback_seconds(props, "duration", 1.0)?, seek: props.get("onSeek") == Some(&Json::Bool(true)),
                playing: props.get("playing") == Some(&Json::Bool(true)),
                style: if props.get("showTimes") == Some(&Json::Bool(true)) { ProgressStyle::Times } else { ProgressStyle::Bar },
                clock: props.get("clock").and_then(Json::as_u64), speed: playback_speed(props)?,
            } },
            HostKind::RowTitle => Node { identity: NodeIdentity(id), kind: NodeKind::RowTitle {
                size: number(props, "size")?.unwrap_or(26.0),
                text: string(props, "text").unwrap_or_default().to_owned(),
                max_lines: number(props, "maxLines")?.map(|value| value.max(1.0) as u32),
                children: self.children(host, depth)?,
            } },
            HostKind::Row => Node {
                identity: NodeIdentity(id),
                kind: NodeKind::Row {
                    children: self.children(host, depth)?,
                    has_image: props.get("hasImage") == Some(&Json::Bool(true)),
                    selected: props.get("selected") == Some(&Json::Bool(true)),
                    long_action: (props.get("onLongPress") == Some(&Json::Bool(true)))
                        .then(|| event(id, "onLongPress", vec![])),
                    action: (props.get("onPress") == Some(&Json::Bool(true)))
                        .then(|| event(id, "onPress", vec![])),
                },
            },
            HostKind::RowContent => self.render_row(id, props)?,
            HostKind::Avatar => self.render_avatar(id, props)?,
            #[cfg(feature = "ui-lists")]
            HostKind::MediaGridRow => {
                ensure!(host.children.len <= 3, "Media grid rows have at most three cells");
                Node { identity: NodeIdentity(id), kind: NodeKind::MediaGridRow { children: self.children(host, depth)? } }
            },
            #[cfg(feature = "ui-lists")]
            HostKind::MediaCell => {
                let src = string(props, "src").context("Media cell requires a source")?;
                ensure!(src.starts_with("ink-media://") || src.starts_with("ink-file://"), "Media cells require a media or managed file source");
                Node { identity: NodeIdentity(id), kind: NodeKind::MediaCell {
                    source: ImageSource::Native("files".into(), src.to_owned()),
                    selected: props.get("selected") == Some(&Json::Bool(true)),
                    dimmed: props.get("dimmed") == Some(&Json::Bool(true)),
                    video: props.get("video") == Some(&Json::Bool(true)),
                    check: self.icon(string(props, "checkIcon").context("Media cell requires a check icon")?)?,
                    play: self.icon(string(props, "videoIcon").context("Media cell requires a video icon")?)?,
                    action: (props.get("onPress") == Some(&Json::Bool(true))).then(|| event(id, "onPress", vec![])),
                    long_action: (props.get("onLongPress") == Some(&Json::Bool(true))).then(|| event(id, "onLongPress", vec![])),
                } }
            },
            HostKind::Screen | HostKind::MediaPickerScreen => {
                let left_action = string(props, "leftIcon").map(|icon| {
                    ensure!(props.get("onLeftPress") == Some(&Json::Bool(true)), "Screen left action requires onPress");
                    Ok((self.icon(icon)?, event(id, "onLeftPress", vec![])))
                }).transpose()?;
                let right_action = string(props, "rightIcon").map(|icon| {
                    ensure!(props.get("onRightPress") == Some(&Json::Bool(true)), "Screen right action requires onPress");
                    Ok((self.icon(icon)?, event(id, "onRightPress", vec![])))
                }).transpose()?;
                let background = canvas_colour(props, "background")?.map(super::Colour::to_linear);
                let title_action = (props.get("onTitlePress") == Some(&Json::Bool(true))).then(|| -> Result<_> {
                    Ok((string(props, "titleIcon").map(|icon| self.icon(icon)).transpose()?, event(id, "onTitlePress", vec![])))
                }).transpose()?;
                let action_bar = match props.get("actionBar") {
                    Some(Json::Array(items)) => {
                        ensure!(items.len() <= 3, "Action bars have at most three items");
                        items.iter().enumerate().map(|(index, item)| {
                            if item.is_null() { return Ok(None); }
                            let icon = item.get("icon").and_then(Json::as_str).map(|icon| self.icon(icon)).transpose()?;
                            let label = item.get("label").and_then(Json::as_str).map(str::to_owned);
                            ensure!(icon.is_some() || label.is_some(), "Action bar items need an icon or label");
                            let name: &'static str = ["onAction0", "onAction1", "onAction2"][index];
                            let action = (props.get(name) == Some(&Json::Bool(true)) && item.get("disabled") != Some(&Json::Bool(true)))
                                .then(|| event(id, name, vec![]));
                            Ok(Some(super::ActionBarItem { icon, label, action }))
                        }).collect::<Result<Vec<_>>>()?
                    }
                    Some(Json::Null) | None => Vec::new(),
                    Some(_) => bail!("invalid action bar"),
                };
                let props = props.object().context("invalid Screen properties")?;
                let props = ScreenProps::deserialize(serde::de::value::MapDeserializer::<_, serde_json::Error>::new(
                    props.iter().map(|(key, value)| (key.as_str(), value)),
                ))?;
                let mut state = None;
                for (child_id, child) in self.child_nodes(host) {
                    if !child.hidden && child.kind == HostKind::ScreenState {
                        state = Some((child_id, child));
                        break;
                    }
                }
                let mut screen = if let Some((state_id, state)) = state {
                    let message = string(&state.props, "message").context("Screen state requires a message")?;
                    let mut screen = Node::screen(
                        vec![Node::text(message.into(), Some(18.0), TextAlign::Centre, None, TextStyle::default())],
                        props.title,
                        true,
                    );
                    if let Some(label) = string(&state.props, "retryLabel") {
                        ensure!(state.props.get("onRetry") == Some(&Json::Bool(true)), "Error state requires onRetry");
                        if let NodeKind::Screen(screen) = &mut screen.kind {
                            screen.footer = Some((label.to_owned(), (state.props.get("disabled") != Some(&Json::Bool(true)))
                                .then(|| event(state_id, "onRetry", vec![]))));
                        }
                    }
                    screen
                } else {
                    let mut children = Vec::new();
                    for (child_id, child) in self.child_nodes(host) {
                        if child.kind != HostKind::ScreenOverlay
                            && let Some(child) = self.render_node(child_id, child, depth + 1)?
                        {
                            children.push(child);
                        }
                    }
                    Node::screen(children, props.title, props.centered)
                };
                if let NodeKind::Screen(screen) = &mut screen.kind {
                    if state.is_none() {
                        for (_, child) in self.child_nodes(host) {
                            if !child.hidden && child.kind == HostKind::ScreenOverlay {
                                screen.overlay.extend(self.children(child, depth + 1)?);
                            }
                        }
                    }
                    screen.background = background;
                    screen.wide = props.wide;
                    screen.bottom_inset = props.bottom_inset.unwrap_or(true);
                    screen.pinned_header = state.is_none() && props.pinned_header;
                    screen.pinned_footer = state.is_none() && props.pinned_footer;
                    screen.left_action = left_action;
                    screen.right_action = right_action;
                    screen.media_picker = host.kind == HostKind::MediaPickerScreen;
                    screen.auto_scroll_bar = props.scroll_bar.as_deref() == Some("auto");
                    screen.immersive = props.immersive;
                    screen.title_action = title_action;
                    screen.overlay_bars = props.overlay_bars;
                    screen.action_bar = action_bar;
                }
                screen
            }
            HostKind::ScreenState => bail!("LoadingState, EmptyState and ErrorState must be direct children of Screen"),
            HostKind::ScreenOverlay => bail!("Screen overlays must be direct children of Screen"),
            HostKind::Stack => {
                let axis = match string(props, "axis").unwrap_or("vertical") {
                    "vertical" => Axis::Vertical,
                    "horizontal" => Axis::Horizontal,
                    value => bail!("unsupported stack axis {value}"),
                };
                let align = match string(props, "align").unwrap_or("start") {
                    "start" => Alignment::Start,
                    "center" => Alignment::Centre,
                    "end" => Alignment::End,
                    "stretch" => Alignment::Stretch,
                    value => bail!("unsupported stack alignment {value}"),
                };
                let justify = match string(props, "justify").unwrap_or("start") {
                    "start" => Justification::Start,
                    "center" => Justification::Centre,
                    "end" => Justification::End,
                    "space-between" => Justification::SpaceBetween,
                    value => bail!("unsupported stack justification {value}"),
                };
                let stack = Node::stack(
                    self.children(host, depth)?,
                    axis,
                    number(props, "gap")?,
                    align,
                    justify,
                );
                let gestures = gestures(id, props);
                let on_press = props.get("onPress") == Some(&Json::Bool(true));
                let long_action = long_press(id, props);
                if on_press || gestures != super::Gestures::default() || long_action.is_some() {
                    Node { identity: NodeIdentity(id), kind: NodeKind::Pressable {
                        haptic: props.get("haptic") != Some(&Json::Bool(false)),
                        selected: false,
                        action: on_press.then(|| event(id, "onPress", vec![])),
                        long_action,
                        children: vec![stack],
                        gestures,
                    } }
                } else {
                    stack
                }
            }
            #[cfg(feature = "text-input")]
            HostKind::TextInput => {
                ensure!(cfg!(feature = "text-input"), "native component is not included in this build");
                let action = match string(props, "action").unwrap_or("search") {
                    "return" => TextInputAction::Return,
                    "search" => TextInputAction::Search,
                    "done" => TextInputAction::Done,
                    value => bail!("unsupported input action {value}"),
                };
                let numeric = match string(props, "inputMode").unwrap_or("text") {
                    "text" => false,
                    "numeric" => true,
                    value => bail!("unsupported input mode {value}"),
                };
                ensure!(!numeric || action != TextInputAction::Return, "numeric inputs require a search or done action");
                Node::text_input(
                    string(props, "placeholder").unwrap_or(""),
                    self.inputs
                        .get(&id)
                        .context("TextInput has no native state")?
                        .state,
                    action,
                    props.get("autoFocus") == Some(&Json::Bool(true)),
                    numeric,
                    string(props, "prefix").unwrap_or("").to_owned(),
                    string(props, "suffix").unwrap_or("").to_owned(),
                    self.icon("close")?,
                )
            },
            HostKind::Barcode => {
                let value = string(props, "value").context("Barcode requires a value")?;
                let format = string(props, "format").context("Barcode requires a format")?;
                let size = number(props, "size")?.context("Barcode requires a size")?;
                ensure!(size > 0.0 && size <= 1080.0, "Invalid barcode size");
                let source = serde_json::json!({ "value": value, "format": format, "size": size, "showValue": props.get("showValue") == Some(&Json::Bool(true)) })
                    .to_string();
                Node::image(
                    ImageSource::Native("barcode".into(), source),
                    None,
                    false,
                    false,
                    size,
                    size,
                    ImageFit::Contain,
                )
            }
            #[cfg(feature = "video")]
            HostKind::VideoView => {
                ensure!(cfg!(feature = "video"), "native component is not included in this build");
                let controller = match props.get("controller") {
                    None | Some(Json::Null) => None,
                    Some(value) => {
                        let id = value.as_i64().context("Invalid video controller")?;
                        ensure!((1..=9_007_199_254_740_991).contains(&id), "Invalid video controller");
                        Some(ControllerId::new((-id) as usize))
                    }
                };
                Node { identity: NodeIdentity(0), kind: NodeKind::VideoView {
                    controller,
                    loading: props.get("loading").and_then(Json::as_bool).unwrap_or(false),
                } }
            },
            #[cfg(feature = "maps")]
            HostKind::MapView => {
                ensure!(cfg!(feature = "maps"), "native component is not included in this build");
                let id = props.get("controller").and_then(Json::as_i64)
                    .context("Map requires a controller")?;
                ensure!((1..=9_007_199_254_740_991).contains(&id), "Invalid map controller");
                Node::map_view(ControllerId::new((-id) as usize))
            },
            #[cfg(feature = "camera")]
            HostKind::CameraPreview => {
                ensure!(cfg!(feature = "camera"), "native component is not included in this build");
                let id = props
                    .get("controller")
                    .and_then(Json::as_i64)
                    .context("Camera preview requires a controller")?;
                ensure!(
                    (1..=9_007_199_254_740_991).contains(&id),
                    "Invalid camera controller"
                );
                let kind = match string(props, "kind") {
                    Some("photo") => CameraPreviewKind::Photo,
                    Some("scanner") => CameraPreviewKind::Scanner,
                    _ => bail!("Invalid camera preview kind"),
                };
                Node::camera_preview(ControllerId::new((-id) as usize), kind)
            },
            HostKind::Image => {
                let src = string(props, "src").context("Image requires a source")?;
                let avatar = (props.get("avatar") == Some(&Json::Bool(true)))
                    .then(|| props.get("unread") == Some(&Json::Bool(true)));
                let fallback = avatar.map(|_| super::ImageAsset::new(u64::MAX - 1, 256, 256, include_bytes!("avatar.rgba.zlib")));
                let source = if src.is_empty() && avatar.is_some() {
                    ImageSource::Asset(fallback.clone().unwrap())
                } else { image_source(src)? };
                let width = number(props, "width")?.context("Image requires a width")?;
                let height = number(props, "height")?.context("Image requires a height")?;
                ensure!(
                    width > 0.0 && height > 0.0,
                    "Image dimensions must be positive"
                );
                let fit = match string(props, "fit").unwrap_or("contain") {
                    "contain" => ImageFit::Contain,
                    "cover" => ImageFit::Cover,
                    value => bail!("unsupported image fit {value}"),
                };
                let mut node = Node::image(
                    source,
                    fallback,
                    props.get("bleed") == Some(&Json::Bool(true)),
                    props.get("zoomable") == Some(&Json::Bool(true)),
                    width,
                    height,
                    fit,
                );
                if let NodeKind::Image { source, zoomable, preload, loading, looping, fill_width, avatar: image_avatar, rotation, background, crop, crop_events, horizontal_guides, overlay, press, swipe, video, play_icon, .. } = &mut node.kind {
                    *play_icon = props.get("playIcon") == Some(&Json::Bool(true));
                    *press = (props.get("onPress") == Some(&Json::Bool(true))).then(|| event(id, "onPress", vec![]));
                    *video = match props.get("videoController") {
                        None | Some(Json::Null) => None,
                        Some(value) => {
                            ensure!(cfg!(feature = "video"), "native component is not included in this build");
                            let id = value.as_i64().context("Invalid video controller")?;
                            ensure!((1..=9_007_199_254_740_991).contains(&id), "Invalid video controller");
                            Some(ControllerId::new((-id) as usize))
                        }
                    };
                    *swipe = (props.get("onSwipe") == Some(&Json::Bool(true))).then(|| (
                        props.get("hasNext") != Some(&Json::Bool(false)),
                        props.get("hasPrevious") != Some(&Json::Bool(false)),
                    ));
                    if let Some(value) = props.get("overlay") {
                        let props = value.as_object().context("Image overlay requires an object")?;
                        let source = image_source(props.get("src").and_then(Json::as_str).context("Image overlay requires a source")?)?;
                        let coordinate = |key| -> Result<f32> {
                            let value = props.get(key).and_then(Json::as_f64).context("Image overlay requires bounds")? as f32;
                            ensure!((0.0..=1.0).contains(&value), "Image overlay bounds must be between 0 and 1");
                            Ok(value)
                        };
                        let bounds = super::Rect { x: coordinate("x")?, y: coordinate("y")?, width: coordinate("width")?, height: coordinate("height")? };
                        ensure!(bounds.width > 0.0 && bounds.height > 0.0 && bounds.x + bounds.width <= 1.0001 && bounds.y + bounds.height <= 1.0001, "Image overlay must fit inside the frame");
                        *overlay = Some((source, bounds));
                    }
                    if let Some(value) = props.get("horizontalGuides") {
                        *horizontal_guides = serde_json::from_value(value.clone()).context("Image guides require an array of numbers")?;
                        ensure!(horizontal_guides.iter().all(|position| (0.0..=1.0).contains(position)), "Image guide positions must be between 0 and 1");
                    }
                    *crop_events = props.get("onCropChange") == Some(&Json::Bool(true));
                    if let Some(value) = props.get("crop") {
                        let value = value.as_object().context("Image crop requires an object")?;
                        let zoom = value.get("zoom").and_then(Json::as_f64).context("Image crop requires zoom")? as f32;
                        let x = value.get("x").and_then(Json::as_f64).context("Image crop requires x")? as f32;
                        let y = value.get("y").and_then(Json::as_f64).context("Image crop requires y")? as f32;
                        ensure!((1.0..=4.0).contains(&zoom) && (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y), "Invalid image crop");
                        ensure!(fit == ImageFit::Cover && props.get("zoomable") == Some(&Json::Bool(true)), "Image crop requires zoomable cover");
                        *crop = Some(super::ImageCrop { zoom, x, y });
                    }
                    *rotation = number(props, "rotation")?.map(|value| {
                        ensure!([0.0, 90.0, 180.0, 270.0].contains(&value), "Image rotation must be 0, 90, 180 or 270");
                        Ok(value as u16)
                    }).transpose()?;
                    *background = canvas_colour(props, "background")?.map(super::Colour::to_linear);
                    *image_avatar = avatar;
                    *fill_width = props.get("fillWidth") == Some(&Json::Bool(true));
                    *looping = props.get("loop") == Some(&Json::Bool(true));
                    *loading = if props.get("retainWhileLoading") == Some(&Json::Bool(true)) {
                        ImageLoading::Retain
                    } else {
                        match string(props, "loading") {
                            Some("progressive") => ImageLoading::Progressive,
                            None if !*zoomable && press.is_none() && swipe.is_none() && video.is_none()
                                && rotation.is_none() && overlay.is_none() && !*play_icon && !*looping
                                && !matches!(source, ImageSource::Native(module, _) if module == "camera") =>
                                ImageLoading::Automatic,
                            _ => ImageLoading::Blocking,
                        }
                    };
                    if let Some(sources) = props.get("preload").and_then(Json::as_array) {
                        *preload = sources.iter().take(2).map(|source| {
                            image_source(source.as_str().context("Preloaded images require a source")?)
                        }).collect::<Result<_>>()?;
                    }
                }
                node
            }
            HostKind::Icon => {
                let tone = match string(props, "tone").unwrap_or("primary") {
                    "primary" => Tone::Primary,
                    "muted" => Tone::Muted,
                    value => bail!("unsupported icon tone {value}"),
                };
                let name = string(props, "name").context("Icon requires a name")?;
                let mask = self.icon(name)?;
                let (name, filled) = icon_reference(name);
                let bounds = if props.get("tight") == Some(&Json::Bool(true)) {
                    let variants = self.icons.get(name).context("missing icon variants")?;
                    let cache = if filled { &variants.filled_bounds } else { &variants.outlined_bounds };
                    *cache.get_or_init(|| mask.content_bounds())
                } else { None };
                Node { identity: NodeIdentity(id), kind: NodeKind::Icon {
                    mask, size: number(props, "size")?.unwrap_or(28.0), tone, bounds,
                } }
            }
            HostKind::Toggle => {
                let value = props
                    .get("value")
                    .and_then(Json::as_bool)
                    .context("Toggle requires a boolean value")?;
                ensure!(
                    props.get("onChange") == Some(&Json::Bool(true)),
                    "Toggle requires onChange"
                );
                Node {
                    identity: NodeIdentity(id),
                    kind: NodeKind::Toggle {
                        subtitle: string(props, "subtitle").map(str::to_owned),
                        label: string(props, "label")
                            .context("Toggle requires a label")?
                            .to_owned(),
                        value,
                        action: (props.get("disabled") != Some(&Json::Bool(true)))
                            .then(|| event(id, "onChange", vec![Json::Bool(!value)])),
                        off: Mask::toggle_circle(false),
                        on: Mask::toggle_circle(true),
                    },
                }
            }
            HostKind::Button | HostKind::Field => {
                let mut label = String::new();
                for (id, child) in self.child_nodes(host) {
                    self.append_text(id, child, depth + 1, &mut label, None)?;
                }
                let action = if props.get("disabled") == Some(&Json::Bool(true)) {
                    None
                } else if host.kind == HostKind::Button && props.get("inkAction").is_some() {
                    Some(Action::Live { id })
                } else {
                    (props.get("onPress") == Some(&Json::Bool(true))).then(|| event(id, "onPress", vec![]))
                };
                if host.kind == HostKind::Field {
                    let mut field = Node::field(
                        string(props, "label").context("Field requires a label")?,
                        label,
                        action,
                    );
                    if let NodeKind::Field { disabled, .. } = &mut field.kind {
                        *disabled = props.get("disabled") == Some(&Json::Bool(true));
                    }
                    field
                } else {
                    let mut button = Node::button(
                        label,
                        string(props, "icon")
                            .map(|name| self.icon(name))
                            .transpose()?,
                        props.get("selected") == Some(&Json::Bool(true)),
                        action,
                    );
                    if let NodeKind::Button { action, long_action, .. } = &mut button.kind {
                        *long_action = (action.is_some() && props.get("onLongPress") == Some(&Json::Bool(true)))
                            .then(|| event(id, "onLongPress", vec![]));
                    }
                    button
                }
            }
            kind => bail!("unsupported Ink component {kind:?}"),
        };
        node.identity = NodeIdentity(id);
        Ok(Some(node))
    }

    fn children(&self, host: &HostNode, depth: usize) -> Result<Vec<Node>> {
        self.child_nodes(host)
            .filter_map(|(id, child)| self.render_node(id, child, depth + 1).transpose())
            .collect()
    }

    // A label's intrinsic width is irrelevant only if every parent gives it
    // the full available width. A centred or horizontal ancestor can shrink it.
    fn stretches_text(&self, mut id: usize) -> bool {
        while let Some(parent) = self.nodes.get(&id).and_then(|node| node.parent) {
            let Some(node) = self.nodes.get(&parent) else { return false; };
            match node.kind {
                HostKind::Screen => return node.props.get("centered") != Some(&Json::Bool(true)),
                HostKind::Stack if string(&node.props, "align") == Some("stretch")
                    && string(&node.props, "axis").unwrap_or("vertical") == "vertical" => id = parent,
                _ => return false,
            }
        }
        false
    }
}

#[derive(Deserialize)]
struct ScreenProps {
    #[serde(rename = "bottomInset")]
    bottom_inset: Option<bool>,
    title: Option<String>,
    #[serde(default)]
    wide: bool,
    #[serde(default)]
    centered: bool,
    #[serde(default, rename = "pinnedHeader")]
    pinned_header: bool,
    #[serde(default, rename = "pinnedFooter")]
    pinned_footer: bool,
    #[serde(default, rename = "scrollBar")]
    scroll_bar: Option<String>,
    #[serde(default)]
    immersive: bool,
    #[serde(default, rename = "overlayBars")]
    overlay_bars: bool,
}

fn string<'a>(props: &'a HostProps, key: &str) -> Option<&'a str> {
    props.get(key).and_then(Json::as_str)
}

#[cfg(any(feature = "ui-playing", feature = "video"))]
fn playback_seconds(props: &HostProps, key: &str, units_per_second: f64) -> Result<f32> {
    let Some(value) = props.get(key) else { return Ok(0.0); };
    let value = value.as_f64().with_context(|| format!("invalid playback {key}"))? / units_per_second;
    ensure!(value.is_finite() && value >= 0.0 && value <= f32::MAX as f64, "invalid playback {key}");
    Ok(value as f32)
}

fn number(props: &HostProps, key: &str) -> Result<Option<f32>> {
    props
        .get(key)
        .map(|value| {
            let value = value.as_f64().with_context(|| format!("invalid {key}"))?;
            ensure!(
                value.is_finite() && (0.0..=100_000.0).contains(&value),
                "invalid {key}"
            );
            Ok(value as f32)
        })
        .transpose()
}

fn empty_screen() -> Node {
    Node::screen(vec![], None, false)
}

fn canvas_colour(props: &HostProps, key: &str) -> Result<Option<super::Colour>> {
    let Some(value) = props.get(key) else { return Ok(None); };
    let hex = value.as_str().and_then(|value| value.strip_prefix('#'))
        .filter(|value| value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .with_context(|| format!("{key} must be a #RRGGBB colour"))?;
    let rgb = u32::from_str_radix(hex, 16)?;
    Ok(Some(super::Colour::rgb(
        ((rgb >> 16) & 255) as f32 / 255.0,
        ((rgb >> 8) & 255) as f32 / 255.0,
        (rgb & 255) as f32 / 255.0,
    )))
}

pub(super) fn event(id: usize, name: &'static str, args: Vec<Json>) -> Action {
    Action::Native {
        operation: event_operation(id, name, args).into(),
    }
}

fn event_operation(id: usize, name: &'static str, args: Vec<Json>) -> NativeOperation {
    let mut operation = NativeOperation::new(
        "ink",
        "event",
        json!({ "type": "event", "id": id, "name": name, "args": args }).to_string(),
        0,
    );
    operation.event_target = Some((id, name));
    operation
}

fn replace_nodes(node: &mut Node, ids: &[usize], patches: &mut [Option<Node>]) {
    if ids.is_empty() { return; }
    if let Ok(index) = ids.binary_search(&node.identity.0) {
        if let Some(replacement) = patches[index].take() { *node = replacement; }
        return;
    }
    match &mut node.kind {
        #[cfg(feature = "ui-messages")]
        NodeKind::ConversationComposer { children, .. }
        | NodeKind::Message { children, .. }
        | NodeKind::MessageQuote { children, .. } => {
            for child in children { replace_nodes(child, ids, patches); }
        },
        #[cfg(feature = "ui-playing")]
        NodeKind::PlayingTransport { children, .. } => {
            for child in children { replace_nodes(child, ids, patches); }
        },
        #[cfg(any(feature = "ui-playing", feature = "video"))]
        NodeKind::PlayingLayout { children, .. } => {
            for child in children { replace_nodes(child, ids, patches); }
        },
        NodeKind::Pressable { children, .. }
        | NodeKind::RowTitle { children, .. }
        | NodeKind::Row { children, .. }
        | NodeKind::Stack { children, .. } => {
            for child in children { replace_nodes(child, ids, patches); }
        },
        #[cfg(feature = "ui-lists")]
        NodeKind::MediaGridRow { children }
        | NodeKind::ReactList { children, .. } => {
            for child in children { replace_nodes(child, ids, patches); }
        },
        NodeKind::Screen(screen) => {
            for child in &mut screen.children { replace_nodes(child, ids, patches); }
            for child in &mut screen.overlay { replace_nodes(child, ids, patches); }
        }
        NodeKind::Tabs { tabs, .. } => {
            for tab in tabs { replace_nodes(&mut tab.screen, ids, patches); }
        }
        _ => {}
    }
}

fn icon_reference(reference: &str) -> (&str, bool) {
    if let Some(name) = reference.strip_prefix("filled:") {
        (name, true)
    } else {
        (reference.strip_prefix("outlined:").unwrap_or(reference), false)
    }
}

fn image_source(src: &str) -> Result<ImageSource> {
    Ok(if let Some(path) = src.strip_prefix("asset://") {
        ImageSource::Native("assets".into(), path.to_owned())
    } else if src.starts_with("https://") || src.starts_with("http://") {
        ImageSource::Native("network".into(), src.to_owned())
    } else if src.starts_with("ink-file://") || src.starts_with("ink-media://") {
        ImageSource::Native("files".into(), src.to_owned())
    } else if src.starts_with("ink-camera://") || src.starts_with("ink-camera-review://") {
        ImageSource::Native("camera".into(), src.to_owned())
    } else {
        bail!("Image sources must be bundled assets, managed files or HTTPS URLs");
    })
}

#[cfg(any(feature = "ui-playing", feature = "video"))]
fn playback_speed(props: &HostProps) -> Result<f32> {
    let speed = props.get("speed").map(|value| value.as_f64().context("invalid playback speed")).transpose()?.unwrap_or(1.0);
    ensure!(speed.is_finite() && (0.25..=4.0).contains(&speed), "invalid playback speed");
    Ok(speed as f32)
}

fn host_enabled(kind: HostKind) -> bool {
    match kind {
        HostKind::Canvas | HostKind::CanvasIcon | HostKind::CanvasPath | HostKind::CanvasRectangle | HostKind::CanvasText => cfg!(feature = "ui-canvas"),
        HostKind::TextInput => cfg!(feature = "text-input"),
        HostKind::CameraPreview => cfg!(feature = "camera"),
        HostKind::MapView => cfg!(feature = "maps"),
        HostKind::VideoView => cfg!(feature = "video"),
        HostKind::NativeList | HostKind::List | HostKind::MediaGridRow | HostKind::MediaCell => cfg!(feature = "ui-lists"),
        HostKind::PlayingScreen | HostKind::PlayingTransport | HostKind::PlayingLabel => cfg!(feature = "ui-playing"),
        HostKind::PlayingLayout | HostKind::PlayingProgress => cfg!(any(feature = "ui-playing", feature = "video")),
        HostKind::MessageContent | HostKind::Message | HostKind::MessageQuote | HostKind::ConversationComposer => cfg!(feature = "ui-messages"),
        _ => true,
    }
}

/// The long-press handler from a host's `onLongPress` prop.
fn long_press(id: usize, props: &HostProps) -> Option<super::Action> {
    (props.get("onLongPress") == Some(&Json::Bool(true))).then(|| event(id, "onLongPress", vec![]))
}

/// Double-tap and swipe handlers from a host's `onDoubleTap` and `onSwipe` props.
fn gestures(id: usize, props: &HostProps) -> super::Gestures {
    super::Gestures {
        double_action: (props.get("onDoubleTap") == Some(&Json::Bool(true))).then(|| event(id, "onDoubleTap", vec![])),
        swipe: (props.get("onSwipe") == Some(&Json::Bool(true))).then_some(NodeIdentity(id)),
    }
}
