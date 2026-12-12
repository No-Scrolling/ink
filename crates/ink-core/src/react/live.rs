use super::*;

#[derive(Clone, Default)]
pub(super) struct LiveValues {
    values: FxHashMap<usize, i64>,
    labels: FxHashMap<usize, Label>,
}

#[derive(Clone, Deserialize)]
struct Label {
    id: usize,
    initial: i64,
    prefix: String,
    suffix: String,
}

impl Label {
    fn text(&self, value: i64) -> String {
        format!("{}{value}{}", self.prefix, self.suffix)
    }
}

impl LiveValues {
    pub(super) fn bind(&mut self, node: usize, props: &mut Map<String, Json>) -> Result<()> {
        let Some(binding) = props.remove("inkLive") else {
            self.remove(node);
            return Ok(());
        };
        let label: Label = serde_json::from_value(binding)?;
        let value = *self.values.entry(label.id).or_insert(label.initial);
        props.insert("text".into(), Json::String(label.text(value)));
        self.labels.insert(node, label);
        Ok(())
    }

    pub(super) fn remove(&mut self, node: usize) {
        self.labels.remove(&node);
    }
}

impl ReactTree {
    pub(super) fn publish_live(
        &mut self,
        id: usize,
        value: Option<i64>,
        targets: &mut FxHashSet<usize>,
    ) -> Result<()> {
        let Some(value) = value else {
            self.live.values.remove(&id);
            return Ok(());
        };
        if self.live.values.insert(id, value) == Some(value) {
            return Ok(());
        }
        for (&node, label) in &self.live.labels {
            if label.id == id {
                let HostProps::Text { text, .. } = &mut self.nodes.get_mut(&node).unwrap().props
                else {
                    bail!("LiveText requires a text node");
                };
                *text = label.text(value).into();
                targets.insert(self.update_target(node)?);
            }
        }
        Ok(())
    }
}
