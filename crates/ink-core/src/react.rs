use std::{
    fmt::Display,
    iter::Peekable,
    num::NonZeroUsize,
    sync::{Arc, OnceLock},
    vec::IntoIter,
};

use ink_protocol::hash_map::{FxHashMap, FxHashSet};

use crate::ReactIcon;
use ink_error::{Context, Result, bail, ensure, error};

use super::{
    Action, Alignment, Axis, CaptureKind, ControllerId, Engine, Event, ImageFit, ImageSource,
    FontWeight, Justification, Mask, Node, NodeIdentity, NodeKind, Tab,
    TextAlign, TextStyle, Tone,
};

#[cfg(feature = "camera")]
use super::CameraPreviewKind;
#[cfg(any(feature = "ui-playing", feature = "video"))]
use super::ProgressStyle;
#[cfg(feature = "text-input")]
use super::{StateId, StateValue, TextInputAction, TextInputMode};

pub use ink_protocol::ReactCommit;
use ink_protocol::{HostKind, Operation, Prop, Props, Value as Json};
#[cfg(any(feature = "ui-lists", feature = "ui-messages"))]
use ink_protocol::Map;
#[cfg(feature = "ui-lists")]
mod native_list;
#[cfg(feature = "ui-lists")]
use native_list::{NativeList, RowEvent};
#[cfg(feature = "ui-playing")]
mod playing;
#[cfg(feature = "ui-messages")]
mod message;
mod row;

#[cfg(feature = "ui-lists")]
#[derive(Clone, PartialEq)]
struct ListProps {
    props: Props,
    keys: Arc<[String]>,
    content_versions: Arc<[u64]>,
}

#[cfg(feature = "ui-lists")]
impl ListProps {
    fn new(mut props: Props, previous: Option<&Self>) -> Result<Self> {
        let (keys, content_versions) = if !props.contains_key(prop!("keys")) && !props.contains_key(prop!("contentVersions")) {
            let previous = previous.context("List requires keys and contentVersions")?;
            ensure!(props.get(prop!("revision")) == previous.props.get(prop!("revision")), "List metadata revision changed without keys");
            (previous.keys.clone(), previous.content_versions.clone())
        } else {
            let keys = items(&props.remove(prop!("keys")).context("List requires keys")?, |key| key.as_str().map(str::to_owned))
                .context("List keys must be strings")?;
            let content_versions = items(&props.remove(prop!("contentVersions")).context("List requires contentVersions")?, Json::as_u64)
                .context("invalid List content versions")?;
            ensure!(keys.len() <= 1_000_000 && keys.len() == content_versions.len(), "invalid List metadata length");
            ensure!(keys.iter().collect::<FxHashSet<_>>().len() == keys.len(), "List keys must be unique");
            (keys.into(), content_versions.into())
        };
        Ok(Self { props, keys, content_versions })
    }
}

#[derive(Clone, PartialEq)]
enum HostProps {
    RawText(super::SmolStr),
    Text {
        text: super::SmolStr,
        on_press: bool,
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
    Other(Props),
}

#[derive(Clone)]
struct CanvasPathProps {
    _support: support!("canvas-path"),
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
ink_error::causes!(InvalidCanvasPathStyle);

impl PartialEq for CanvasPathProps {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width && self.colour == other.colour
            && (Arc::ptr_eq(&self.points, &other.points) || self.points == other.points)
    }
}

impl CanvasPathProps {
    fn new(
        points: Option<Arc<[[f32; 2]]>>,
        props: Props,
        previous: Option<&Self>,
    ) -> Result<Self> {
        let support = super::included(supported!("canvas-path"))?;
        let points = points.or_else(|| previous.map(|path| path.points.clone()))
            .context("CanvasPath requires points")?;
        let width = if props.get(prop!("strokeWidth")).is_some() {
            number(&props, prop!("strokeWidth")).ok().flatten()
        } else {
            previous.map_or(Some(1.0), |path| path.width)
        };
        let colour = if props.get(prop!("stroke")).is_some() {
            canvas_colour(&props, prop!("stroke")).ok().flatten()
        } else {
            previous.map_or(Some(super::Colour::WHITE), |path| path.colour)
        };
        Ok(Self { _support: support, points, width, colour })
    }
}

impl Default for HostProps {
    fn default() -> Self {
        Self::Other(Props::default())
    }
}

impl HostProps {
    fn new(kind: HostKind, mut props: Props) -> Result<Self> {
        #[cfg(feature = "ui-lists")]
        if kind == HostKind::List {
            return Ok(Self::List(Box::new(ListProps::new(props, None)?)));
        }
        if kind == HostKind::RawText {
            let Some(Json::String(text)) = props.remove(prop!("text")) else {
                bail!("invalid React text");
            };
            return Ok(Self::RawText(text.into()));
        }
        if kind == HostKind::CanvasPath {
            let Some(Json::Array(coordinates)) = props.remove(prop!("points")) else {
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
        if kind == HostKind::Text {
            let align = match string(&props, prop!("align")).unwrap_or("start") {
                "start" => TextAlign::Start,
                "center" => TextAlign::Centre,
                "end" => TextAlign::End,
                "justify" => TextAlign::Justify,
                value => bail!("unsupported text alignment {value}"),
            };
            let weight = match string(&props, prop!("weight")) {
                None => FontWeight::Regular,
                Some(value) => FontWeight::from_name(value).ok_or_else(|| error!("unsupported text weight {value}"))?,
            };
            let max_lines = props
                .get(prop!("maxLines"))
                .map(|value| {
                    value
                        .as_u64()
                        .and_then(|value| u32::try_from(value).ok())
                        .context("invalid maxLines")
                })
                .transpose()?;
            return Ok(Self::Text {
                text: string(&props, prop!("text")).unwrap_or("").into(),
                on_press: props.flag(prop!("onPress"), false),
                width: number(&props, prop!("width"))?,
                size: number(&props, prop!("size"))?,
                align,
                max_lines,
                style: TextStyle {
                    weight,
                    tabular_numbers: props.flag(prop!("tabularNumbers"), false),
                    letter_spacing: number(&props, prop!("letterSpacing"))?.unwrap_or_default(),
                },
                strikethrough: props.flag(prop!("strikethrough"), false),
                line_height: number(&props, prop!("lineHeight"))?,
                scroll: props.flag(prop!("scroll"), false),
                double_tap: props.flag(prop!("onDoubleTap"), false),
                swipe: props.flag(prop!("onSwipe"), false),
                long_press: props.flag(prop!("onLongPress"), false),
            });
        }
        Ok(Self::Other(props))
    }

    fn object(&self) -> &Props {
        const NONE: &Props = &Props::new();
        match self {
            Self::Other(props) => props,
            #[cfg(feature = "ui-lists")]
            Self::List(list) => &list.props,
            _ => NONE,
        }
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

/// The top of usize, or of the integers an event's number holds exactly.
#[cfg(any(feature = "ui-lists", feature = "ui-playing", feature = "ui-messages"))]
const FIRST_NATIVE_ID: usize = if usize::BITS == 64 { ((1u64 << 53) - 1) as usize } else { usize::MAX };

#[derive(Clone)]
pub struct ReactTree {
    nodes: FxHashMap<usize, HostNode>,
    scene_outdated: bool,
    icons: ink_protocol::SmallMap<String, IconVariants>,
    #[cfg(feature = "text-input")]
    inputs: ink_protocol::SmallMap<usize, InputBinding>,
    #[cfg(feature = "text-input")]
    free_input_states: Vec<StateId>,
    active_screen: Option<usize>,
    scroll_positions: ink_protocol::SmallMap<usize, f32>,
    pending_scroll_to_end: ink_protocol::SmallSet<usize>,
    pending_dismiss_keyboard: ink_protocol::SmallSet<usize>,
    #[cfg(feature = "ui-lists")]
    list_windows: ink_protocol::SmallMap<usize, (usize, usize, u64)>,
    #[cfg(feature = "ui-lists")]
    native_lists: ink_protocol::SmallMap<usize, NativeList>,
    #[cfg(feature = "ui-lists")]
    list_pagination: ink_protocol::SmallMap<usize, super::list::ListPagination>,
    #[cfg(feature = "ui-lists")]
    native_events: ink_protocol::hash_map::FxHashMap<usize, RowEvent>,
    #[cfg(any(feature = "ui-lists", feature = "ui-playing", feature = "ui-messages"))]
    next_native_id: usize,
    #[cfg(feature = "ui-playing")]
    playing_ids: ink_protocol::SmallMap<usize, Vec<usize>>,
    #[cfg(feature = "ui-messages")]
    message_ids: ink_protocol::SmallMap<usize, Vec<usize>>,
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
            icons: Default::default(),
            #[cfg(feature = "text-input")]
            inputs: Default::default(),
            #[cfg(feature = "text-input")]
            free_input_states: Vec::new(),
            active_screen: None,
            scroll_positions: Default::default(),
            pending_scroll_to_end: Default::default(),
            pending_dismiss_keyboard: Default::default(),
            #[cfg(feature = "ui-lists")]
            list_windows: Default::default(),
            #[cfg(feature = "ui-lists")]
            native_lists: Default::default(),
            #[cfg(feature = "ui-lists")]
            list_pagination: Default::default(),
            #[cfg(feature = "ui-lists")]
            native_events: Default::default(),
            #[cfg(any(feature = "ui-lists", feature = "ui-playing", feature = "ui-messages"))]
            next_native_id: FIRST_NATIVE_ID,
            #[cfg(feature = "ui-playing")]
            playing_ids: Default::default(),
            #[cfg(feature = "ui-messages")]
            message_ids: Default::default(),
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
        // Native identifiers count down from `FIRST_NATIVE_ID`; JavaScript's count up from 1.
        const FLOOR: u64 = if usize::BITS == 64 { 1 << 52 } else { 1 << (usize::BITS - 1) };
        ensure!(self.next_native_id as u64 > FLOOR, "native identifiers exhausted");
        let id = self.next_native_id;
        self.next_native_id -= 1;
        Ok(id)
    }


    #[cfg(not(feature = "ui-lists"))]
    pub fn route_native_message(&self, message: Json) -> Result<Json> { Ok(message) }

    #[cfg(not(feature = "ui-lists"))]
    pub fn scroll_pending(&self, _engine: &Engine) -> bool { false }

    #[cfg(not(feature = "ui-lists"))]
    pub fn viewport_events(&mut self, _engine: &mut Engine) -> Result<Vec<Json>> { Ok(vec![]) }

    #[cfg(not(feature = "ui-lists"))]
    pub fn refresh_native_lists(&mut self, _engine: &mut Engine) -> Result<()> { Ok(()) }

    #[cfg(all(feature = "perf", not(feature = "ui-lists")))]
    fn native_list_storage_diagnostics(&self) -> Json { Json::object([]) }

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
        Json::object([
            ("host_nodes", self.nodes.len().saturating_sub(1).into()),
            ("native_list_storage", self.native_list_storage_diagnostics()),
            ("host_node_inline_bytes", (self.nodes.len().saturating_sub(1) * size_of::<HostNode>()).into()),
            ("raw_text_nodes", raw_text_nodes.into()),
            ("raw_text_bytes", raw_text_bytes.into()),
            ("text_nodes", text_nodes.into()),
            ("inline_text_bytes", inline_text_bytes.into()),
            ("other_property_nodes", other_property_nodes.into()),
            ("child_id_capacity_bytes", 0.into()),
        ])
    }

    pub fn with_icons(bytes: &[u8]) -> Result<Self> {
        let icons = ReactIcon::decode(bytes)?;
        let mut tree = Self::default();
        for icon in icons {
            let variants = tree.icons.entry(icon.name).or_default();
            let slot = if icon.filled {
                &mut variants.filled
            } else {
                &mut variants.outlined
            };
            ensure!(slot.is_none(), "duplicate icon asset");
            *slot = Some(Mask::icon(icon.shape));
        }
        Ok(tree)
    }

    fn icon(&self, reference: &str) -> Result<Mask> {
        let (name, filled) = icon_reference(reference);
        self.icons.get(name).and_then(|variants| {
            if filled { variants.filled.as_ref() } else { variants.outlined.as_ref() }
        }).cloned()
            .ok_or_else(|| error!("icon \"{name}\" was not bundled; import its reference from ink/icons"))
    }

    pub fn apply(&mut self, ReactCommit(operations): ReactCommit, engine: &mut Engine) -> Result<()> {
        #[cfg(feature = "ui-lists")]
        let operations = self.expand_native_lists(operations, engine)?;
        #[cfg(feature = "leave-out")]
        for operation in &operations {
            if let Operation::Create { props, .. } | Operation::Update { props, .. } | Operation::CanvasPath { props, .. } = operation {
                for (name, _) in props.iter() {
                    ensure!(!super::leave_out::has(&format!(".{name}")), "the property {name} is not included in this build");
                }
            }
        }
        let structural = operations
            .iter()
            .any(|operation| !matches!(operation, Operation::Update { .. } | Operation::Text { .. }
                | Operation::CanvasPath { create: false, .. }));
        let target_count = operations.iter().map(|operation| match operation {
            Operation::Text { ids, .. } => ids.len(),
            Operation::Update { .. } | Operation::CanvasPath { create: false, .. } => 1,
            _ => 0,
        }).sum();
        let mut targets = FxHashSet::with_capacity_and_hasher(target_count, Default::default());
        let mut inputs_changed = structural;
        for operation in operations {
            match operation {
                Operation::Create { id, r#type, props } => {
                    self.validate_create(id, r#type)?;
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
                Operation::Update { id, props } => {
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
                    let dismiss_keyboard = node.kind == HostKind::Screen && props.get(prop!("dismissKeyboard")).is_some()
                        && props.get(prop!("dismissKeyboard")) != node.props.object().get(prop!("dismissKeyboard"));
                    let scroll_to_end = node.kind == HostKind::Screen && props.get(prop!("scrollToEnd")).is_some()
                        && props.get(prop!("scrollToEnd")) != node.props.object().get(prop!("scrollToEnd"));
                    let next = match &node.props {
                        #[cfg(feature = "ui-lists")]
                        HostProps::List(previous) => HostProps::List(Box::new(ListProps::new(props, Some(previous))?)),
                        _ => HostProps::new(node.kind, props)?,
                    };
                    if node.props == next && !native_list { continue; }
                    node.props = next;
                    if dismiss_keyboard && sets!("dismissKeyboard") { self.pending_dismiss_keyboard.insert(id); }
                    if scroll_to_end && sets!("scrollToEnd") { self.pending_scroll_to_end.insert(id); }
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
                let text_patches = engine.fixed_text_patches(&patches);
                replace_nodes(&mut engine.root, &roots, &mut patches, &mut engine.reuse);
                if patches.iter().all(Option::is_none) {
                    #[cfg(feature = "perf")]
                    {
                        engine.perf.incremental_rebuilds += 1;
                    }
                    if let Some(text_patches) = text_patches {
                        for (run, text) in text_patches { engine.scene.text[run].text = text; }
                        engine.scene.revision = engine.scene.revision.wrapping_add(1);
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
                    && self.node(id)?.props.object().flag(prop!("onBack"), false) =>
            {
                Some((
                    self.icon("arrow_back_ios")?,
                    Event { id, name: prop!("onBack"), args: vec![], source: id }.into(),
                ))
            }
            _ => None,
        };
        let mut screen = &root;
        while let NodeKind::Tabs { value, tabs, .. } = &*screen.kind {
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
        for id in self.pending_scroll_to_end.iter() {
            self.scroll_positions.insert(*id, f32::MAX);
        }
        if screen_changed {
            engine.scroll_offset = self
                .scroll_positions
                .get(&screen_id)
                .copied()
                .unwrap_or_else(|| if self.nodes.get(&screen_id).is_some_and(|node| node.props.object().flag(prop!("initialEnd"), false)) { f32::MAX } else { 0.0 });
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
                string(node.props.object(), prop!("value")).context("TextInput requires a string value")?;
            let count = node
                .props
                .object()
                .get(prop!("eventCount"))
                .and_then(Json::as_u64)
                .context("TextInput requires an event count")?;
            ensure!(
                node.props.object().flag(prop!("onChange"), false),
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
            .is_some_and(|node| node.props.object().flag(prop!("moreAvailable"), false)))
    }

    #[cfg(feature = "ui-lists")]
    pub fn viewport_events(&mut self, engine: &mut Engine) -> Result<Vec<Json>> {
        self.refresh_native_lists(engine)?;
        self.list_windows
            .retain(|id, _| self.nodes.contains_key(id));
        let Some(clip) = engine.scene.scroll_clip else {
            return Ok(vec![]);
        };
        let mut events = Vec::new();
        for (id, top) in &engine.react_list_positions {
            let Some(metrics) = engine.list_metrics.get(id) else { continue; };
            let offset = clip.y + engine.scroll_offset - top;
            let (start, end) = metrics.window(offset, clip.height);
            let grid = self.native_lists.get(id).is_some_and(NativeList::is_media_grid);
            let ahead = if grid { 4.0 } else { 2.0 };
            let near_end = offset + clip.height * ahead >= metrics.total()
                && (!grid || offset > 0.0 || metrics.total() <= clip.height);
            let Some(node) = self.nodes.get(id) else { continue; };
            let more = node.props.object().flag(prop!("onEndReached"), false)
                && node.props.object().flag(prop!("hasMore"), true);
            let older = node.props.object().flag(prop!("onStartReached"), false)
                && node.props.object().flag(prop!("hasOlder"), false);
            let (load_more, load_older) = self.list_pagination.entry(*id)
                .or_insert_with(|| super::list::ListPagination::new(node.kind == HostKind::List))
                .requests(&metrics.rows, metrics.first_near(offset, clip.height), near_end, more, older);
            if load_more {
                let args = vec![metrics.rows.len().into(), metrics.rows.last().map_or(Json::Null, Json::from)];
                events.push(event_value(*id, prop!("onEndReached"), args));
            }
            if load_older {
                let args = vec![metrics.rows.len().into(), metrics.rows.key(0).map_or(Json::Null, Json::from)];
                events.push(event_value(*id, prop!("onStartReached"), args));
            }
            if self.native_lists.contains_key(id) { continue; }
            let window = (start, end, metrics.revision);
            if self.list_windows.get(id) != Some(&window) {
                self.list_windows.insert(*id, window);
                events.push(event_value(*id, prop!("onWindow"), vec![start.into(), end.into(), metrics.revision.into()]));
            }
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
                events.push(event_value(*id, prop!("onChange"), vec![value.as_str().into(), input.event_count.into()]));
            }
        }
        events
    }

    #[cfg(feature = "text-input")]
    pub fn submit_event(&self, engine: &Engine) -> Option<Json> {
        let state = engine.focused_input?;
        let (id, input) = self.inputs.iter().find(|(_, input)| input.state == state)?;
        self.nodes.get(id)?.props.object().flag(prop!("onSubmit"), false).then(
            || event_value(*id, prop!("onSubmit"), vec![input.value.as_str().into()]),
        )
    }

    fn node(&self, id: usize) -> Result<&HostNode> {
        self.nodes
            .get(&id)
            .ok_or_else(|| error!("unknown React node {id}"))
    }

    fn node_mut(&mut self, id: usize) -> Result<&mut HostNode> {
        self.nodes
            .get_mut(&id)
            .ok_or_else(|| error!("unknown React node {id}"))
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
                if *on_press && let Some(links) = links {
                    links.push((start..text.len(), event(id, prop!("onPress"), vec![])));
                }
            }
            _ => bail!("text children must be strings or Text components"),
        }
        Ok(())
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
                if *on_press {
                    text_links.push((0..content.len(), event(id, prop!("onPress"), vec![])));
                }
                content.clone()
            } else {
                let mut text = String::new();
                self.append_text(id, host, depth, &mut text, Some(&mut text_links))?;
                text.into()
            };
            let mut node = Node::text(text, *size, *align, *max_lines, *style);
            if let NodeKind::Text { width: node_width, links, strikethrough: node_strikethrough, line_height: node_line_height, scroll: node_scroll, .. } = node.kind_mut() {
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
                // It has the element's identity as well, so that an update replaces all of it.
                if let NodeKind::Text { links, .. } = node.kind_mut() { links.clear(); }
                return Ok(Some(Node { identity: NodeIdentity(id), kind: NodeKind::Pressable {
                    children: vec![node], selected: false, haptic: true,
                    long_action: long_press.then(|| event(id, prop!("onLongPress"), vec![])),
                    action: on_press.then(|| event(id, prop!("onPress"), vec![])),
                    gestures: super::Gestures {
                        double_action: double_tap.then(|| event(id, prop!("onDoubleTap"), vec![])),
                        swipe: swipe.then_some(NodeIdentity(id)),
                    },
                }.into() }));
            }
            return Ok(Some(node));
        }
        let props = host.props.object();
        let mut node = match host.kind {
            kind if !host_enabled(kind) => bail!("native component is not included in this build"),
            #[cfg(not(feature = "ui-canvas"))]
            HostKind::Canvas => bail!("native component is not included in this build"),
            #[cfg(feature = "ui-canvas")]
            HostKind::Canvas => {
                ensure!(cfg!(feature = "ui-canvas"), "native component is not included in this build");
                let width = number(props, prop!("width"))?.context("Canvas requires width")?;
                let height = number(props, prop!("height"))?.context("Canvas requires height")?;
                ensure!(width > 0.0 && height > 0.0, "Canvas dimensions must be positive");
                let mut drawings = Vec::with_capacity(host.children.len);
                for (child_id, child) in self.child_nodes(host) {
                    if child.hidden { continue; }
                    if let HostProps::CanvasPath(path) = &child.props {
                        drawings.push(super::canvas::Drawing::Path {
                            points: path.points.clone(),
                            width: path.width.ok_or(InvalidCanvasPathStyle::Width)?,
                            colour: path.colour.ok_or(InvalidCanvasPathStyle::Stroke)?,
                        });
                        continue;
                    }
                    let props = child.props.object();
                    let bounds = super::Rect {
                        x: number(props, prop!("x"))?.context("Canvas item requires x")?,
                        y: number(props, prop!("y"))?.context("Canvas item requires y")?,
                        width: number(props, prop!("width"))?.context("Canvas item requires width")?,
                        height: number(props, prop!("height"))?.context("Canvas item requires height")?,
                    };
                    let drawing = match child.kind {
                        HostKind::CanvasIcon => super::canvas::Drawing::Icon {
                            bounds,
                            mask: self.icon(string(props, prop!("name")).context("CanvasIcon requires a name")?)?,
                            colour: canvas_colour(props, prop!("colour"))?.unwrap_or(super::Colour::WHITE),
                        },
                        HostKind::CanvasRectangle if props.get(prop!("range")).is_some() => {
                            let range = props.get(prop!("range")).context("CanvasRange requires range")?;
                            let spec = super::canvas::RangeSpec::read(range)?;
                            ensure!(bounds.width > 0.0 && bounds.height > 0.0
                                && spec.total.is_finite() && spec.total > 0.0
                                && spec.span.is_finite() && spec.span > 0.0 && spec.span <= spec.total
                                && spec.initial_start.is_finite() && spec.step.is_finite() && spec.step > 0.0
                                && [spec.snap_distance, spec.tap_snap_distance, spec.hit_slop, spec.min_drag_width, spec.inset].iter().all(|n| n.is_finite() && *n >= 0.0)
                                && spec.progress.is_finite() && (0.0..=1.0).contains(&spec.progress)
                                && spec.progress_duration_ms.is_finite() && spec.progress_duration_ms >= 0.0
                                && spec.progress_duration_ms <= f64::from(f32::MAX)
                                && spec.snap_points.iter().all(|n| n.is_finite()), "Invalid CanvasRange");
                            super::canvas::Drawing::Range {
                                id: NodeIdentity(child_id), bounds, spec,
                                fill: canvas_colour(props, prop!("fill"))?.unwrap_or(super::Colour::WHITE),
                                inner_fill: colour(range.get("innerFill"), "innerFill")?.unwrap_or(super::Colour::WHITE),
                                progress_fill: colour(range.get("progressFill"), "progressFill")?.unwrap_or(super::Colour::WHITE),
                                seek_event: props.flag(prop!("onRangeSeek"), false),
                                start_event: props.flag(prop!("onRangeStart"), false),
                                commit_event: props.flag(prop!("onRangeCommit"), false),
                                snapshot_event: props.flag(prop!("onRangeSnapshot"), false),
                            }
                        },
                        HostKind::CanvasRectangle => super::canvas::Drawing::Rectangle {
                            bounds,
                            fill: canvas_colour(props, prop!("fill"))?,
                            stroke: canvas_colour(props, prop!("stroke"))?,
                            stroke_width: number(props, prop!("strokeWidth"))?.unwrap_or(1.0),
                            action: handler(child_id, props, prop!("onPress")),
                            long_action: handler(child_id, props, prop!("onLongPress")),
                            drag_action: handler(child_id, props, prop!("onDragEnter")),
                            drag_start: handler(child_id, props, prop!("onDragStart")),
                            drag_end: handler(child_id, props, prop!("onDragEnd")),
                            double_action: handler(child_id, props, prop!("onDoubleTap")),
                            swipe: props.flag(prop!("onSwipe"), false).then_some(NodeIdentity(child_id)),
                            haptic: props.flag(prop!("haptic"), true),
                        },
                        HostKind::CanvasText => super::canvas::Drawing::Text {
                            bounds,
                            text: string(props, prop!("text")).unwrap_or_default().to_owned(),
                            size: number(props, prop!("size"))?.unwrap_or(26.0),
                            tabular_numbers: props.flag(prop!("tabularNumbers"), false),
                            colour: canvas_colour(props, prop!("colour"))?.unwrap_or(super::Colour::WHITE),
                            align: match string(props, prop!("align")).unwrap_or("center") {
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
                Node { identity: NodeIdentity(id), kind: NodeKind::Canvas { width, height, drawings }.into() }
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
                let HostProps::List(list) = &host.props else { bail!("List requires metadata"); };
                let count = list.keys.len();
                let rows = super::list::ListRows::React { keys: list.keys.clone(), versions: list.content_versions.clone() };
                let start = props.get(prop!("start")).and_then(Json::as_u64).context("List requires start")? as usize;
                let revision = props.get(prop!("revision")).and_then(Json::as_u64).context("List requires revision")?;
                let gap = number(props, prop!("gap"))?.unwrap_or(0.0);
                ensure!(gap >= 0.0 && ((40.0 + gap) * count as f32).is_finite()
                    && count <= 1_000_000 && start <= count && host.children.len <= count - start,
                    "invalid List dimensions");
                Node {
                    identity: NodeIdentity(id),
                    kind: NodeKind::ReactList {
                        children: self.children(host, depth)?, start, rows, revision, gap,
                        follow_end: props.flag(prop!("followEnd"), false),
                    }.into(),
                }
            },

            HostKind::Navigator | HostKind::Tab => {
                let mut children = self.children(host, depth)?;
                ensure!(children.len() <= 1, "{:?} requires one screen", host.kind);
                return Ok(children.pop());
            }
            HostKind::Tabs => {
                let active = props
                    .get(prop!("active"))
                    .and_then(Json::as_u64)
                    .context("Tabs requires an active index")?;
                ensure!(
                    active < host.children.len as u64,
                    "invalid active tab"
                );
                let mut tabs = Vec::with_capacity(host.children.len);
                for (id, tab) in self.child_nodes(host) {
                    ensure!(tab.kind == HostKind::Tab, "Tabs requires Tab children");
                    tabs.push(Tab::new(
                        self.icon(string(tab.props.object(), prop!("icon")).context("Tab requires an icon")?)?,
                        event(id, prop!("onPress"), vec![]),
                        self.render_node(id, tab, depth + 1)?
                            .unwrap_or_else(empty_screen),
                    ));
                }
                Node::tabs_with_value(super::included(supported!("tabs"))?, active as usize, tabs)
            }
            HostKind::Confirmation => {
                let title = string(props, prop!("title")).context("Confirmation requires title")?;
                let label = string(props, prop!("confirmLabel")).context("Confirmation requires confirmLabel")?;
                ensure!(props.flag(prop!("onConfirm"), false), "Confirmation requires onConfirm");
                let mut screen = Node::screen(
                    self.children(host, depth)?,
                    Some(title.to_owned()),
                    false,
                );
                if let NodeKind::Screen(screen) = screen.kind_mut() {
                    screen.footer = vec![(label.to_owned(),
                        (!props.flag(prop!("pending"), false))
                            .then(|| event(id, prop!("onConfirm"), vec![])))];
                }
                screen
            }
            #[cfg(feature = "ui-messages")]
            HostKind::ConversationComposer => {
                ensure!((2..=3).contains(&host.children.len), "Composer requires two or three children");
                Node { identity: NodeIdentity(id), kind: NodeKind::ConversationComposer { children: self.children(host, depth)? }.into() }
            },
            #[cfg(feature = "ui-messages")]
            HostKind::MessageContent => {
                ensure!(cfg!(feature = "ui-messages"), "native component is not included in this build");
                return self.render_message(id, host);
            }
            #[cfg(feature = "ui-messages")]
            HostKind::Message => Node { identity: NodeIdentity(id), kind: NodeKind::Message { children: self.children(host, depth)?, outgoing: props.flag(prop!("outgoing"), false) }.into() },
            #[cfg(feature = "ui-messages")]
            HostKind::MessageQuote => Node { identity: NodeIdentity(id), kind: NodeKind::MessageQuote { children: self.children(host, depth)? }.into() },
            HostKind::LinkPreview => Node { identity: NodeIdentity(id), kind: NodeKind::LinkPreview { support: super::included(supported!("link-preview"))?, children: self.children(host, depth)? }.into() },
            #[cfg(feature = "ui-playing")]
            HostKind::PlayingTransport => {
                let loading = props.flag(prop!("loading"), false);
                ensure!(!loading || host.children.len == 3, "Loading transport requires three controls");
                Node { identity: NodeIdentity(id), kind: NodeKind::PlayingTransport { children: self.children(host, depth)?, loading }.into() }
            },
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            HostKind::PlayingLayout => {
                ensure!(host.children.len == 2, "Playing layout requires content and actions");
                Node { identity: NodeIdentity(id), kind: NodeKind::PlayingLayout {
                    children: self.children(host, depth)?,
                    centred: props.flag(prop!("centered"), false),
                    hide_controls: props.flag(prop!("hideControls"), false),
                    bleed: props.flag(prop!("bleed"), false),
                }.into() }
            },
            #[cfg(feature = "ui-playing")]
            HostKind::PlayingLabel => Node { identity: NodeIdentity(id), kind: NodeKind::PlayingLabel {
                text: string(props, prop!("text")).unwrap_or_default().to_owned(),
                size: number(props, prop!("size"))?.unwrap_or(22.0),
            }.into() },
            HostKind::Pressable => Node { identity: NodeIdentity(id), kind: NodeKind::Pressable {
                gestures: gestures(id, props),
                haptic: props.flag(prop!("haptic"), true),
                selected: props.flag(prop!("selected"), false),
                long_action: handler(id, props, prop!("onLongPress")),
                children: self.children(host, depth)?, action: handler(id, props, prop!("onPress")),
            }.into() },
            HostKind::CaptureReadout => Node { identity: NodeIdentity(id), kind: NodeKind::CaptureReadout {
                support: super::included(supported!("capture"))?,
                controller: props.get(prop!("controller")).and_then(Json::as_u64).filter(|id| *id > 0 && *id <= 9_007_199_254_740_991).context("Invalid capture controller")?,
                kind: match string(props, prop!("kind")) {
                    Some("recorder") => CaptureKind::Recording,
                    Some("level") => CaptureKind::Level,
                    Some("pitch") => CaptureKind::Pitch,
                    _ => bail!("Invalid capture readout"),
                },
            }.into() },
            HostKind::PitchIndicator => Node { identity: NodeIdentity(id), kind: NodeKind::PitchIndicator {
                support: super::included(supported!("pitch"))?,
                cents: props.get(prop!("cents")).filter(|value| !value.is_null()).map(|value| {
                    let cents = value.as_f64().context("PitchIndicator requires numeric cents")?;
                    ensure!(cents.is_finite(), "PitchIndicator requires finite cents");
                    Ok(cents.clamp(-50.0, 50.0) as f32)
                }).transpose()?,
            }.into() },
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            HostKind::PlayingProgress => Node { identity: NodeIdentity(id), kind: NodeKind::PlayingProgress {
                position: playback_seconds(props, prop!("position"), 1.0)?, duration: playback_seconds(props, prop!("duration"), 1.0)?, seek: props.flag(prop!("onSeek"), false),
                playing: props.flag(prop!("playing"), false),
                style: if props.flag(prop!("showTimes"), false) { ProgressStyle::Times } else { ProgressStyle::Bar },
                clock: props.get(prop!("clock")).and_then(Json::as_u64), speed: playback_speed(props)?,
            }.into() },
            HostKind::RowTitle => Node { identity: NodeIdentity(id), kind: NodeKind::RowTitle {
                support: super::included(supported!("row"))?,
                size: number(props, prop!("size"))?.unwrap_or(26.0),
                text: string(props, prop!("text")).unwrap_or_default().to_owned(),
                max_lines: number(props, prop!("maxLines"))?.map(|value| value.max(1.0) as u32),
                children: self.children(host, depth)?,
            }.into() },
            HostKind::Row => Node {
                identity: NodeIdentity(id),
                kind: NodeKind::Row {
                    support: super::included(supported!("row"))?,
                    children: self.children(host, depth)?,
                    has_image: props.flag(prop!("hasImage"), false),
                    selected: props.flag(prop!("selected"), false),
                    long_action: handler(id, props, prop!("onLongPress")),
                    action: handler(id, props, prop!("onPress")),
                }.into(),
            },
            HostKind::RowContent => self.render_row(id, props)?,
            HostKind::Avatar => self.render_avatar(id, props)?,
            #[cfg(feature = "ui-lists")]
            HostKind::MediaGridRow => {
                ensure!(host.children.len <= 3, "Media grid rows have at most three cells");
                Node { identity: NodeIdentity(id), kind: NodeKind::MediaGridRow { children: self.children(host, depth)? }.into() }
            },
            #[cfg(feature = "ui-lists")]
            HostKind::MediaCell => {
                let src = string(props, prop!("src")).context("Media cell requires a source")?;
                ensure!(src.starts_with("ink-media://") || src.starts_with("ink-file://"), "Media cells require a media or managed file source");
                Node { identity: NodeIdentity(id), kind: NodeKind::MediaCell {
                    support: super::image_support()?,
                    source: ImageSource::Native("files".into(), src.to_owned()),
                    selected: props.flag(prop!("selected"), false),
                    dimmed: props.flag(prop!("dimmed"), false),
                    video: props.flag(prop!("video"), false),
                    check: self.icon(string(props, prop!("checkIcon")).context("Media cell requires a check icon")?)?,
                    play: self.icon(string(props, prop!("videoIcon")).context("Media cell requires a video icon")?)?,
                    action: handler(id, props, prop!("onPress")),
                    long_action: handler(id, props, prop!("onLongPress")),
                }.into() }
            },
            HostKind::Screen | HostKind::MediaPickerScreen => {
                let left_action = string(props, prop!("leftIcon")).map(|icon| {
                    ensure!(props.flag(prop!("onLeftPress"), false), "Screen left action requires onPress");
                    Ok((self.icon(icon)?, event(id, prop!("onLeftPress"), vec![])))
                }).transpose()?;
                let right_action = string(props, prop!("rightIcon")).map(|icon| {
                    ensure!(props.flag(prop!("onRightPress"), false), "Screen right action requires onPress");
                    Ok((self.icon(icon)?, event(id, prop!("onRightPress"), vec![])))
                }).transpose()?;
                let background = canvas_colour(props, prop!("background"))?.map(super::Colour::to_linear);
                let title_action = props.flag(prop!("onTitlePress"), false).then(|| -> Result<_> {
                    Ok((string(props, prop!("titleIcon")).map(|icon| self.icon(icon)).transpose()?, event(id, prop!("onTitlePress"), vec![])))
                }).transpose()?;
                let action_bar = match props.get(prop!("bottomActions")).filter(|_| uses!("action-bar")) {
                    Some(Json::Array(items)) => {
                        ensure!(items.len() <= 3, "Action bars have at most three items");
                        items.iter().enumerate().map(|(index, item)| {
                            if item.is_null() { return Ok(None); }
                            let icon = item.get("icon").and_then(Json::as_str).map(|icon| self.icon(icon)).transpose()?;
                            let label = item.get("label").and_then(Json::as_str).map(str::to_owned);
                            ensure!(icon.is_some() || label.is_some(), "Action bar items need an icon or label");
                            let name = [prop!("onAction0"), prop!("onAction1"), prop!("onAction2")][index];
                            let action = (props.flag(name, false) && item.get("disabled") != Some(&Json::Bool(true)))
                                .then(|| event(id, name, vec![]));
                            Ok(Some(super::ActionBarItem { icon, label, action }))
                        }).collect::<Result<Vec<_>>>()?
                    }
                    Some(Json::Null) | None => Vec::new(),
                    Some(_) => bail!("invalid action bar"),
                };
                let footer = match props.get(prop!("footerItems")).filter(|_| uses!("footer")) {
                    Some(Json::Array(items)) => {
                        ensure!(items.len() <= 5, "Screens have at most five footer actions");
                        items.iter().enumerate().map(|(index, item)| {
                            let label = item.as_str().context("Footer actions need a label")?;
                            let name = [prop!("onFooter0"), prop!("onFooter1"), prop!("onFooter2"), prop!("onFooter3"), prop!("onFooter4")][index];
                            Ok((label.to_owned(), handler(id, props, name)))
                        }).collect::<Result<Vec<_>>>()?
                    }
                    Some(Json::Null) | None => Vec::new(),
                    Some(_) => bail!("invalid footer actions"),
                };
                let props = ScreenProps::read(props)?;
                let mut state = None;
                for (child_id, child) in self.child_nodes(host) {
                    if !child.hidden && child.kind == HostKind::ScreenState {
                        state = Some((child_id, child));
                        break;
                    }
                }
                let mut screen = if let Some((state_id, state)) = state {
                    let state = state.props.object();
                    let message = string(state, prop!("message")).context("Screen state requires a message")?;
                    let mut screen = Node::screen(
                        vec![Node::text(message.into(), Some(18.0), TextAlign::Centre, None, TextStyle::default())],
                        props.title,
                        true,
                    );
                    if let Some(label) = string(state, prop!("retryLabel")) {
                        ensure!(state.flag(prop!("onRetry"), false), "Error state requires onRetry");
                        if let NodeKind::Screen(screen) = screen.kind_mut() {
                            screen.footer = vec![(label.to_owned(), (!state.flag(prop!("disabled"), false))
                                .then(|| event(state_id, prop!("onRetry"), vec![])))];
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
                if let NodeKind::Screen(screen) = screen.kind_mut() {
                    if state.is_none() {
                        for (_, child) in self.child_nodes(host) {
                            if !child.hidden && child.kind == HostKind::ScreenOverlay {
                                screen.overlay.extend(self.children(child, depth + 1)?);
                            }
                        }
                    }
                    // An error keeps its own action, which tries again.
                    if screen.footer.is_empty() { screen.footer = footer; }
                    screen.background = background;
                    screen.back = props.back;
                    screen.wide = props.wide;
                    screen.bottom_inset = props.bottom_inset.unwrap_or(true);
                    screen.pinned_header = state.is_none() && props.pinned_header;
                    screen.header_gap = props.header_gap;
                    screen.gap = props.gap;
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
                let axis = match string(props, prop!("axis")).unwrap_or("vertical") {
                    "vertical" => Axis::Vertical,
                    "horizontal" => Axis::Horizontal,
                    value => bail!("unsupported stack axis {value}"),
                };
                let align = match string(props, prop!("align")).unwrap_or("start") {
                    "start" => Alignment::Start,
                    "center" => Alignment::Centre,
                    "end" => Alignment::End,
                    "stretch" => Alignment::Stretch,
                    value => bail!("unsupported stack alignment {value}"),
                };
                let justify = match string(props, prop!("justify")).unwrap_or("start") {
                    "start" => Justification::Start,
                    "center" => Justification::Centre,
                    "end" => Justification::End,
                    "space-between" => Justification::SpaceBetween,
                    value => bail!("unsupported stack justification {value}"),
                };
                let stack = Node::stack(
                    self.children(host, depth)?,
                    axis,
                    number(props, prop!("gap"))?,
                    align,
                    justify,
                );
                let gestures = gestures(id, props);
                let on_press = props.flag(prop!("onPress"), false);
                let long_action = handler(id, props, prop!("onLongPress"));
                if on_press || gestures != super::Gestures::default() || long_action.is_some() {
                    Node { identity: NodeIdentity(id), kind: NodeKind::Pressable {
                        haptic: props.flag(prop!("haptic"), true),
                        selected: false,
                        action: on_press.then(|| event(id, prop!("onPress"), vec![])),
                        long_action,
                        children: vec![stack],
                        gestures,
                    }.into() }
                } else {
                    stack
                }
            }
            #[cfg(feature = "text-input")]
            HostKind::TextInput => {
                ensure!(cfg!(feature = "text-input"), "native component is not included in this build");
                let action = match string(props, prop!("action")).unwrap_or("search") {
                    "return" => TextInputAction::Return,
                    "search" => TextInputAction::Search,
                    "done" => TextInputAction::Done,
                    value => bail!("unsupported input action {value}"),
                };
                let mode = match string(props, prop!("inputMode")).unwrap_or("text") {
                    "text" => TextInputMode::Text,
                    "numeric" => TextInputMode::Numeric,
                    "plain" => TextInputMode::Plain,
                    "password" => TextInputMode::Password,
                    value => bail!("unsupported input mode {value}"),
                };
                ensure!(action != TextInputAction::Return || !matches!(mode, TextInputMode::Numeric | TextInputMode::Password),
                    "numeric and password inputs require a search or done action");
                Node::text_input(
                    string(props, prop!("placeholder")).unwrap_or(""),
                    self.inputs
                        .get(&id)
                        .context("TextInput has no native state")?
                        .state,
                    action,
                    props.flag(prop!("autoFocus"), false),
                    mode,
                    string(props, prop!("prefix")).unwrap_or("").to_owned(),
                    string(props, prop!("suffix")).unwrap_or("").to_owned(),
                    self.icon("close")?,
                )
            },
            HostKind::Barcode => {
                let value = string(props, prop!("value")).context("Barcode requires a value")?;
                let format = string(props, prop!("format")).context("Barcode requires a format")?;
                let size = number(props, prop!("size"))?.context("Barcode requires a size")?;
                ensure!(size > 0.0 && size <= 1080.0, "Invalid barcode size");
                let source = ink_protocol::json::write(&Json::object([
                    ("value", value.into()),
                    ("format", format.into()),
                    ("size", f64::from(size).into()),
                    ("showValue", props.flag(prop!("showValue"), false).into()),
                ]));
                Node::image(
                    super::image_support()?,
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
                let controller = match props.get(prop!("controller")) {
                    None | Some(Json::Null) => None,
                    Some(value) => {
                        let id = value.as_i64().context("Invalid video controller")?;
                        ensure!((1..=9_007_199_254_740_991).contains(&id), "Invalid video controller");
                        Some(ControllerId::new((-id) as usize))
                    }
                };
                Node { identity: NodeIdentity(0), kind: NodeKind::VideoView {
                    controller,
                    loading: props.flag(prop!("loading"), false),
                }.into() }
            },
            #[cfg(feature = "maps")]
            HostKind::MapView => {
                ensure!(cfg!(feature = "maps"), "native component is not included in this build");
                let id = props.get(prop!("controller")).and_then(Json::as_i64)
                    .context("Map requires a controller")?;
                ensure!((1..=9_007_199_254_740_991).contains(&id), "Invalid map controller");
                Node::map_view(ControllerId::new((-id) as usize))
            },
            #[cfg(feature = "camera")]
            HostKind::CameraPreview => {
                ensure!(cfg!(feature = "camera"), "native component is not included in this build");
                let id = props
                    .get(prop!("controller"))
                    .and_then(Json::as_i64)
                    .context("Camera preview requires a controller")?;
                ensure!(
                    (1..=9_007_199_254_740_991).contains(&id),
                    "Invalid camera controller"
                );
                let kind = match string(props, prop!("kind")) {
                    Some("photo") => CameraPreviewKind::Photo,
                    Some("scanner") => CameraPreviewKind::Scanner,
                    _ => bail!("Invalid camera preview kind"),
                };
                Node::camera_preview(ControllerId::new((-id) as usize), kind)
            },
            HostKind::Image => {
                let src = string(props, prop!("src")).context("Image requires a source")?;
                let avatar = props.flag(prop!("avatar"), false)
                    .then(|| props.flag(prop!("unread"), false));
                let fallback = match avatar { Some(_) => Some(super::ImageAsset::new(super::included(supported!("avatar"))?, u64::MAX - 1, 256, 256, include_bytes!("avatar.rgba.zlib"))), None => None };
                let source = if src.is_empty() && avatar.is_some() {
                    ImageSource::Asset(fallback.clone().unwrap())
                } else { image_source(src)? };
                let width = number(props, prop!("width"))?.context("Image requires a width")?;
                let height = number(props, prop!("height"))?.context("Image requires a height")?;
                ensure!(
                    width > 0.0 && height > 0.0,
                    "Image dimensions must be positive"
                );
                let fit = match string(props, prop!("fit")).unwrap_or("contain") {
                    "contain" => ImageFit::Contain,
                    "cover" => ImageFit::Cover,
                    value => bail!("unsupported image fit {value}"),
                };
                let mut node = Node::image(
                    super::image_support()?,
                    source,
                    fallback,
                    props.flag(prop!("bleed"), false),
                    props.flag(prop!("zoomable"), false),
                    width,
                    height,
                    fit,
                );
                if let NodeKind::Image { preload, retain_while_loading, looping, fill_width, avatar: image_avatar, rotation, background, crop, crop_events, horizontal_guides, overlay, press, swipe, video, play_icon, .. } = node.kind_mut() {
                    *play_icon = props.flag(prop!("playIcon"), false);
                    *press = handler(id, props, prop!("onPress"));
                    *video = match props.get(prop!("videoController")) {
                        None | Some(Json::Null) => None,
                        Some(value) => {
                            ensure!(cfg!(feature = "video"), "native component is not included in this build");
                            let id = value.as_i64().context("Invalid video controller")?;
                            ensure!((1..=9_007_199_254_740_991).contains(&id), "Invalid video controller");
                            Some(ControllerId::new((-id) as usize))
                        }
                    };
                    *swipe = props.flag(prop!("onSwipe"), false).then(|| (
                        props.flag(prop!("hasNext"), true),
                        props.flag(prop!("hasPrevious"), true),
                    ));
                    if let Some(value) = props.get(prop!("overlay")) {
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
                    if let Some(value) = props.get(prop!("horizontalGuides")) {
                        *horizontal_guides = items(value, |guide| guide.as_f64().map(|guide| guide as f32))
                            .context("Image guides require an array of numbers")?.into();
                        ensure!(horizontal_guides.iter().all(|position| (0.0..=1.0).contains(position)), "Image guide positions must be between 0 and 1");
                    }
                    *crop_events = props.flag(prop!("onCropChange"), false);
                    if let Some(value) = props.get(prop!("crop")) {
                        let value = value.as_object().context("Image crop requires an object")?;
                        let zoom = value.get("zoom").and_then(Json::as_f64).context("Image crop requires zoom")? as f32;
                        let x = value.get("x").and_then(Json::as_f64).context("Image crop requires x")? as f32;
                        let y = value.get("y").and_then(Json::as_f64).context("Image crop requires y")? as f32;
                        ensure!((1.0..=4.0).contains(&zoom) && (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y), "Invalid image crop");
                        ensure!(fit == ImageFit::Cover && props.flag(prop!("zoomable"), false), "Image crop requires zoomable cover");
                        *crop = Some(super::ImageCrop { zoom, x, y });
                    }
                    *rotation = number(props, prop!("rotation"))?.map(|value| {
                        ensure!([0.0, 90.0, 180.0, 270.0].contains(&value), "Image rotation must be 0, 90, 180 or 270");
                        Ok(value as u16)
                    }).transpose()?;
                    *background = canvas_colour(props, prop!("background"))?.map(super::Colour::to_linear);
                    *image_avatar = avatar;
                    *fill_width = props.flag(prop!("fillWidth"), false);
                    *looping = props.flag(prop!("loop"), false);
                    *retain_while_loading = props.flag(prop!("retainWhileLoading"), false);
                    if let Some(sources) = props.get(prop!("preload")).and_then(Json::as_array) {
                        *preload = sources.iter().take(2).map(|source| {
                            image_source(source.as_str().context("Preloaded images require a source")?)
                        }).collect::<Result<_>>()?;
                    }
                }
                node
            }
            HostKind::Icon => {
                let tone = match string(props, prop!("tone")).unwrap_or("primary") {
                    "primary" => Tone::Primary,
                    "muted" => Tone::Muted,
                    value => bail!("unsupported icon tone {value}"),
                };
                let name = string(props, prop!("name")).context("Icon requires a name")?;
                let mask = self.icon(name)?;
                let (name, filled) = icon_reference(name);
                let bounds = if props.flag(prop!("tight"), false) {
                    let variants = self.icons.get(name).context("missing icon variants")?;
                    let cache = if filled { &variants.filled_bounds } else { &variants.outlined_bounds };
                    *cache.get_or_init(|| mask.content_bounds())
                } else { None };
                Node { identity: NodeIdentity(id), kind: NodeKind::Icon {
                    mask, size: number(props, prop!("size"))?.unwrap_or(28.0), tone, bounds,
                }.into() }
            }
            HostKind::Toggle => {
                let value = props
                    .get(prop!("value"))
                    .and_then(Json::as_bool)
                    .context("Toggle requires a boolean value")?;
                ensure!(
                    props.flag(prop!("onChange"), false),
                    "Toggle requires onChange"
                );
                Node {
                    identity: NodeIdentity(id),
                    kind: NodeKind::Toggle {
                        support: super::included(supported!("toggle"))?,
                        subtitle: string(props, prop!("subtitle")).map(str::to_owned),
                        label: string(props, prop!("label"))
                            .context("Toggle requires a label")?
                            .to_owned(),
                        value,
                        action: (!props.flag(prop!("disabled"), false))
                            .then(|| event(id, prop!("onChange"), vec![Json::Bool(!value)])),
                        off: Mask::toggle_circle(false),
                        on: Mask::toggle_circle(true),
                    }.into(),
                }
            }
            HostKind::Button | HostKind::Field => {
                let mut label = String::new();
                for (id, child) in self.child_nodes(host) {
                    self.append_text(id, child, depth + 1, &mut label, None)?;
                }
                let action = (props.flag(prop!("onPress"), false)
                    && !props.flag(prop!("disabled"), false))
                .then(|| event(id, prop!("onPress"), vec![]));
                if host.kind == HostKind::Field {
                    let mut field = Node::field(
                        super::included(supported!("field"))?,
                        string(props, prop!("label")).context("Field requires a label")?,
                        label,
                        action,
                    );
                    if let NodeKind::Field { disabled, .. } = field.kind_mut() {
                        *disabled = props.flag(prop!("disabled"), false);
                    }
                    field
                } else {
                    let mut button = Node::button(
                        label,
                        string(props, prop!("icon"))
                            .map(|name| self.icon(name))
                            .transpose()?,
                        props.flag(prop!("selected"), false),
                        action,
                    );
                    if let NodeKind::Button { action, long_action, .. } = button.kind_mut() {
                        *long_action = (action.is_some() && props.flag(prop!("onLongPress"), false))
                            .then(|| event(id, prop!("onLongPress"), vec![]));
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
}

impl Engine {
    // Fixed-width, single-line text cannot change measured bounds. Other nodes
    // keep the normal layout path, including links and pressable wrappers.
    fn fixed_text_patches(&mut self, patches: &[Option<Node>]) -> Option<Vec<(usize, super::SmolStr)>> {
        let mut result = Vec::with_capacity(patches.len());
        if !sets!("width") || !sets!("maxLines") { return None; }
        for patch in patches {
            let node = patch.as_ref()?;
            let NodeKind::Text { width: Some(width), text, font_size, align, max_lines: Some(1), style, links, strikethrough: false, line_height, scroll: false } = &*node.kind else { return None; };
            let previous = self.fixed_text_runs.get(&node.identity)?;
            if !links.is_empty() || *align == TextAlign::Justify || previous.width != *width || previous.font_size != *font_size
                || previous.align != *align || previous.style != *style || previous.line_height != *line_height { return None; }
            let run = previous.run;
            let rect = self.scene.text[run].rect;
            let lines = Self::wrap_lines(text, self.scaled_font(font_size.unwrap_or(super::DEFAULT_TEXT_SIZE)), rect.width, Some(1), *style, &[], 0.0);
            if lines.len() != 1 { return None; }
            result.push((run, lines[0].text.clone()));
        }
        Some(result)
    }
}

struct ScreenProps {
    bottom_inset: Option<bool>,
    title: Option<String>,
    back: bool,
    wide: bool,
    centered: bool,
    pinned_header: bool,
    header_gap: Option<f32>,
    gap: Option<f32>,
    pinned_footer: bool,
    scroll_bar: Option<String>,
    immersive: bool,
    overlay_bars: bool,
}

impl ScreenProps {
    fn read(props: &Props) -> Result<Self> {
        let flag = |key| optional(props, key, Json::as_bool).map(Option::unwrap_or_default);
        Ok(Self {
            bottom_inset: optional(props, prop!("bottomInset"), Json::as_bool)?,
            title: optional(props, prop!("title"), |value| value.as_str().map(str::to_owned))?,
            back: optional(props, prop!("back"), Json::as_bool)?.unwrap_or(true),
            wide: flag(prop!("wide"))?,
            centered: flag(prop!("centered"))?,
            pinned_header: flag(prop!("pinnedHeader"))?,
            header_gap: number(props, prop!("headerGap"))?,
            gap: number(props, prop!("gap"))?,
            pinned_footer: flag(prop!("pinnedFooter"))?,
            scroll_bar: optional(props, prop!("scrollBar"), |value| value.as_str().map(str::to_owned))?,
            immersive: flag(prop!("immersive"))?,
            overlay_bars: flag(prop!("overlayBars"))?,
        })
    }
}

/// An element's properties, or those of an object within one.
trait Named<K> {
    fn named(&self, key: K) -> Option<&Json>;
}

impl Named<Prop> for Props {
    fn named(&self, key: Prop) -> Option<&Json> { self.get(key) }
}

#[cfg(any(feature = "ui-lists", feature = "ui-messages"))]
impl Named<&str> for Map {
    fn named(&self, key: &str) -> Option<&Json> { self.get(key) }
}

/// An absent or null property is None, and one of another kind is an error.
fn optional<'a, K: Copy + Display, T>(
    props: &'a impl Named<K>, key: K, read: impl FnOnce(&'a Json) -> Option<T>,
) -> Result<Option<T>> {
    match props.named(key) {
        None | Some(Json::Null) => Ok(None),
        Some(value) => read(value).map(Some).ok_or_else(|| error!("invalid {key}")),
    }
}

#[cfg(any(feature = "ui-lists", feature = "ui-messages"))]
fn required<'a, K: Copy + Display, T>(
    props: &'a impl Named<K>, key: K, read: impl FnOnce(&'a Json) -> Option<T>,
) -> Result<T> {
    props.named(key).and_then(read).ok_or_else(|| error!("invalid {key}"))
}

/// An array whose every item `read` accepts.
fn items<T>(value: &Json, read: impl FnMut(&Json) -> Option<T>) -> Option<Vec<T>> {
    value.as_array()?.iter().map(read).collect()
}

pub(super) fn event_value(id: usize, name: Prop, args: Vec<Json>) -> Json {
    Json::object([("type", "event".into()), ("id", id.into()), ("name", name.name().into()), ("args", args.into())])
}

fn string(props: &Props, key: Prop) -> Option<&str> {
    props.get(key).and_then(Json::as_str)
}

#[cfg(any(feature = "ui-playing", feature = "video"))]
fn playback_seconds(props: &Props, key: Prop, units_per_second: f64) -> Result<f32> {
    let Some(value) = props.get(key) else { return Ok(0.0); };
    let value = value.as_f64().ok_or_else(|| error!("invalid playback {key}"))? / units_per_second;
    ensure!(value.is_finite() && value >= 0.0 && value <= f32::MAX as f64, "invalid playback {key}");
    Ok(value as f32)
}

fn number(props: &Props, key: Prop) -> Result<Option<f32>> {
    props
        .get(key)
        .map(|value| {
            let value = value.as_f64().ok_or_else(|| error!("invalid {key}"))?;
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

fn canvas_colour(props: &Props, key: Prop) -> Result<Option<super::Colour>> {
    colour(props.get(key), key)
}

fn colour(value: Option<&Json>, key: impl Display) -> Result<Option<super::Colour>> {
    let Some(value) = value else { return Ok(None); };
    let hex = value.as_str().and_then(|value| value.strip_prefix('#'))
        .filter(|value| value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| error!("{key} must be a #RRGGBB colour"))?;
    let rgb = u32::from_str_radix(hex, 16)?;
    Ok(Some(super::Colour::rgb(
        ((rgb >> 16) & 255) as f32 / 255.0,
        ((rgb >> 8) & 255) as f32 / 255.0,
        (rgb & 255) as f32 / 255.0,
    )))
}

pub(super) fn event(id: usize, name: Prop, args: Vec<Json>) -> Action {
    Action::Event(Event { id, name, args, source: id }.into())
}

/// Collects the nodes which are to be replaced or have such a node beneath them, parents first, until all of `ids`
/// are found. Returns how many are left to find.
fn find_nodes(node: &Node, ids: &[usize], mut left: usize, found: &mut Vec<*const Node>) -> usize {
    if left == 0 { return 0; }
    let (before, at) = (left, found.len());
    found.push(node);
    if ids.binary_search(&node.identity.0).is_ok() { return left - 1; }
    let mut visit = |child: &Node| left = find_nodes(child, ids, left, found);
    match &*node.kind {
        #[cfg(feature = "ui-messages")]
        NodeKind::ConversationComposer { children, .. }
        | NodeKind::Message { children, .. }
        | NodeKind::MessageQuote { children, .. } => children.iter().for_each(visit),
        #[cfg(feature = "ui-playing")]
        NodeKind::PlayingTransport { children, .. } => children.iter().for_each(visit),
        #[cfg(any(feature = "ui-playing", feature = "video"))]
        NodeKind::PlayingLayout { children, .. } => children.iter().for_each(visit),
        NodeKind::Pressable { children, .. }
        | NodeKind::RowTitle { children, .. }
        | NodeKind::Row { children, .. }
        | NodeKind::Stack { children, .. } => children.iter().for_each(visit),
        #[cfg(feature = "ui-lists")]
        NodeKind::MediaGridRow { children }
        | NodeKind::ReactList { children, .. } => children.iter().for_each(visit),
        NodeKind::Screen(screen) => screen.children.iter().chain(&screen.overlay).for_each(visit),
        NodeKind::Tabs { tabs, .. } => tabs.iter().for_each(|tab| visit(&tab.screen)),
        _ => {}
    }
    if left == before { found.truncate(at); }
    left
}

fn replace_nodes(node: &mut Node, ids: &[usize], patches: &mut [Option<Node>], reuse: &mut super::reuse::Reuse) {
    let mut found = Vec::new();
    find_nodes(node, ids, ids.len(), &mut found);
    replace_found(node, ids, patches, reuse, &mut found.into_iter().peekable());
}

fn replace_found(node: &mut Node, ids: &[usize], patches: &mut [Option<Node>], reuse: &mut super::reuse::Reuse, found: &mut Peekable<IntoIter<*const Node>>) {
    if found.next_if(|&next| std::ptr::eq(next, node)).is_none() { return; }
    if let Ok(index) = ids.binary_search(&node.identity.0) {
        if let Some(replacement) = patches[index].take() { *node = replacement; }
        return;
    }
    reuse.forget(node);
    let mut visit = |child: &mut Node| replace_found(child, ids, patches, reuse, found);
    match std::sync::Arc::get_mut(&mut node.kind).expect("only the layout cache shares a node") {
        #[cfg(feature = "ui-messages")]
        NodeKind::ConversationComposer { children, .. }
        | NodeKind::Message { children, .. }
        | NodeKind::MessageQuote { children, .. } => children.iter_mut().for_each(visit),
        #[cfg(feature = "ui-playing")]
        NodeKind::PlayingTransport { children, .. } => children.iter_mut().for_each(visit),
        #[cfg(any(feature = "ui-playing", feature = "video"))]
        NodeKind::PlayingLayout { children, .. } => children.iter_mut().for_each(visit),
        NodeKind::Pressable { children, .. }
        | NodeKind::RowTitle { children, .. }
        | NodeKind::Row { children, .. }
        | NodeKind::Stack { children, .. } => children.iter_mut().for_each(visit),
        #[cfg(feature = "ui-lists")]
        NodeKind::MediaGridRow { children }
        | NodeKind::ReactList { children, .. } => children.iter_mut().for_each(visit),
        NodeKind::Screen(screen) => {
            screen.children.iter_mut().chain(&mut screen.overlay).for_each(visit);
        }
        NodeKind::Tabs { tabs, .. } => {
            tabs.iter_mut().for_each(|tab| visit(&mut tab.screen));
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
fn playback_speed(props: &Props) -> Result<f32> {
    let speed = props.get(prop!("speed")).map(|value| value.as_f64().context("invalid playback speed")).transpose()?.unwrap_or(1.0);
    ensure!(speed.is_finite() && (0.25..=4.0).contains(&speed), "invalid playback speed");
    Ok(speed as f32)
}

fn host_enabled(kind: HostKind) -> bool {
    match kind {
        HostKind::Field => uses!("field"),
        HostKind::Toggle => uses!("toggle"),
        HostKind::Tabs => uses!("tabs"),
        HostKind::Row | HostKind::RowTitle | HostKind::RowContent => uses!("row"),
        HostKind::LinkPreview => uses!("link-preview"),
        HostKind::CaptureReadout => uses!("capture"),
        HostKind::PitchIndicator => uses!("pitch"),
        HostKind::Barcode => uses!("barcode"),
        HostKind::MediaPickerScreen => uses!("media-picker"),
        HostKind::Confirmation => uses!("footer"),
        HostKind::CanvasPath => cfg!(feature = "ui-canvas") && uses!("canvas-path"),
        HostKind::Canvas | HostKind::CanvasIcon | HostKind::CanvasRectangle | HostKind::CanvasText => cfg!(feature = "ui-canvas"),
        HostKind::Image => cfg!(feature = "image"),
        HostKind::Avatar => cfg!(feature = "image") && uses!("avatar"),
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

/// The event a control sends when the app handles it.
fn handler(id: usize, props: &Props, name: Prop) -> Option<Action> {
    props.flag(name, false).then(|| event(id, name, vec![]))
}

/// Double-tap and swipe handlers from a host's `onDoubleTap` and `onSwipe` props.
fn gestures(id: usize, props: &Props) -> super::Gestures {
    if !uses!("gestures") { return Default::default(); }
    super::Gestures {
        double_action: handler(id, props, prop!("onDoubleTap")),
        swipe: props.flag(prop!("onSwipe"), false).then_some(NodeIdentity(id)),
    }
}
