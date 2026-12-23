use super::*;
use ink_protocol::{Value, json};

fn byte_offset(text: &str, utf16: usize) -> Option<usize> {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        if units == utf16 {
            return Some(index);
        }
        units += ch.len_utf16();
    }
    (units == utf16).then_some(text.len())
}

impl Engine {
    pub fn text_input_context(&self) -> String {
        let Some(state) = self.focused_input.or(self.native_editor_state) else {
            return String::new();
        };
        let Some(input) = self.text_inputs.iter().find(|input| input.state == state) else {
            return String::new();
        };
        let Some(StateValue::String(text)) = self.state.get(state.0) else {
            return String::new();
        };
        let rect = input.text_rect;
        let placeholder = match self.text_input_node(state).map(|node| &*node.kind) {
            #[cfg(feature = "text-input")]
            Some(NodeKind::TextInput { placeholder, .. }) => placeholder.as_str(),
            _ => "",
        };
        let y = rect.y + if input.scrolling { self.scroll_origin - self.scroll_offset } else { 0.0 };
        let font_size = self.scaled_font(TEXT_INPUT_TEXT_SIZE).round();
        let font = self.font.as_scaled(PxScale::from(font_size));
        let hint = self.scene.colour(Colour::MUTED);
        let srgb = |linear: f32| {
            let value = if linear <= 0.0031308 { linear * 12.92 } else { 1.055 * linear.powf(1.0 / 2.4) - 0.055 };
            (value * 255.0).round() as u32
        };
        let hint_colour = 0xff000000 | srgb(hint.red) << 16 | srgb(hint.green) << 8 | srgb(hint.blue);
        let number = |value: f32| Value::Number(value.into());
        json::write(&Value::object([
            ("id", state.0.into()),
            ("text", text.as_str().into()),
            ("placeholder", placeholder.into()),
            ("hintColour", (hint_colour as i32).into()),
            ("cursor", text[..text_cursor_boundary(text, self.focused_input_cursor)].encode_utf16().count().into()),
            ("nativeEditor", (self.native_editor_state == Some(state)).into()),
            ("editor", Value::object([
                ("x", number(rect.x)), ("y", number(y)), ("width", number(rect.width)), ("height", number(rect.height)),
                ("fontSize", number(font_size
                    * self.font.units_per_em().unwrap_or(self.font.height_unscaled()) / self.font.height_unscaled())),
                ("lineHeight", number(self.scaled(TEXT_INPUT_HEIGHT - TEXT_INPUT_BOTTOM_PADDING))),
                ("baseline", number((rect.height - font.height()) / 2.0 + font.ascent())),
                ("bottomPadding", number(self.scaled(TEXT_INPUT_BOTTOM_PADDING))),
            ])),
        ]))
    }

    /// The focused field's caret in screen pixels, for hosts that draw it over Ink's own text.
    pub fn text_input_caret(&self) -> Option<Rect> {
        let state = self.focused_input?;
        let input = self.text_inputs.iter().find(|input| input.state == state)?;
        let Some(StateValue::String(text)) = self.state.get(state.0) else {
            return None;
        };
        let cursor = text_cursor_boundary(text, self.focused_input_cursor);
        let font_size = self.scaled_font(TEXT_INPUT_TEXT_SIZE);
        let line_height = self.scaled(TEXT_INPUT_HEIGHT - TEXT_INPUT_BOTTOM_PADDING);
        let (line, start) = if input.action == TextInputAction::Return {
            let lines = self.input_lines(text, input.text_rect.width);
            let line = lines.iter().rposition(|(start, _)| *start <= cursor).unwrap_or(0);
            (line, lines.get(line).map_or(0, |(start, _)| *start))
        } else {
            (0, 0)
        };
        let horizontal = if input.action == TextInputAction::Return { 0.0 } else { input.scroll_offset };
        let vertical = if input.action == TextInputAction::Return { input.scroll_offset } else { 0.0 };
        let scrolled = if input.scrolling { self.scroll_origin - self.scroll_offset } else { 0.0 };
        let x = input.text_rect.x + self.text_width(&text[start..cursor], font_size) - horizontal;
        // Match Android's EditText cursor, measured on the Light Phone III: 2 dp wide, starting
        // 2/3 dp before the insertion point, centred on the line and 0.98 × the font height tall.
        let width = (self.scaled(2.0) * 3.0 / 2.55).round().max(1.0);
        let height = (font_size * 0.98).round();
        let x = x - width / 3.0;
        let y = input.text_rect.y + line as f32 * line_height + (line_height - height) / 2.0 - vertical + scrolled;
        let caret = Rect { x: x.round(), y: y.round(), width, height };
        (caret.x <= input.text_rect.x + input.text_rect.width + caret.width).then_some(caret)
    }

    pub(super) fn apply_editor_update(&mut self, payload: &str) -> bool {
        let Ok(data) = json::parse(payload) else {
            return false;
        };
        let Some(state) = self.focused_input else {
            return false;
        };
        let Some(StateValue::String(text)) = self.state.get(state.0) else {
            return false;
        };
        if data["id"].as_u64() != Some(state.0 as u64) || data["text"].as_str() != Some(text) {
            return false;
        }
        if data["nativeEditor"].as_bool() == Some(true) {
            self.native_editor_state = Some(state);
        }
        if let Some(lines) = data["lines"].as_u64() {
            self.native_editor_lines = Some((state, data["value"].as_str().unwrap_or(text).to_owned(), (lines as usize).clamp(1, TEXT_INPUT_MAX_LINES)));
        }
        if let Some(value) = data["value"].as_str() {
            let Some(cursor) = data["selection"]
                .as_u64()
                .and_then(|n| byte_offset(value, n as usize))
            else {
                return false;
            };
            if value.chars().any(|ch| {
                ch.is_control()
                    && !(ch == '\n' && self.focused_input_action == TextInputAction::Return)
            }) || (self.text_input_numeric() && !value.bytes().all(|byte| byte.is_ascii_digit()))
            {
                return false;
            }
            self.focused_input_cursor = cursor;
            self.state[state.0] = StateValue::String(value.to_owned());
        }
        self.relayout_scene();
        true
    }
}
