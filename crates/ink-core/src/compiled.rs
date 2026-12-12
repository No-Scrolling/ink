//! Runtime for closed screens with a fixed tree and compiler-resolved label paths.
use crate::{Engine, NodeIdentity, NodeKind};

pub use crate::{Action, Alignment, Axis, FontWeight, Justification, Node, TextAlign, TextStyle};
pub use ryu_js::Buffer;

pub struct Session {
    pub values: Vec<f64>,
    pub press: fn(usize, &mut [f64], &mut Node) -> bool,
}

impl Session {
    pub fn mount(&self, engine: &mut Engine, root: Node) {
        engine.reset_session();
        engine.root = root;
        engine.rebuild_scene();
    }

    pub fn scroll_pending(&self, _: &Engine) -> bool {
        false
    }

    pub fn memory_diagnostics(&self) -> serde_json::Value {
        serde_json::json!({"compiled_values": self.values.len()})
    }

    pub fn viewport_events(&mut self, engine: &mut Engine) -> anyhow::Result<()> {
        let mut changed = false;
        for button in engine.pending_live.drain(..) {
            changed |= (self.press)(button, &mut self.values, &mut engine.root);
        }
        if changed && engine.patch_compiled_labels().is_none() {
            engine.relayout_scene();
        }
        Ok(())
    }
}

impl Node {
    pub fn identified(mut self, id: usize) -> Self {
        self.identity = NodeIdentity(id);
        self
    }

    pub fn set_label(&mut self, path: &[usize], value: String) -> bool {
        let mut node = self;
        for &index in path {
            node = match &mut node.kind {
                NodeKind::Screen(screen) => &mut screen.children[index],
                NodeKind::Stack { children, .. } => &mut children[index],
                _ => unreachable!("compiled label path"),
            };
        }
        match &mut node.kind {
            NodeKind::Text { text, .. } if text.as_str() != value => *text = value.into(),
            NodeKind::Button { label, .. } if *label != value => *label = value,
            NodeKind::Text { .. } | NodeKind::Button { .. } => return false,
            _ => unreachable!("compiled label target"),
        }
        true
    }
}
