use super::*;
use anyhow::bail;
use ink_core::{Engine, ImageFit, NativeRequestKind, ReactTree};
use ink_renderer_vulkan::{RenderOutcome, Renderer};
use ink_protocol::json;
use ink_runtime::{AppRuntime, Event};
use std::{
    collections::HashMap,
    io::Cursor,
    sync::mpsc::RecvTimeoutError,
    time::{Duration, Instant},
};

pub(super) fn capture(project: &Project, marker: &str, args: &ExportArgs) -> Result<Capture> {
    let mut fixtures = match &args.fixtures {
        Some(path) => serde_json::from_slice::<Value>(&fs::read(resolve_file(project, path)?)?)?,
        None => json!({}),
    };
    ensure!(
        fixtures.is_object(),
        "--fixtures must contain an object with pitch, level, calls, controllers, images or glyphs"
    );
    for key in ["calls", "controllers", "images", "glyphs"] {
        ensure!(
            fixtures.get(key).is_none_or(Value::is_object),
            "fixture {key} must be an object"
        );
    }
    expand_public_fixtures(&mut fixtures)?;
    let assets = project.android_assets_path();
    let source = fs::read_to_string(assets.join("app.js"))?;
    let web = assets.join("ink-assets/ink-web.js");
    let (runtime, events) = AppRuntime::spawn_with_web_loader(
        source,
        || {},
        move || fs::read_to_string(&web).map_err(|error| ink_error::error!("read {}: {error}", web.display())),
    )?;
    let mut engine = Engine::new();
    engine.set_viewport(WIDTH, HEIGHT);
    let mut tree = ReactTree::with_icons(&fs::read(assets.join("ink-icons-v1.bin"))?)?;
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT)?;
    let mut store = HashMap::<String, Value>::new();
    let deadline = Instant::now() + Duration::from_secs(args.timeout);
    let mut mounted = false;
    let mut ready = args.ready.is_none();
    let mut ready_at = None;
    let mut previous = Vec::new();
    let mut stable = 0;
    loop {
        ensure!(
            Instant::now() < deadline,
            "preview did not reach readiness and stable pixels within {} seconds",
            args.timeout
        );
        match events.recv_timeout(Duration::from_millis(20)) {
            Ok(Event::Commit(commit)) => {
                tree.apply(commit, &mut engine)?;
            }
            Ok(Event::Message(source)) => {
                let message: Value = serde_json::from_str(&json::write(&source))?;
                match message["type"].as_str() {
                    Some("log") => {
                        let text = message["message"].as_str().unwrap_or_default();
                        ensure!(!text.contains("INK_EXPORT_FAILED"), "{text}");
                        mounted |= text.contains(marker);
                        ready |= args
                            .ready
                            .as_ref()
                            .is_some_and(|ready| text.contains(ready));
                    }
                    Some("error") => bail!("preview failed: {}", message["message"]),
                    Some("call") => {
                        let key = format!(
                            "{}.{}",
                            message["module"].as_str().unwrap_or_default(),
                            message["operation"].as_str().unwrap_or_default()
                        );
                        let value = if let Some(value) = fixtures["calls"].get(&key) {
                            value.clone()
                        } else if message["module"] == "store" {
                            store_call(&message, &mut store)?
                        } else {
                            bail!(
                                "preview needs a fixture for {key}; add it to --fixtures or supply data with --entry/--props/--setup"
                            );
                        };
                        let value = match value {
                            Value::String(value) => value,
                            value => serde_json::to_string(&value)?,
                        };
                        runtime.send(sent(json!({"type":"result", "id":message["id"], "value":value}))?)?;
                        if message["operation"] == "activate"
                            && let Some(controller) = message["controller"].as_u64()
                            && let Some(state) = fixtures["controllers"]
                                .get(message["module"].as_str().unwrap_or_default())
                        {
                            if message["module"] == "audio" {
                                engine.update_capture_state(controller, &json::parse(&state.to_string())?);
                            }
                            runtime.send(sent(json!({"type":"controller", "id":message["controller"], "value":state}))?)?;
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Error(error)) => bail!("preview JavaScript failed: {error}"),
            Ok(Event::Stopped) => bail!("preview JavaScript stopped before export"),
            Ok(Event::Ready) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => bail!("preview runtime disconnected"),
        }
        for event in tree.viewport_events(&mut engine)? {
            runtime.send(event)?;
        }
        while let Some(request) = engine.take_native_request() {
            if request.kind() == NativeRequestKind::Image {
                let payload: Value = serde_json::from_str(request.payload())?;
                let source = payload["source"]
                    .as_str()
                    .or_else(|| payload["url"].as_str())
                    .context("invalid preview image source")?;
                let path =
                    if let Some(path) = fixtures["images"].get(source).and_then(Value::as_str) {
                        resolve_file(project, Path::new(path))?
                    } else if request.module() == "assets" {
                        assets.join(source)
                    } else {
                        bail!("preview image needs an images fixture for {source}");
                    };
                let (width, height, fit, _) = engine
                    .image_request_target(request.id())
                    .context("preview image has no target")?;
                let image = decode_image(&path, width, height, fit)?;
                ensure!(
                    engine.complete_native_image(
                        request.id(),
                        image.width(),
                        image.height(),
                        image.into_raw(),
                        None
                    ).changed(),
                    "preview image request was rejected"
                );
            } else if request.kind() == NativeRequestKind::Action {
                let event = request.event().context("preview action has no event")?;
                runtime.send(tree.route_native_message(event)?)?;
                engine.complete_native_action(request.id());
            }
        }
        if mounted && ready && ready_at.is_none() {
            ready_at = Some(Instant::now());
        }
        if !engine.list_viewports_ready() {
            continue;
        }
        for run in &engine.scene().text {
            for grapheme in ink_core::text_graphemes(&run.text)
                .filter(|grapheme| !ink_core::is_emoji_grapheme(grapheme))
            {
                for character in grapheme
                    .chars()
                    .filter(|character| !character.is_whitespace() && !character.is_control())
                {
                    ensure!(
                        ink_core::font_for_character(character, ink_core::FontWeight::Regular)
                            .1
                            .glyph_id(character)
                            .0
                            != 0,
                        "no bundled font supports {character:?}; use an image fixture for this text"
                    );
                }
            }
        }
        match renderer.render(engine.scene())? {
            RenderOutcome::Presented | RenderOutcome::Unchanged => {}
            RenderOutcome::NeedsSystemGlyph(request) => {
                let path = fixtures["glyphs"][&request.grapheme][request.pixel_size.to_string()]
                    .as_str()
                    .with_context(|| {
                        format!(
                            "preview needs a glyphs fixture for {:?} at {} pixels, or an Ink icon",
                            request.grapheme, request.pixel_size
                        )
                    })?;
                let image = image::open(resolve_file(project, Path::new(path))?)?.into_rgba8();
                ensure!(
                    image.width() == u32::from(request.pixel_size)
                        && image.height() == u32::from(request.pixel_size),
                    "glyph fixture must be {} × {}",
                    request.pixel_size,
                    request.pixel_size
                );
                renderer.install_system_glyph(request.id, Some(image.as_raw()))?;
                continue;
            }
            _ => continue,
        }
        if ready_at.is_none_or(|time| time.elapsed() < Duration::from_millis(args.wait)) {
            continue;
        }
        let pixels = renderer.pixels()?;
        if pixels == previous {
            stable += 1;
        } else {
            stable = 1;
            previous = pixels;
        }
        if stable < 3 {
            continue;
        }
        let mut png = Cursor::new(Vec::new());
        image::RgbaImage::from_raw(WIDTH, HEIGHT, previous.clone())
            .context("invalid offscreen pixel buffer")?
            .write_to(&mut png, image::ImageFormat::Png)?;
        runtime.stop();
        return Ok(Capture {
            png: png.into_inner(),
            pixels: previous,
            metadata: Map::from_iter([
                ("renderer".into(), json!("Ink offscreen Vulkan")),
                ("device".into(), json!(renderer.device_name())),
                ("emulatorRequired".into(), json!(false)),
            ]),
        });
    }
}

fn sent(message: Value) -> Result<ink_runtime::Value> {
    Ok(json::parse(&message.to_string())?)
}

fn decode_image(
    path: &Path,
    target_width: u32,
    target_height: u32,
    fit: ImageFit,
) -> Result<image::RgbaImage> {
    // Match AImageDecoder: sampled PNG decode, premultiplied 4-bit bilinear filtering,
    // then the native host's conversion back to straight alpha for Vulkan textures.
    // A release's PNG assets can hold WebP, which Android scales in its decoder instead.
    let reader = image::ImageReader::open(path)
        .and_then(image::ImageReader::with_guessed_format)
        .with_context(|| format!("read preview image {}", path.display()))?;
    let format = reader.format();
    let mut source = reader
        .decode()
        .with_context(|| format!("read preview image {}", path.display()))?
        .into_rgba8();
    let scale_x = target_width.max(1) as f64 / f64::from(source.width());
    let scale_y = target_height.max(1) as f64 / f64::from(source.height());
    let scale = match fit {
        ImageFit::Cover => scale_x.max(scale_y),
        ImageFit::Contain => scale_x.min(scale_y),
    }
    .min(1.0);
    let width = (f64::from(source.width()) * scale).round().max(1.0) as u32;
    let height = (f64::from(source.height()) * scale).round().max(1.0) as u32;
    for pixel in source.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    if format == Some(image::ImageFormat::Png) {
        let sample = (source.width() / width)
            .min(source.height() / height)
            .max(1);
        if sample > 1 {
            source = image::RgbaImage::from_fn(
                (source.width() / sample).max(1),
                (source.height() / sample).max(1),
                |x, y| *source.get_pixel(x * sample + sample / 2, y * sample + sample / 2),
            );
        }
    }
    let mut image = if source.dimensions() == (width, height) {
        source
    } else if format == Some(image::ImageFormat::WebP) {
        shrink(&source, width, height)
    } else {
        let inverse_x = 1.0 / (width as f32 / source.width() as f32);
        let inverse_y = 1.0 / (height as f32 / source.height() as f32);
        let fixed = |value: f32| (f64::from(value) * 4294967296.0) as i64;
        let start_x = fixed(0.5 * inverse_x) - 2147483648;
        let step_x = fixed(inverse_x);
        image::RgbaImage::from_fn(width, height, |x, y| {
            let x = start_x + i64::from(x) * step_x;
            let y = fixed((y as f32 + 0.5) * inverse_y) - 2147483648;
            let fx = ((x >> 28) & 15) as u32;
            let fy = ((y >> 28) & 15) as u32;
            let sample = |dx: i32, dy: i32| {
                source.get_pixel(
                    ((x >> 32) as i32 + dx).clamp(0, source.width() as i32 - 1) as u32,
                    ((y >> 32) as i32 + dy).clamp(0, source.height() as i32 - 1) as u32,
                )
            };
            let a = sample(0, 0);
            let b = sample(1, 0);
            let c = sample(0, 1);
            let d = sample(1, 1);
            image::Rgba(std::array::from_fn(|channel| {
                ((u32::from(a[channel]) * (16 - fx) * (16 - fy)
                    + u32::from(b[channel]) * fx * (16 - fy)
                    + u32::from(c[channel]) * (16 - fx) * fy
                    + u32::from(d[channel]) * fx * fy)
                    >> 8) as u8
            }))
        })
    };
    for pixel in image.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        if alpha != 0 && alpha != 255 {
            for channel in &mut pixel.0[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    Ok(image)
}

fn store_call(message: &Value, store: &mut HashMap<String, Value>) -> Result<Value> {
    let payload = &message["payload"];
    let key = payload["key"]
        .as_str()
        .context("invalid preview store key")?;
    match message["operation"].as_str() {
        Some("get") => Ok(store.get(key).cloned().unwrap_or(Value::Null)),
        Some("replace" | "write") => {
            let current = store
                .get(key)
                .map_or(0, |value| value["revision"].as_u64().unwrap_or_default());
            let committed =
                message["operation"] == "replace" || payload["revision"].as_u64() == Some(current);
            if committed {
                store.insert(key.into(), json!({"revision":current + 1, "version":payload["version"], "value":payload["value"]}));
            }
            Ok(json!({"committed":committed}))
        }
        _ => bail!("preview needs a fixture for store.{}", message["operation"]),
    }
}

fn expand_public_fixtures(fixtures: &mut Value) -> Result<()> {
    let kind = match (fixtures.get("pitch"), fixtures.get("level")) {
        (Some(_), Some(_)) => bail!("supply one microphone fixture: pitch or level"),
        (Some(_), None) => "pitch",
        (None, Some(_)) => "level",
        (None, None) => return Ok(()),
    };
    let value = &fixtures[kind];
    let mut state = value
        .as_object()
        .with_context(|| format!("fixture {kind} must be an object"))?
        .clone();
    let status = value["status"]
        .as_str()
        .with_context(|| format!("{kind}.status is required"))?;
    ensure!(
        ["idle", "listening", "active", "error"].contains(&status)
            || kind == "level" && status == "clipping",
        "invalid {kind}.status"
    );
    let fields: &[&str] = if kind == "pitch" {
        &["frequency", "octave", "cents", "confidence"]
    } else {
        &["rms", "peak"]
    };
    for name in fields {
        ensure!(
            value[name]
                .as_f64()
                .is_some_and(|number| matches!(*name, "octave" | "cents") || number >= 0.0),
            "{kind}.{name} must be a valid number"
        );
    }
    if kind == "pitch" {
        ensure!(value["note"].is_string(), "pitch.note must be a string");
        let frequency = state.remove("frequency").unwrap();
        state.insert("frequencyHz".into(), frequency);
    }
    if status == "error" {
        let message = value["error"]["message"]
            .as_str()
            .with_context(|| format!("{kind}.error.message is required for error state"))?;
        state.insert(
            "error".into(),
            json!({"kind":"unavailable", "message":message}),
        );
    }
    let calls = fixtures
        .as_object_mut()
        .unwrap()
        .entry("calls")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .unwrap();
    for (name, value) in [
        ("audio.activate", Value::Null),
        ("audio.start", Value::Null),
        ("audio.stop", Value::Null),
        ("audio.observeMeasurements", Value::Null),
        ("audio.deactivate", Value::Null),
        ("permissions.status", json!("granted")),
        ("permissions.request", json!("granted")),
    ] {
        calls.entry(name).or_insert(value);
    }
    fixtures
        .as_object_mut()
        .unwrap()
        .entry("controllers")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .unwrap()
        .entry("audio")
        .or_insert(Value::Object(state));
    Ok(())
}

/// Shrink as the rescaler of libwebp does: each pixel is the average of what it covers, in 32-bit fractions.
fn shrink(source: &image::RgbaImage, width: u32, height: u32) -> image::RgbaImage {
    let fraction = |numerator: u64, denominator: u64| (numerator << 32) / denominator;
    let scale = |value: u64, by: u64| (value * by + (1 << 31)) >> 32;
    let (from_width, from_height) = source.dimensions();
    let (across, down) = (u64::from(width), i64::from(height));
    let area = fraction(down as u64, u64::from(from_width) * u64::from(from_height));
    let mut image = image::RgbaImage::new(width, height);
    let mut totals = vec![[0u64; 4]; width as usize];
    let mut left = i64::from(from_height);
    let mut to = 0;
    for from in 0..from_height {
        let mut row = vec![[0u64; 4]; width as usize];
        for channel in 0..4 {
            let (mut sum, mut need, mut x) = (0, 0i64, 0);
            for value in &mut row {
                need += i64::from(from_width);
                let mut last = 0;
                while need > 0 {
                    need -= i64::from(width);
                    last = u64::from(source.get_pixel(x, from)[channel]);
                    sum += last;
                    x += 1;
                }
                let over = last * need.unsigned_abs();
                value[channel] = sum * across - over;
                sum = scale(over, fraction(1, across));
            }
        }
        left -= down;
        for (total, value) in totals.iter_mut().zip(&row) {
            for channel in 0..4 {
                total[channel] += value[channel];
            }
        }
        if left > 0 {
            continue;
        }
        let over = fraction(1, down as u64) * left.unsigned_abs();
        for (x, (total, value)) in totals.iter_mut().zip(&row).enumerate() {
            for channel in 0..4 {
                let next = (value[channel] * over) >> 32;
                image.get_pixel_mut(x as u32, to)[channel] = scale(total[channel] - next, area).min(255) as u8;
                total[channel] = next;
            }
        }
        left += i64::from(from_height);
        to += 1;
    }
    image
}

#[cfg(test)]
mod tests {
    use super::shrink;

    #[test]
    fn a_smaller_webp_averages_the_pixels_that_each_of_its_own_covers() {
        let grey = |width, height, values: &[u8]| {
            image::RgbaImage::from_fn(width, height, |x, y| image::Rgba([values[(y * width + x) as usize]; 4]))
        };
        // Half of the middle pixel goes to either side.
        assert_eq!(shrink(&grey(3, 1, &[0, 90, 180]), 2, 1), grey(2, 1, &[30, 150]));
        assert_eq!(shrink(&grey(1, 3, &[0, 90, 180]), 1, 2), grey(1, 2, &[30, 150]));
        assert_eq!(shrink(&grey(4, 2, &[0, 100, 40, 60, 100, 200, 60, 40]), 2, 1), grey(2, 1, &[100, 50]));
    }
}
