use super::*;
#[cfg(feature = "screen-compiler")]
mod compile;
use std::borrow::Cow;

const MAX_SAFE: f64 = ((1_i64 << 53) - 1) as f64;

#[derive(Clone, Default)]
pub(super) struct LiveValues {
    values: FxHashMap<usize, f64>,
    actions: FxHashMap<usize, (Step, Format)>,
    labels: FxHashMap<usize, Binding>,
    subscribers: FxHashMap<usize, FxHashSet<usize>>,
}

#[derive(Clone, Copy, Deserialize)]
struct Step { id: usize, initial: i64, step: Change }

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Change {
    Toggle,
    #[serde(untagged)]
    Set(bool),
    #[serde(untagged)]
    Add(i64),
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

    fn evaluate(&self, values: &FxHashMap<usize, f64>, format: &Format) -> f64 {
        match self {
            Self::Source(source) => values.get(&source.id).copied().unwrap_or(source.initial as f64),
            Self::Constant(value) => *value as f64,
            Self::Binary(op, left, right) => {
                let a = left.evaluate(values, format);
                let b = right.evaluate(values, format);
                let result = match op {
                    Operator::Add => a + b,
                    Operator::Subtract => a - b,
                    Operator::Multiply => a * b,
                    Operator::Min => a.min(b),
                    Operator::Max => a.max(b),
                };
                format.apply(result)
            }
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Format { Integer, Duration, Number, Clock, Choice(Box<[String; 2]>) }

impl Format {
    // Compiler-generated React state uses JS Number semantics. Public live
    // expressions still clamp after each operation, before the next one.
    fn apply(&self, value: f64) -> f64 {
        match self {
            Self::Number | Self::Clock | Self::Choice(_) => value,
            Self::Integer | Self::Duration => value.clamp(-MAX_SAFE, MAX_SAFE),
        }
    }
}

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
    last: f64,
}

impl Label {
    fn text(&self, value: f64) -> Cow<'_, str> {
        Cow::Owned(match &self.format {
            Format::Choice(labels) => return Cow::Borrowed(&labels[usize::from(value != 0.0)]),
            Format::Number => format!("{}{}{}", self.prefix, ryu_js::Buffer::new().format(value), self.suffix),
            Format::Integer => format!("{}{}{}", self.prefix, value as i64, self.suffix),
            Format::Clock => {
                // Match JS floor and signed remainder, even before zero.
                let mut minutes = ryu_js::Buffer::new();
                let mut seconds = ryu_js::Buffer::new();
                let mins = minutes.format((value / 60.0).floor());
                let secs = seconds.format(value % 60.0);
                format!("{}{mins}:{secs:0>2}{}", self.prefix, self.suffix)
            }
            Format::Duration => {
                let value = value as i64;
                let sign = if value < 0 { "-" } else { "" };
                let seconds = value.unsigned_abs();
                format!("{}{sign}{}:{:02}{}", self.prefix, seconds / 60, seconds % 60, self.suffix)
            }
        })
    }
}

impl LiveValues {
    pub(super) fn bind(&mut self, node: usize, props: &mut Map<String, Json>) -> Result<()> {
        self.remove(node);
        if let Some(action) = props.get_mut("inkAction") {
            let step = Step::deserialize(action.take())?;
            *action = Json::Bool(true);
            let format = if props.remove("inkNumber") == Some(Json::Bool(true)) { Format::Number } else { Format::Integer };
            self.actions.insert(node, (step, format));
        }
        let Some(binding) = props.remove("inkLive") else { return Ok(()); };
        let label: Label = serde_json::from_value(binding)?;
        label.value.visit(&mut |source| {
            self.values.entry(source.id).or_insert(source.initial as f64);
            self.subscribers.entry(source.id).or_default().insert(node);
        });
        let last = label.value.evaluate(&self.values, &label.format);
        props.insert("text".into(), Json::String(label.text(last).into_owned()));
        self.labels.insert(node, Binding { label, last });
        Ok(())
    }

    pub(super) fn remove(&mut self, node: usize) {
        self.actions.remove(&node);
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
    pub(super) fn step_live(&mut self, node: usize, targets: &mut FxHashSet<usize>) -> Result<()> {
        let (action, format) = self.live.actions.get(&node).context("missing live action")?;
        let Step { id, initial, step } = *action;
        let value = self.live.values.get(&id).copied().unwrap_or(initial as f64);
        let next = match step {
            Change::Add(delta) => format.apply(value + delta as f64),
            Change::Toggle => f64::from(value == 0.0),
            Change::Set(flag) => f64::from(flag),
        };
        self.set_live(id, next, targets)
    }

    pub(super) fn tick_live(&mut self, id: usize, step: i64, targets: &mut FxHashSet<usize>) -> Result<()> {
        // A queued tick cannot recreate a value disposed by its owner.
        let Some(&value) = self.live.values.get(&id) else { return Ok(()); };
        self.set_live(id, value + step as f64, targets)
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
        self.set_live(id, value as f64, targets)
    }

    fn set_live(&mut self, id: usize, value: f64, targets: &mut FxHashSet<usize>) -> Result<()> {
        if self.live.values.insert(id, value) == Some(value) {
            return Ok(());
        }
        let Some(nodes) = self.live.subscribers.get(&id) else { return Ok(()); };
        for &node in nodes {
            let binding = self.live.labels.get_mut(&node).unwrap();
            let next = binding.label.value.evaluate(&self.live.values, &binding.label.format);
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
