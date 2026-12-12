//! Lower a validated, fixed tree to Rust constructors and direct label updates.
//! Unsupported layouts or bindings keep the normal screen runtime.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

struct Program<'a> {
    tree: &'a ReactTree,
    regular_only: bool,
    slots: BTreeMap<usize, usize>,
    labels: Vec<(BTreeSet<usize>, String)>,
}

impl ReactTree {
    pub fn compile_screen(commit: ReactCommit) -> Option<(String, bool)> {
        // Bound generated code and compiler work. Large data sets stay in assets.
        if commit.0.len() > 256
            || !commit.0.iter().all(|op| match op {
                Operation::Create { r#type, props, .. } => match r#type {
                    HostKind::Screen => props.get("initialEnd") != Some(&Json::Bool(true)),
                    HostKind::Navigator
                    | HostKind::Stack
                    | HostKind::Text
                    | HostKind::RawText
                    | HostKind::Button => true,
                    _ => false,
                },
                Operation::Insert { .. } => true,
                _ => false,
            })
        {
            return None;
        }
        let mut tree = Self::default();
        let mut engine = Engine::new();
        tree.apply(commit, &mut engine).ok()?;
        if engine.navigation_handler.is_some() || engine.scroll_offset != 0.0 {
            return None;
        }
        let mut initial = BTreeMap::new();
        for (step, format) in tree.live.actions.values() {
            if matches!(step.step, Change::Add(_)) && !matches!(format, Format::Number) {
                return None;
            }
            initial.insert(step.id, step.initial as f64);
        }
        initial.extend(tree.live.values.iter().map(|(&k, &v)| (k, v)));
        let mut program = Program {
            tree: &tree,
            regular_only: true,
            slots: initial
                .keys()
                .enumerate()
                .map(|(slot, &id)| (id, slot))
                .collect(),
            labels: Vec::new(),
        };
        let root = program.node(&engine.root, &mut Vec::new())?;
        let values = initial.into_values().collect::<Vec<_>>();
        let mut source = format!(
            "use ink_host::compiled::*;\nfn create() -> (Node, Session) {{\n    ({root}, Session {{ values: vec!{values:?}, press }})\n}}\n"
        );
        if tree.live.actions.is_empty() || program.labels.is_empty() {
            source.push_str("fn press(_: usize, _: &mut [f64], _: &mut Node) -> bool { false\n");
        } else {
            source.push_str("fn press(button: usize, values: &mut [f64], root: &mut Node) -> bool {\n    let slot = match button {\n");
            for (&button, (step, _)) in tree.live.actions.iter().collect::<BTreeMap<_, _>>() {
                let slot = program.slots[&step.id];
                let change = match step.step {
                    Change::Add(n) => format!("values[{slot}] + ({:?})", n as f64),
                    Change::Toggle => format!("f64::from(values[{slot}] == 0.0)"),
                    Change::Set(flag) => format!("{:?}", f64::from(flag)),
                };
                writeln!(
                    source,
                    "        {button} => {{ values[{slot}] = {change}; {slot} }},"
                )
                .ok()?;
            }
            source.push_str("        _ => return false,\n    };\n    let mut changed = false;\n");
            for (slots, code) in program.labels {
                let cases = slots
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(" | ");
                writeln!(source,"    if matches!(slot, {cases}) {{\n        let mut label = String::new();\n{code}    }}").ok()?;
            }
            source.push_str("    changed\n");
        }
        source.push_str("}\nink_host::mount_screen!(create);\n");
        (source.len() <= 64 * 1024).then_some((source, program.regular_only))
    }
}

impl Program<'_> {
    fn children(&mut self, nodes: &[Node], path: &mut Vec<usize>) -> Option<String> {
        let mut out = String::new();
        for (i, child) in nodes.iter().enumerate() {
            path.push(i);
            writeln!(out, "{},", self.node(child, path)?).ok()?;
            path.pop();
        }
        Some(out)
    }

    fn node(&mut self, node: &Node, path: &mut Vec<usize>) -> Option<String> {
        if !node.kind.supports_compilation() {
            return None;
        }
        let id = node.identity.0;
        let code = match &node.kind {
            NodeKind::Screen(s) if path.is_empty() => {
                if Node::screen(s.children.clone(), s.title.clone(), s.centred).kind != node.kind {
                    return None;
                }
                let title = s
                    .title
                    .as_ref()
                    .map_or("None".into(), |t| format!("Some({t:?}.into())"));
                let children = self.children(&s.children, path)?;
                format!("Node::screen(vec![{children}], {title}, {})", s.centred)
            }
            NodeKind::Stack {
                children,
                axis,
                gap,
                align,
                justify,
            } => {
                if gap.is_some_and(|g| !g.is_finite()) {
                    return None;
                }
                let children = self.children(children, path)?;
                format!(
                    "Node::stack(vec![{children}], Axis::{axis:?}, {gap:?}, Alignment::{align:?}, Justification::{justify:?})"
                )
            }
            NodeKind::Text {
                text,
                font_size,
                align,
                max_lines,
                style,
                ..
            } => {
                self.regular_only &= style.weight == FontWeight::Regular;
                if !style.letter_spacing.is_finite()
                    || font_size.is_some_and(|size| !size.is_finite())
                    || Node::text(text.clone(), *font_size, *align, *max_lines, *style).kind
                        != node.kind
                {
                    return None;
                }
                self.label(id, path)?;
                let TextStyle {
                    weight,
                    tabular_numbers,
                    letter_spacing,
                } = style;
                format!(
                    "Node::text({:?}.into(), {font_size:?}, TextAlign::{align:?}, {max_lines:?}, TextStyle {{ weight: FontWeight::{weight:?}, tabular_numbers: {tabular_numbers}, letter_spacing: {letter_spacing:?} }})",
                    text.as_str()
                )
            }
            NodeKind::Button {
                label,
                icon: None,
                underline,
                action,
                long_action: None,
            } => {
                self.label(id, path)?;
                let action = match action {
                    None => "None".into(),
                    Some(Action::Live { id }) => format!("Some(Action::Live {{ id: {id} }})"),
                    _ => return None,
                };
                format!("Node::button({label:?}.into(), None, {underline}, {action})")
            }
            _ => return None,
        };
        Some(format!("{code}.identified({id})"))
    }

    fn label(&mut self, id: usize, path: &[usize]) -> Option<()> {
        let mut slots = BTreeSet::new();
        let mut code = String::new();
        self.parts(id, &mut slots, &mut code)?;
        if !slots.is_empty() {
            // Preserve the specialised single-line patch path for stretching labels.
            if self.tree.nodes.get(&id)?.kind == HostKind::Text && self.tree.stretches_text(id) {
                return None;
            }
            writeln!(code, "        changed |= root.set_label(&{path:?}, label);").ok()?;
            self.labels.push((slots, code));
        }
        Some(())
    }

    fn exact_integer(&self, expr: &Expression) -> bool {
        let Expression::Source(source) = expr else {
            return false;
        };
        let live = &self.tree.live;
        live.values
            .get(&source.id)
            .is_some_and(|n| n.abs() <= MAX_SAFE)
            && live.actions.values().all(|(action, _)| {
                action.id != source.id
                    || !matches!(action.step, Change::Add(n) if n.unsigned_abs() > 1)
            })
    }

    fn parts(&self, id: usize, slots: &mut BTreeSet<usize>, out: &mut String) -> Option<()> {
        let node = self.tree.nodes.get(&id)?;
        if let Some(binding) = self.tree.live.labels.get(&id) {
            let label = &binding.label;
            let value = self.expression(&label.value, slots)?;
            match &label.format {
                Format::Number => {
                    literal(out, &label.prefix);
                    // Unit steps stall at ±2^53. Keep the floating-point update,
                    // but every reachable label has an exact decimal integer.
                    if self.exact_integer(&label.value) {
                        writeln!(out, "        use std::fmt::Write as _; write!(label, \"{{}}\", {value} as i64).unwrap();").ok()?;
                    } else {
                        writeln!(
                            out,
                            "        label.push_str(Buffer::new().format({value}));"
                        )
                        .ok()?;
                    }
                    literal(out, &label.suffix);
                }
                Format::Choice(options) => writeln!(
                    out,
                    "        label.push_str(if {value} == 0.0 {{ {:?} }} else {{ {:?} }});",
                    options[0], options[1]
                )
                .ok()?,
                _ => return None,
            }
        } else {
            match &node.props {
                HostProps::RawText(text) | HostProps::Text { text, .. } => literal(out, text),
                _ if node.kind == HostKind::Button => {}
                _ => return None,
            }
        }
        for (child, _) in self.tree.child_nodes(node) {
            self.parts(child, slots, out)?;
        }
        Some(())
    }

    fn expression(&self, expr: &Expression, slots: &mut BTreeSet<usize>) -> Option<String> {
        Some(match expr {
            Expression::Source(source) => {
                let slot = *self.slots.get(&source.id)?;
                slots.insert(slot);
                format!("values[{slot}]")
            }
            Expression::Constant(n) => format!("({:?}_f64)", *n as f64),
            Expression::Binary(op, a, b) => {
                let a = self.expression(a, slots)?;
                let b = self.expression(b, slots)?;
                match op {
                    Operator::Add => format!("({a} + {b})"),
                    Operator::Subtract => format!("({a} - {b})"),
                    Operator::Multiply => format!("({a} * {b})"),
                    Operator::Min => format!("({a}).min({b})"),
                    Operator::Max => format!("({a}).max({b})"),
                }
            }
        })
    }
}

fn literal(out: &mut String, text: &str) {
    if !text.is_empty() {
        writeln!(out, "        label.push_str({text:?});").unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screens_that_depend_on_initial_scroll_keep_the_viewport_runtime() {
        let compile = |end| {
            ReactTree::compile_screen(
                serde_json::from_value(json!([
                    {"op":"create","id":1,"type":"Screen","props":{"initialEnd":end}},
                    {"op":"create","id":2,"type":"Text","props":{"text":"latest"}},
                    {"op":"insert","id":2,"parent":1,"before":null},
                    {"op":"insert","id":1,"parent":0,"before":null}
                ]))
                .unwrap(),
            )
        };
        assert!(compile(false).is_some());
        assert!(compile(true).is_none());
    }
}
