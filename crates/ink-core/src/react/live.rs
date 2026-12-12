use super::*;

const MAX_SAFE: i64 = (1 << 53) - 1;

#[derive(Clone, Default)]
pub(super) struct LiveValues {
    values: FxHashMap<usize, i64>,
    labels: FxHashMap<usize, Binding>,
    subscribers: FxHashMap<usize, FxHashSet<usize>>,
}

#[derive(Clone, Copy, Deserialize)]
struct Source {
    id: usize,
    initial: i64,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Expression {
    Source(Source),
    Constant(i64),
    Binary(Operator, Box<Expression>, Box<Expression>),
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Operator { Add, Subtract, Multiply, Min, Max }

impl Expression {
    fn visit(&self, f: &mut impl FnMut(Source)) {
        match self {
            Self::Source(source) => f(*source),
            Self::Constant(_) => {}
            Self::Binary(_, left, right) => {
                left.visit(f);
                right.visit(f);
            }
        }
    }

    fn evaluate(&self, values: &FxHashMap<usize, i64>) -> i64 {
        match self {
            Self::Source(source) => values.get(&source.id).copied().unwrap_or(source.initial),
            Self::Constant(value) => *value,
            Self::Binary(op, left, right) => {
                let a = left.evaluate(values);
                let b = right.evaluate(values);
                match op {
                    Operator::Add => a.saturating_add(b),
                    Operator::Subtract => a.saturating_sub(b),
                    Operator::Multiply => a.saturating_mul(b),
                    Operator::Min => a.min(b),
                    Operator::Max => a.max(b),
                }.clamp(-MAX_SAFE, MAX_SAFE)
            }
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Format { Integer, Duration }

#[derive(Clone, Deserialize)]
struct Label {
    value: Expression,
    prefix: String,
    suffix: String,
    format: Format,
}

#[derive(Clone)]
struct Binding {
    label: Label,
    last: i64,
}

impl Label {
    fn text(&self, value: i64) -> String {
        match self.format {
            Format::Integer => format!("{}{value}{}", self.prefix, self.suffix),
            Format::Duration => {
                let sign = if value < 0 { "-" } else { "" };
                let seconds = value.unsigned_abs();
                format!("{}{sign}{}:{:02}{}", self.prefix, seconds / 60, seconds % 60, self.suffix)
            }
        }
    }
}

impl LiveValues {
    pub(super) fn bind(&mut self, node: usize, props: &mut Map<String, Json>) -> Result<()> {
        let Some(binding) = props.remove("inkLive") else {
            self.remove(node);
            return Ok(());
        };
        let label: Label = serde_json::from_value(binding)?;
        self.remove(node);
        label.value.visit(&mut |source| {
            self.values.entry(source.id).or_insert(source.initial);
            self.subscribers.entry(source.id).or_default().insert(node);
        });
        let last = label.value.evaluate(&self.values);
        props.insert("text".into(), Json::String(label.text(last)));
        self.labels.insert(node, Binding { label, last });
        Ok(())
    }

    pub(super) fn remove(&mut self, node: usize) {
        let Some(Binding { label, .. }) = self.labels.remove(&node) else { return; };
        label.value.visit(&mut |source| {
            if let Some(nodes) = self.subscribers.get_mut(&source.id) {
                nodes.remove(&node);
                if nodes.is_empty() { self.subscribers.remove(&source.id); }
            }
        });
    }
}

impl ReactTree {
    pub(super) fn step_live(&mut self, button: usize, targets: &mut FxHashSet<usize>) -> Result<()> {
        #[derive(Deserialize)]
        struct Step { id: usize, initial: i64, step: i64 }

        let props = self.node(button)?.props.get("inkAction").context("missing live button action")?;
        let Step { id, initial, step } = Step::deserialize(props)?;
        let value = self.live.values.get(&id).copied().unwrap_or(initial);
        let next = value.saturating_add(step).clamp(-MAX_SAFE, MAX_SAFE);
        self.publish_live(id, Some(next), targets)
    }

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
        let Some(nodes) = self.live.subscribers.get(&id) else { return Ok(()); };
        for &node in nodes {
            let binding = self.live.labels.get_mut(&node).unwrap();
            let next = binding.label.value.evaluate(&self.live.values);
            if binding.last == next { continue; }
            binding.last = next;
            let HostProps::Text { text, .. } = &mut self.nodes.get_mut(&node).unwrap().props else {
                bail!("LiveText requires a text node");
            };
            *text = binding.label.text(next).into();
            targets.insert(self.update_target(node)?);
        }
        Ok(())
    }
}
