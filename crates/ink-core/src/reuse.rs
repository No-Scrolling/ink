//! Reuse layout and primitive ranges for subtrees without external side effects.
use super::*;
use rustc_hash::FxHashMap;
use std::ops::Range;

#[derive(Default)]
pub(super) struct Reuse {
    entries: FxHashMap<NodeIdentity, Entry>,
    output: Output,
    original_text: FxHashMap<usize, SmolStr>,
    #[cfg(feature = "compiled-screen")]
    patched_column: bool,
    scale: f32,
    frame: u64,
    #[cfg(test)]
    disabled: bool,
    #[cfg(test)]
    hits: usize,
}

struct Entry {
    node: Option<Node>,
    measurements: Vec<(Rect, MeasuredSize)>,
    paint: Option<Paint>,
    used: bool,
    checked_frame: u64,
    source: usize,
}

struct Paint {
    context: Context,
    ranges: Ranges,
    frame: u64,
}

#[derive(PartialEq)]
struct Context {
    rect: Rect,
    clip: Rect,
    scrolling: bool,
    light: bool,
}

#[derive(Default)]
struct Output {
    quads: Vec<Quad>,
    lines: Vec<Line>,
    text: Vec<TextRun>,
    masks: Vec<MaskRun>,
    hits: Vec<HitRegion>,
}

struct Ranges {
    quads: Range<usize>,
    lines: Range<usize>,
    text: Range<usize>,
    masks: Range<usize>,
    hits: Range<usize>,
}

impl Ranges {
    fn start(engine: &Engine) -> Self {
        Self {
            quads: engine.scene.quads.len()..0,
            lines: engine.scene.lines.len()..0,
            text: engine.scene.text.len()..0,
            masks: engine.scene.masks.len()..0,
            hits: engine.hit_regions.len()..0,
        }
    }

    fn finish(&mut self, engine: &Engine) {
        self.quads.end = engine.scene.quads.len();
        self.lines.end = engine.scene.lines.len();
        self.text.end = engine.scene.text.len();
        self.masks.end = engine.scene.masks.len();
        self.hits.end = engine.hit_regions.len();
    }

    fn rebase(&mut self, old: &Self, new: &Self) {
        fn rebase(range: &mut Range<usize>, old: &Range<usize>, new: &Range<usize>) {
            range.start = new.start + (range.start - old.start);
            range.end = new.start + (range.end - old.start);
        }
        rebase(&mut self.quads, &old.quads, &new.quads);
        rebase(&mut self.lines, &old.lines, &new.lines);
        rebase(&mut self.text, &old.text, &new.text);
        rebase(&mut self.masks, &old.masks, &new.masks);
        rebase(&mut self.hits, &old.hits, &new.hits);
    }
}

fn children(node: &Node) -> &[Node] {
    match &node.kind {
        NodeKind::Stack { children, .. }
        | NodeKind::Row { children, .. }
        | NodeKind::Pressable { children, .. }
        | NodeKind::LinkPreview { children }
        | NodeKind::RowTitle { children, .. } => children,
        #[cfg(feature = "ui-messages")]
        NodeKind::Message { children, .. }
        | NodeKind::MessageQuote { children } => children,
        _ => &[],
    }
}

// Linked text inherits its enclosing hit region's long-press action. Stateful
// nodes register live resources, so they and their ancestors use normal layout.
fn reusable(node: &Node) -> bool {
    match &node.kind {
        // Scrolling text registers a live marquee.
        NodeKind::Text { links, scroll, .. } => links.is_empty() && !scroll,
        NodeKind::Button { .. }
        | NodeKind::Field { .. }
        | NodeKind::Icon { .. }
        | NodeKind::Toggle { .. }
        | NodeKind::PitchIndicator { .. } => true,
        NodeKind::Stack { .. }
        | NodeKind::Row { .. }
        | NodeKind::Pressable { .. }
        | NodeKind::LinkPreview { .. }
        | NodeKind::RowTitle { .. } => children(node).iter().all(reusable),
        #[cfg(feature = "ui-messages")]
        NodeKind::Message { .. }
        | NodeKind::MessageQuote { .. } => children(node).iter().all(reusable),
        _ => false,
    }
}

impl Reuse {
    #[cfg(feature = "ui-messages")]
    pub(super) fn invalidate_hits(&mut self, changed: Range<usize>) {
        for entry in self.entries.values_mut() {
            if entry.paint.as_ref().is_some_and(|paint| {
                paint.frame == self.frame
                    && paint.ranges.hits.start < changed.end
                    && paint.ranges.hits.end > changed.start
            }) {
                entry.paint = None;
            }
        }
    }

    fn prepare(&mut self, node: &Node) -> bool {
        // Empty stacks still count toward their parent's gaps. Measuring and
        // laying them out is cheaper than creating and pruning cache entries.
        if matches!(&node.kind, NodeKind::Stack { children, .. } if children.is_empty()) {
            return false;
        }
        // Content includes descendants and actions, after React operations and
        // native list patches. Generated nodes can share an owner, so identity
        // alone cannot establish cleanliness, even within the current pass.
        let source = std::ptr::from_ref(node) as usize;
        if let Some(entry) = self.entries.get_mut(&node.identity)
            && ((entry.checked_frame == self.frame && entry.source == source)
                || (!COMPILED_SCREEN && entry.node.as_ref() == Some(node)))
        {
            // Nodes are immutably borrowed from the native tree throughout a
            // layout pass. Validate content once per source node and pass.
            entry.checked_frame = self.frame;
            entry.source = source;
            entry.used = true;
            return true;
        }
        self.entries.remove(&node.identity);
        if !COMPILED_SCREEN && !reusable(node) {
            return false;
        }
        self.entries.insert(
            node.identity,
            Entry {
                node: (!COMPILED_SCREEN).then(|| node.clone()),
                measurements: Vec::new(),
                paint: None,
                used: true,
                checked_frame: self.frame,
                source,
            },
        );
        true
    }

    fn retain_descendants(&mut self, node: &Node, ranges: Option<(&Ranges, &Ranges)>) {
        for child in children(node) {
            if let Some(entry) = self.entries.get_mut(&child.identity) {
                entry.used = true;
                if let Some((old, new)) = ranges
                    && let Some(paint) = &mut entry.paint
                    && paint.frame == self.frame.wrapping_sub(1)
                    && entry.node.as_ref() == Some(child)
                {
                    paint.ranges.rebase(old, new);
                    paint.frame = self.frame;
                }
            }
            self.retain_descendants(child, ranges);
        }
    }
}

impl Engine {
    // A centred column of single-line labels and plain buttons can change
    // width without moving any row vertically. The compiler guarantees that
    // only label contents can change between layout passes.
    #[cfg(feature = "compiled-screen")]
    pub(super) fn patch_compiled_labels(&mut self) -> Option<()> {
        let NodeKind::Screen(screen) = &self.root.kind else {
            return None;
        };
        if self.scroll_max > 0.0 {
            return None;
        }
        let (rows, shrink) = if let [child] = screen.children.as_slice()
            && let NodeKind::Stack {
                children,
                axis: Axis::Vertical,
                align: Alignment::Centre,
                ..
            } = &child.kind
        {
            (children.as_slice(), screen.centred)
        } else if screen.centred {
            (screen.children.as_slice(), false)
        } else {
            return None;
        };
        let inset = self.scaled(CONTENT_INSET_START);
        let available = self.viewport.width as f32 - inset - inset;
        let mut change = None;
        let mut width = 0.0_f32;
        for child in rows {
            let paint = self.reuse.entries.get(&child.identity)?.paint.as_ref()?;
            if paint.ranges.text.len() != 1 {
                return None;
            }
            let index = paint.ranges.text.start;
            let run = &self.scene.text[index];
            match &child.kind {
                NodeKind::Text { text, align, .. }
                    if *align != TextAlign::Justify && text.len() <= 64 && !text.contains('\n') =>
                {
                    let display = text.trim_end();
                    let measured = styled_text_width(display, run.font_size, run.style);
                    if !(measured > 0.0 && measured <= available) {
                        return None;
                    }
                    if run.text != display || run.rect.width != measured {
                        if change.is_some() {
                            return None;
                        }
                        change = Some((index, display, measured));
                    }
                    width = width.max(measured);
                }
                NodeKind::Button {
                    label,
                    underline: false,
                    ..
                } if run.text == *label && paint.context.rect.width < available => {
                    width = width.max(paint.context.rect.width);
                }
                _ => return None,
            }
        }
        let (index, display, measured) = change?;
        self.reuse.patched_column = true;
        self.scene.text[index].text = display.into();
        self.scene.text[index].rect.width = measured;
        if !shrink {
            width = available;
        }
        let origin = cross_position(inset, available, width, Alignment::Centre);
        for child in rows {
            let paint = self.reuse.entries.get(&child.identity)?.paint.as_ref()?;
            let run = &mut self.scene.text[paint.ranges.text.start];
            if matches!(child.kind, NodeKind::Button { .. }) {
                // Keep the same order of floating-point operations as layout_button.
                // Nested centring can move a sibling by a fraction of a pixel.
                let mut rect = paint.context.rect;
                rect.x = cross_position(origin, width, rect.width, Alignment::Centre);
                run.rect.x = rect.x;
                run.rect.width = (rect.x + rect.width - rect.x).max(0.0);
                for region in &mut self.hit_regions[paint.ranges.hits.clone()] {
                    region.rect = rect.intersection(paint.context.clip);
                }
            } else {
                run.rect.x = cross_position(origin, width, run.rect.width, Alignment::Centre);
            }
        }
        self.scene.revision = self.scene.revision.wrapping_add(1);
        Some(())
    }

    // Validate the entire batch before changing any runs. A single reflow
    // can move the other labels and their hit regions.
    pub(super) fn text_patches(
        &self,
        patches: &[Option<Node>],
        stretches: impl Fn(usize) -> bool,
    ) -> Option<Vec<(usize, SmolStr)>> {
        let layout = |node: &Node| match &node.kind {
            NodeKind::Text {
                width,
                font_size,
                align,
                max_lines,
                style,
                links,
                line_height,
                strikethrough: false,
                scroll: false,
                text: _,
            } if links.is_empty() && *align != TextAlign::Justify => {
                Some((*width, *font_size, *align, *max_lines, *style, *line_height))
            }
            _ => None,
        };
        let mut result = Vec::with_capacity(patches.len());
        for patch in patches {
            let node = patch.as_ref()?;
            let NodeKind::Text {
                text,
                width,
                max_lines,
                style,
                ..
            } = &node.kind
            else {
                return None;
            };
            match width {
                Some(_) if *max_lines == Some(1) => {}
                None if stretches(node.identity.0) => {}
                _ => return None,
            }

            let entry = self.reuse.entries.get(&node.identity)?;
            let runs = &entry.paint.as_ref()?.ranges.text;
            if runs.len() != 1 || layout(node)? != layout(entry.node.as_ref()?)? {
                return None;
            }
            let run = &self.scene.text[runs.start];
            // A second line requires layout. Stop there even for a long paragraph.
            let limit = Some(max_lines.unwrap_or(2).min(2));
            let lines =
                Self::wrap_lines(text, run.font_size, run.rect.width, limit, *style, &[], 0.0);
            if lines.len() != 1 {
                return None;
            }
            result.push((runs.start, lines[0].text.clone()));
        }
        Some(result)
    }

    pub(super) fn patch_text_runs(&mut self, patches: Vec<(usize, SmolStr)>) {
        for (run, text) in patches {
            let original = std::mem::replace(&mut self.scene.text[run].text, text);
            self.reuse.original_text.entry(run).or_insert(original);
        }
        self.scene.revision = self.scene.revision.wrapping_add(1);
    }

    pub(super) fn begin_reuse(&mut self) {
        // A compiled tree is immutable during layout. Keep its measurements and
        // label positions for this pass without cloning subtrees for comparison.
        if COMPILED_SCREEN {
            self.reuse.entries.clear();
            return;
        }
        let cache = &mut self.reuse;
        cache.frame = cache.frame.wrapping_add(1);
        if cache.scale != self.viewport.scale {
            cache.entries.clear();
            cache.scale = self.viewport.scale;
        }
        #[cfg(feature = "compiled-screen")]
        let patched = std::mem::take(&mut cache.patched_column);
        for entry in cache.entries.values_mut() {
            #[cfg(feature = "compiled-screen")]
            if patched {
                // The saved output no longer describes the last measured tree.
                entry.paint = None;
            }
            entry.used = false;
        }
        // Two allocations per primitive family. Every ancestor records ranges
        // into this output, rather than retaining another copy of its contents.
        std::mem::swap(&mut cache.output.quads, &mut self.scene.quads);
        std::mem::swap(&mut cache.output.lines, &mut self.scene.lines);
        std::mem::swap(&mut cache.output.text, &mut self.scene.text);
        std::mem::swap(&mut cache.output.masks, &mut self.scene.masks);
        std::mem::swap(&mut cache.output.hits, &mut self.hit_regions);
        // Cached nodes still describe the last layout. A commit may revert a
        // patched label while rebuilding a sibling, reusing the original parent.
        for (run, text) in cache.original_text.drain() {
            cache.output.text[run].text = text;
        }
    }

    pub(super) fn finish_reuse(&mut self) {
        if COMPILED_SCREEN {
            return;
        }
        let frame = self.reuse.frame;
        self.reuse.entries.retain(|_, entry| {
            if entry
                .paint
                .as_ref()
                .is_some_and(|paint| paint.frame != frame)
            {
                entry.paint = None;
            }
            entry.used
        });
    }

    pub(super) fn measure_reused(&mut self, node: &Node, available: Rect) -> MeasuredSize {
        #[cfg(test)]
        if self.reuse.disabled {
            return self.measure_inner(node, available);
        }
        if node.identity.0 == 0 || !self.reuse.prepare(node) {
            return self.measure_inner(node, available);
        }
        // Eligible measurements depend on dimensions, not position. Editors,
        // images and platform surfaces, which can depend on y, are excluded.
        let constraints = Rect {
            x: 0.0,
            y: 0.0,
            ..available
        };
        let cached = self.reuse.entries[&node.identity]
            .measurements
            .iter()
            .find(|(rect, _)| *rect == constraints)
            .map(|(_, size)| *size);
        if let Some(size) = cached {
            if !COMPILED_SCREEN {
                self.reuse.retain_descendants(node, None);
            }
            return size;
        }
        let size = self.measure_inner(node, available);
        self.reuse.prepare(node);
        let measurements = &mut self
            .reuse
            .entries
            .get_mut(&node.identity)
            .unwrap()
            .measurements;
        // Layout may measure one node with several constraints in a single pass.
        if measurements.len() == 8 {
            measurements.remove(0);
        }
        measurements.push((constraints, size));
        size
    }

    pub(super) fn layout_reused(&mut self, node: &Node, rect: Rect, bottom_inset: bool) {
        #[cfg(test)]
        if self.reuse.disabled {
            self.layout_node_inner(node, rect, bottom_inset);
            return;
        }
        if node.identity.0 == 0 || !self.reuse.prepare(node) {
            self.layout_node_inner(node, rect, bottom_inset);
            return;
        }
        let context = Context {
            rect,
            clip: self.clip,
            scrolling: self.scrolling,
            light: self.scene.light,
        };
        let frame = self.reuse.frame;
        let previous = self
            .reuse
            .entries
            .get_mut(&node.identity)
            .unwrap()
            .paint
            .take()
            .filter(|paint| paint.frame == frame.wrapping_sub(1) && paint.context == context);
        let mut ranges = Ranges::start(self);
        if !COMPILED_SCREEN && let Some(paint) = previous {
            #[cfg(test)]
            {
                self.reuse.hits += 1;
            }
            let output = &self.reuse.output;
            self.scene
                .quads
                .extend_from_slice(&output.quads[paint.ranges.quads.clone()]);
            self.scene
                .lines
                .extend_from_slice(&output.lines[paint.ranges.lines.clone()]);
            self.scene
                .text
                .extend_from_slice(&output.text[paint.ranges.text.clone()]);
            self.scene
                .masks
                .extend_from_slice(&output.masks[paint.ranges.masks.clone()]);
            self.hit_regions
                .extend_from_slice(&output.hits[paint.ranges.hits.clone()]);
            ranges.finish(self);
            // A later child edit must still be able to reuse its clean siblings.
            // Rebase descendant ranges when copying an entire parent block.
            self.reuse
                .retain_descendants(node, Some((&paint.ranges, &ranges)));
        } else {
            self.layout_node_inner(node, rect, bottom_inset);
            ranges.finish(self);
        }
        self.reuse.prepare(node);
        self.reuse.entries.get_mut(&node.identity).unwrap().paint = Some(Paint {
            context,
            ranges,
            frame,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    struct Pair {
        incremental: Engine,
        full: Engine,
        trees: [ReactTree; 2],
    }

    impl Pair {
        fn new() -> Self {
            let mut pair = Self {
                incremental: Engine::new(),
                full: Engine::new(),
                trees: std::array::from_fn(|_| ReactTree::default()),
            };
            pair.full.reuse.disabled = true;
            pair.incremental.set_viewport(1080, 1240);
            pair.full.set_viewport(1080, 1240);
            pair
        }

        fn commit(&mut self, operations: Value) {
            self.trees[0]
                .apply(
                    serde_json::from_value(operations.clone()).unwrap(),
                    &mut self.incremental,
                )
                .unwrap();
            self.trees[1]
                .apply(serde_json::from_value(operations).unwrap(), &mut self.full)
                .unwrap();
            // The oracle always takes the original recursive production path,
            // including when React patched text in place.
            self.full.relayout_scene();
            self.check();
        }

        fn check(&self) {
            let mut actual = self.incremental.scene.clone();
            actual.revision = self.full.scene.revision;
            assert_eq!(actual, self.full.scene);
            assert_eq!(
                format!("{:?}", self.incremental.hit_regions),
                format!("{:?}", self.full.hit_regions)
            );
            assert_eq!(
                format!("{:?}", self.incremental.text_inputs),
                format!("{:?}", self.full.text_inputs)
            );
            assert_eq!(
                format!("{:?}", self.incremental.swipe_regions),
                format!("{:?}", self.full.swipe_regions)
            );
            assert_eq!(
                self.incremental.react_list_positions,
                self.full.react_list_positions
            );
            assert_eq!(self.incremental.scroll_max, self.full.scroll_max);
        }
    }

    fn create(id: usize, kind: &str, props: Value, parent: usize) -> Vec<Value> {
        vec![
            json!({"op":"create", "id":id, "type":kind, "props":props}),
            json!({"op":"insert", "id":id, "parent":parent}),
        ]
    }

    #[test]
    fn a_child_edit_reuses_siblings_after_several_clean_parent_frames() {
        let mut pair = Pair::new();
        let mut initial = create(1, "Screen", json!({"title":"Siblings"}), 0);
        initial.extend(create(2, "Stack", json!({"gap":4}), 1));
        for id in 3..9 {
            initial.extend(create(id, "Text", json!({"text":format!("Child {id}")}), 2));
        }
        pair.commit(json!(initial));
        for _ in 0..3 {
            pair.incremental.relayout_scene();
            pair.full.relayout_scene();
            pair.check();
        }
        let before = pair.incremental.reuse.hits;
        pair.commit(json!([{"op":"text","ids":[3],"values":["Changed"]}]));
        assert!(
            pair.incremental.reuse.hits >= before + 5,
            "clean sibling ranges must survive parent reuse"
        );
    }

    #[test]
    fn commits_and_external_invalidations_match_full_layout() {
        let mut pair = Pair::new();
        let mut initial = create(
            1,
            "Screen",
            json!({"title":"Reuse", "pinnedHeader":true}),
            0,
        );
        initial.extend(create(2, "Stack", json!({"gap":7}), 1));
        for id in 10..42 {
            initial.extend(create(
                id,
                "Text",
                json!({"text":format!("Row {id}: café العربية 🙂"), "size":14, "maxLines":2}),
                2,
            ));
        }
        initial.extend(create(
            50,
            "Button",
            json!({"label":"Press", "onPress":true}),
            1,
        ));
        initial.extend(create(51, "#text", json!({"text":"Press"}), 50));
        pair.commit(json!(initial));
        pair.incremental.relayout_scene();
        pair.full.relayout_scene();
        pair.check();
        assert!(
            pair.incremental.reuse.hits > 0,
            "must exercise cached scene ranges"
        );
        let mut seed = 0x8bad_f00du32;
        for step in 0..320 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let id = 10 + (seed as usize % 32);
            match step % 10 {
                0..=3 => pair.commit(json!([{"op":"text", "ids":[id], "values":[format!("{step} changed text {}", "wrapped ".repeat(seed as usize % 11))]}])),
                4 => pair.commit(json!([{"op":"hidden", "id":id, "value":seed & 1 == 0}])),
                5 => pair.commit(json!([{"op":"insert", "id":id, "parent":2, "before":10 + ((id - 9) % 32)}])),
                6 => {
                    for engine in [&mut pair.incremental, &mut pair.full] { engine.set_colour_scheme(seed & 1 == 0); }
                }
                7 => {
                    for engine in [&mut pair.incremental, &mut pair.full] { engine.set_keyboard_inset((seed % 3) * 100); }
                }
                8 => {
                    for engine in [&mut pair.incremental, &mut pair.full] { engine.scroll_by((seed % 300) as f32 - 150.0); }
                }
                _ => {
                    for engine in [&mut pair.incremental, &mut pair.full] {
                        engine.set_viewport(800 + (seed % 3) * 140, 1240);
                        engine.set_display_cutouts(vec![Rect { x: 400.0, y: 0.0, width: (seed % 80) as f32, height: 100.0 }]);
                    }
                }
            }
            pair.check();
        }
    }

    #[test]
    fn reverting_a_patched_label_during_a_rebuild_restores_the_original_text() {
        let mut pair = Pair::new();
        let mut initial = create(1, "Screen", json!({}), 0);
        initial.extend(create(2, "Stack", json!({"align":"stretch"}), 1));
        initial.extend(create(
            3,
            "Text",
            json!({"text":"Ready","width":120,"maxLines":1}),
            2,
        ));
        initial.extend(create(4, "Text", json!({"text":"Footer"}), 1));
        pair.commit(json!(initial));
        for text in ["Waiting", "Done"] {
            pair.commit(json!([{"op":"text","ids":[3],"values":[text]}]));
        }
        pair.commit(json!([
            {"op":"text","ids":[3],"values":["Ready"]},
            {"op":"hidden","id":4,"value":true}
        ]));
        assert_eq!(pair.incremental.scene.text[0].text, "Ready");
    }

    #[test]
    fn stretched_labels_skip_layout_until_their_line_count_or_constraints_change() {
        let mut pair = Pair::new();
        let mut initial = create(1, "Screen", json!({}), 0);
        initial.extend(create(2, "Stack", json!({"align":"stretch"}), 1));
        initial.extend(create(3, "Text", json!({"text":"Ready","align":"end"}), 2));
        initial.extend(create(4, "Text", json!({"text":"Status","maxLines":1}), 2));
        initial.extend(create(
            5,
            "Button",
            json!({"label":"Next","onPress":true}),
            2,
        ));
        pair.commit(json!(initial));
        let frame = pair.incremental.reuse.frame;
        for label in ["12", "Málaga", "العربية", "🙂", "Ready"] {
            pair.commit(
                json!([{"op":"text","ids":[3,4],"values":[label,format!("Status {label}")]}]),
            );
            assert_eq!(pair.incremental.reuse.frame, frame);
        }
        pair.commit(json!([{"op":"text","ids":[3,4],"values":["First\nSecond","Updated"]}]));
        assert!(pair.incremental.reuse.frame > frame);
        pair.commit(json!([{"op":"update","id":1,"props":{"centered":true}}]));
        pair.commit(json!([{"op":"text","ids":[4],"values":["Wide status label"]}]));
        pair.commit(json!([
            {"op":"update","id":1,"props":{}},
            {"op":"update","id":2,"props":{"align":"center"}}
        ]));
        pair.commit(json!([{"op":"text","ids":[4],"values":["A much longer status"]}]));
    }

    #[test]
    fn reused_ranges_remap_fixed_text_and_survive_removal_and_reparenting() {
        let mut pair = Pair::new();
        let mut initial = create(1, "Screen", json!({"title":"Fixed"}), 0);
        initial.extend(create(2, "Stack", json!({"gap":4}), 1));
        initial.extend(create(3, "Text", json!({"text":"before", "size":14}), 1));
        initial.extend(create(
            4,
            "Text",
            json!({"text":"000", "size":14, "width":80, "maxLines":1}),
            2,
        ));
        initial.extend(create(
            5,
            "Text",
            json!({"text":"unchanged", "size":14, "onPress":true}),
            2,
        ));
        pair.commit(json!(initial));
        for text in ["001", "999999999999999999", "🙂", "002"] {
            let frame = pair.incremental.reuse.frame;
            pair.commit(json!([{"op":"text", "ids":[4], "values":[text]}]));
            assert_eq!(pair.incremental.reuse.frame, frame);
            pair.commit(
                json!([{"op":"text", "ids":[3], "values":[format!("prefix {text}\nnext")]}]),
            );
        }
        pair.commit(json!([{"op":"insert", "id":4, "parent":1, "before":3}]));
        pair.commit(json!([{"op":"remove", "id":5, "parent":2}]));
        pair.commit(json!([{"op":"text", "ids":[4], "values":["003"]}]));
    }

    #[test]
    fn image_arrivals_and_overlays_match_full_layout() {
        let mut pair = Pair::new();
        let mut initial = create(1, "Screen", json!({"title":"Images"}), 0);
        initial.extend(create(2, "Stack", json!({"gap":4}), 1));
        initial.extend(create(3, "Text", json!({"text":"Before images"}), 2));
        initial.extend(create(4, "Image", json!({"src":"https://example.com/a.png","width":200,"height":100,"preload":["https://example.com/b.png"],"onSwipe":true}), 2));
        initial.extend(create(5, "ScreenOverlay", json!({}), 1));
        initial.extend(create(6, "Text", json!({"text":"Overlay"}), 5));
        pair.commit(json!(initial));
        for engine in [&mut pair.incremental, &mut pair.full] {
            while let Some(request) = engine.take_native_request() {
                engine.complete_native_image(request.id(), 1, 1, vec![20, 40, 60, 255], None);
            }
        }
        pair.full.relayout_scene();
        pair.check();
        pair.commit(json!([{"op":"text","ids":[3],"values":["After images"]}]));
        pair.commit(json!([{"op":"hidden","id":5,"value":true}]));
        pair.commit(json!([{"op":"hidden","id":5,"value":false}]));
    }

    #[test]
    fn dynamic_children_keep_their_full_layout_side_effects() {
        let mut pair = Pair::new();
        let mut initial = create(1, "Screen", json!({"title":"Editor"}), 0);
        initial.extend(create(2, "Stack", json!({"gap":4}), 1));
        initial.extend(create(3, "Text", json!({"text":"Static neighbour"}), 2));
        initial.extend(create(4, "VideoView", json!({"controller":7}), 2));
        initial.extend(create(
            5,
            "PlayingProgress",
            json!({"position":10,"duration":100,"playing":false,"showTimes":true}),
            2,
        ));
        pair.commit(json!(initial));
        for step in 0..20 {
            pair.commit(json!([{"op":"text", "ids":[3], "values":[format!("Neighbour {step}")]}]));
            pair.incremental.relayout_scene();
            pair.full.relayout_scene();
            pair.check();
        }
    }

    #[test]
    fn list_height_changes_and_key_patches_match_full_layout() {
        let mut pair = Pair::new();
        let mut initial = create(1, "Screen", json!({"title":"List", "pinnedHeader":true}), 0);
        let mut keys: Vec<_> = (0..80).map(|index| index.to_string()).collect();
        let mut versions = vec![0; keys.len()];
        initial.extend(create(
            2,
            "List",
            json!({"keys":keys,"contentVersions":versions,"revision":0,"start":0,"gap":8}),
            1,
        ));
        for id in 10..90 {
            initial.extend(create(
                id,
                "Text",
                json!({"text":format!("Item {id}"),"onPress":true}),
                2,
            ));
        }
        pair.commit(json!(initial));
        for step in 0..40 {
            for engine in [&mut pair.incremental, &mut pair.full] {
                engine.scroll_by(100.0);
            }
            versions[step] += 1;
            pair.commit(json!([
                {"op":"text", "ids":[10 + step],"values":[format!("Changed {step}\nExtra height\nThird line")]},
                {"op":"update","id":2,"props":{"keys":keys,"contentVersions":versions,"revision":step+1,"start":0,"gap":8}}
            ]));
        }
        keys.reverse();
        versions.reverse();
        let mut reorder = vec![
            json!({"op":"update","id":2,"props":{"keys":keys,"contentVersions":versions,"revision":100,"start":0,"gap":8}}),
        ];
        for id in (10..90).rev() {
            reorder.push(json!({"op":"insert","id":id,"parent":2}));
        }
        pair.commit(json!(reorder));
        pair.commit(json!([{"op":"remove","id":40,"parent":2}, {"op":"update","id":2,"props":{"keys":keys.iter().filter(|key| *key != "30").collect::<Vec<_>>(),"contentVersions":vec![0;79],"revision":101,"start":0,"gap":8}}]));
    }
}
