use ab_glyph::{Font, FontArc, OutlineCurve};
use anyhow::{Context, Result, anyhow, bail, ensure};
use ink_core::{IconSegment, IconShape, IconStep};
use resvg::{
    tiny_skia::{Path, PathBuilder, PathSegment, PathStroker, Point, Transform},
    usvg,
};
use std::sync::OnceLock;

const MATERIAL_SYMBOLS_OUTLINED_FONT: &[u8] =
    include_bytes!("../../../assets/icons/MaterialSymbolsOutlined-400.ttf.zlib");
const MATERIAL_SYMBOLS_FILLED_FONT: &[u8] =
    include_bytes!("../../../assets/icons/MaterialSymbolsOutlined-Fill1-400.ttf.zlib");
const MATERIAL_SYMBOLS_SEEK_FONT: &[u8] =
    include_bytes!("../../../assets/icons/MaterialSymbolsOutlined-Seek-Fill1-300.ttf.zlib");
const MATERIAL_SYMBOLS_CODEPOINTS: &str =
    include_str!("../../../assets/icons/MaterialSymbolsOutlined.codepoints");

/// Positions in an SVG are rounded to this many steps across the icon.
const SVG_UNITS: u16 = 2048;
/// Clips are compared at this size to find those that cut nothing.
const COMPARED_PIXELS: u16 = 512;

pub fn material(name: &str, filled: bool) -> Result<IconShape> {
    let character = find(name).with_context(|| format!("unknown Material Symbol {name:?}"))?;
    let seek = filled && matches!(name, "replay_5" | "replay_10" | "replay_15" | "replay_30" | "forward_5" | "forward_10" | "forward_15" | "forward_30");
    let font = material_symbols_font(filled, seek)?;
    let outline = font
        .outline(font.glyph_id(character))
        .with_context(|| format!("Material Symbol {name:?} has no outline"))?;
    // Icons fill the line height of the font and are centred on their own artwork.
    let units = font.height_unscaled();
    let centre = (outline.bounds.min.x + outline.bounds.max.x, outline.bounds.min.y + outline.bounds.max.y);
    let place = |at: ab_glyph::Point| {
        Point::from_xy(at.x + (units - centre.0) / 2.0, (units + centre.1) / 2.0 - at.y)
    };
    let mut path = PathBuilder::new();
    for curve in &outline.curves {
        let (OutlineCurve::Line(from, _) | OutlineCurve::Quad(from, ..) | OutlineCurve::Cubic(from, ..)) = *curve;
        let from = place(from);
        if path.last_point() != Some(from) { path.move_to(from.x, from.y); }
        match *curve {
            OutlineCurve::Line(_, to) => { let to = place(to); path.line_to(to.x, to.y); }
            OutlineCurve::Quad(_, control, to) => {
                let (control, to) = (place(control), place(to));
                path.quad_to(control.x, control.y, to.x, to.y);
            }
            OutlineCurve::Cubic(_, first, second, to) => {
                let (first, second, to) = (place(first), place(second), place(to));
                path.cubic_to(first.x, first.y, second.x, second.y, to.x, to.y);
            }
        }
    }
    let path = path.finish().with_context(|| format!("Material Symbol {name:?} has no outline"))?;
    Ok(IconShape::new(units as u16, &[plain(segments(&path, units))])?)
}

pub fn svg(path: &std::path::Path) -> Result<IconShape> {
    let bytes = std::fs::read(path)?;
    let tree = usvg::Tree::from_data(&bytes, &usvg::Options::default())
        .with_context(|| format!("invalid SVG icon {}", path.display()))?;
    let units = f32::from(SVG_UNITS);
    let size = tree.size();
    let scale = units / size.width().max(size.height());
    let transform = Transform::from_row(scale, 0.0, 0.0, scale,
        (units - size.width() * scale) / 2.0, (units - size.height() * scale) / 2.0);
    let mut steps = Vec::new();
    group(tree.root(), transform, Use::Paint, &mut steps)
        .with_context(|| format!("unsupported SVG icon {}", path.display()))?;
    Ok(IconShape::new(SVG_UNITS, &steps)?)
}

/// What the colours of a group mean.
#[derive(Clone, Copy, PartialEq)]
enum Use {
    /// Only how opaque they are. Ink colours the icon.
    Paint,
    /// Nothing. A clip keeps everything inside its paths.
    Clip,
    /// How much a mask lets through, from black to white.
    Luminance,
}

fn group(group: &usvg::Group, transform: Transform, colours: Use, steps: &mut Vec<IconStep>) -> Result<()> {
    ensure!(group.filters().is_empty(), "it uses a filter; icons are plain shapes in one colour");
    let transform = transform.pre_concat(group.transform());
    let mut content = Vec::new();
    for node in group.children() {
        match node {
            usvg::Node::Group(child) => self::group(child, transform, colours, &mut content)?,
            usvg::Node::Path(child) => path(child, transform, colours, &mut content)?,
            usvg::Node::Text(text) => self::group(text.flattened(), transform, colours, &mut content)?,
            usvg::Node::Image(_) => bail!("it contains an image; use Image for pictures"),
        }
    }
    let mut cut = false;
    let mut clip = group.clip_path();
    while let Some(current) = clip {
        let mut shape = Vec::new();
        self::group(current.root(), transform.pre_concat(current.transform()), Use::Clip, &mut shape)?;
        cut |= apply_clip(&mut content, shape)?;
        clip = current.clip_path();
    }
    let mut mask = group.mask();
    while let Some(current) = mask {
        let colours = match current.kind() {
            usvg::MaskType::Luminance => Use::Luminance,
            usvg::MaskType::Alpha => Use::Paint,
        };
        let mut shape = Vec::new();
        self::group(current.root(), transform, colours, &mut shape)?;
        apply_clip(&mut shape, vec![plain(outline(PathBuilder::from_rect(current.rect().to_rect()), transform)?)])?;
        cut |= apply_clip(&mut content, shape)?;
        mask = current.mask();
    }
    let opacity = group.opacity().to_u8();
    if cut || (opacity < 255 && content.len() > 1) {
        ensure!(colours != Use::Luminance || content.iter().all(|step| !matches!(step, IconStep::Path { value: 0..=254, .. })),
            "it has a mask inside a mask; flatten the masks in your drawing app");
        steps.push(IconStep::Layer);
        steps.append(&mut content);
        steps.push(IconStep::Merge { alpha: opacity });
    } else {
        for step in &mut content {
            if let IconStep::Path { alpha, .. } = step { *alpha = (u16::from(*alpha) * u16::from(opacity) / 255) as u8; }
        }
        steps.append(&mut content);
    }
    Ok(())
}

/// Many drawing apps clip artwork to the edges of the icon. Returns whether the clip cut any of it.
fn apply_clip(content: &mut Vec<IconStep>, clip: Vec<IconStep>) -> Result<bool> {
    let mut clipped = content.clone();
    clipped.push(IconStep::Layer);
    clipped.extend(clip);
    clipped.push(IconStep::Clip);
    let draw = |steps: &[IconStep]| Ok::<_, anyhow::Error>(IconShape::new(SVG_UNITS, steps)?.draw(COMPARED_PIXELS));
    let cut = draw(content)?.iter().zip(draw(&clipped)?).any(|(before, after)| before.abs_diff(after) > 1);
    if cut { *content = clipped; }
    Ok(cut)
}

fn path(path: &usvg::Path, transform: Transform, colours: Use, steps: &mut Vec<IconStep>) -> Result<()> {
    if !path.is_visible() { return Ok(()); }
    let start = steps.len();
    if let Some(fill) = path.fill() {
        let (value, alpha) = shade(fill.paint(), fill.opacity(), colours)?;
        steps.push(IconStep::Path {
            even_odd: fill.rule() == usvg::FillRule::EvenOdd, value, alpha,
            segments: outline(path.data().clone(), transform)?,
        });
    }
    if let Some(stroke) = path.stroke().filter(|_| colours != Use::Clip) {
        let (value, alpha) = shade(stroke.paint(), stroke.opacity(), colours)?;
        let stroke = stroke.to_tiny_skia();
        let precision = PathStroker::compute_resolution_scale(&transform);
        let dashed = stroke.dash.as_ref().and_then(|dash| path.data().dash(dash, precision));
        if let Some(edges) = dashed.as_ref().unwrap_or(path.data()).stroke(&stroke, precision) {
            steps.push(IconStep::Path { even_odd: false, value, alpha, segments: outline(edges, transform)? });
        }
    }
    if path.paint_order() == usvg::PaintOrder::StrokeAndFill { steps[start..].reverse(); }
    Ok(())
}

/// Returns the brightness and opacity of a paint, from 0 to 255.
fn shade(paint: &usvg::Paint, opacity: usvg::Opacity, colours: Use) -> Result<(u8, u8)> {
    let shade = |colour: usvg::Color, opacity: usvg::Opacity| match colours {
        Use::Clip => (255, 255),
        Use::Paint => (255, opacity.to_u8()),
        Use::Luminance => (
            (f32::from(colour.red) * 0.2125 + f32::from(colour.green) * 0.7154 + f32::from(colour.blue) * 0.0721).round() as u8,
            opacity.to_u8(),
        ),
    };
    let gradient: &usvg::BaseGradient = match paint {
        usvg::Paint::Color(colour) => return Ok(shade(*colour, opacity)),
        usvg::Paint::LinearGradient(gradient) => gradient,
        usvg::Paint::RadialGradient(gradient) => gradient,
        usvg::Paint::Pattern(_) => bail!("it uses a pattern; icons are plain shapes in one colour"),
    };
    let mut shades = gradient.stops().iter().map(|stop| shade(stop.color(), stop.opacity() * opacity));
    let first = shades.next().context("it has a gradient without colours")?;
    ensure!(shades.all(|shade| shade == first), "it has a gradient that fades; icons are plain shapes in one colour");
    Ok(first)
}

fn plain(segments: Vec<IconSegment>) -> IconStep {
    IconStep::Path { even_odd: false, value: 255, alpha: 255, segments }
}

fn outline(path: Path, transform: Transform) -> Result<Vec<IconSegment>> {
    let path = path.transform(transform).context("it has a shape without a size")?;
    Ok(segments(&path, f32::from(SVG_UNITS)))
}

fn segments(path: &Path, units: f32) -> Vec<IconSegment> {
    let inside = |point: &Point| (0.0..=units).contains(&point.x);
    if !path.points().iter().all(inside) { return cropped_segments(path, units); }
    let at = |point: Point| [point.x.round() as i32, point.y.round() as i32];
    path.segments().filter_map(|segment| Some(match segment {
        PathSegment::MoveTo(to) => IconSegment::Move(at(to)),
        PathSegment::LineTo(to) => IconSegment::Line(at(to)),
        PathSegment::QuadTo(control, to) => IconSegment::Quad([at(control), at(to)]),
        PathSegment::CubicTo(first, second, to) => IconSegment::Cubic([at(first), at(second), at(to)]),
        PathSegment::Close => return None,
    })).collect()
}

/// Follows the icon's edge wherever the path leaves it at the left or right.
fn cropped_segments(path: &Path, units: f32) -> Vec<IconSegment> {
    const CURVE_LINES: usize = 32;
    let between = |from: Point, to: Point, t: f32| Point::from_xy(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
    let mut contours: Vec<Vec<Point>> = Vec::new();
    for segment in path.segments() {
        if let PathSegment::MoveTo(to) = segment { contours.push(vec![to]); continue; }
        let Some(contour) = contours.last_mut() else { continue };
        let from = contour[contour.len() - 1];
        let steps = (1..=CURVE_LINES).map(|step| step as f32 / CURVE_LINES as f32);
        match segment {
            PathSegment::LineTo(to) => contour.push(to),
            PathSegment::QuadTo(control, to) => contour.extend(steps.map(|t| {
                between(between(from, control, t), between(control, to, t), t)
            })),
            PathSegment::CubicTo(first, second, to) => contour.extend(steps.map(|t| {
                let middle = between(first, second, t);
                between(between(between(from, first, t), middle, t), between(middle, between(second, to, t), t), t)
            })),
            PathSegment::MoveTo(_) | PathSegment::Close => {}
        }
    }
    let at = |point: Point| [point.x.clamp(0.0, units).round() as i32, point.y.round() as i32];
    let mut segments = Vec::new();
    for mut contour in contours {
        contour.push(contour[0]);
        segments.push(IconSegment::Move(at(contour[0])));
        for pair in contour.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            let mut crossings = [0.0, units].map(|edge| (edge - from.x) / (to.x - from.x));
            crossings.sort_by(f32::total_cmp);
            for t in crossings.into_iter().filter(|t| *t > 0.0 && *t < 1.0) {
                segments.push(IconSegment::Line(at(between(from, to, t))));
            }
            segments.push(IconSegment::Line(at(to)));
        }
    }
    segments
}

fn find(name: &str) -> Option<char> {
    MATERIAL_SYMBOLS_CODEPOINTS.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let candidate = fields.next()?;
        let codepoint = fields.next()?;
        (candidate == name)
            .then(|| {
                u32::from_str_radix(codepoint, 16)
                    .ok()
                    .and_then(char::from_u32)
            })
            .flatten()
    })
}

fn material_symbols_font(filled: bool, seek: bool) -> Result<&'static FontArc> {
    static OUTLINED_FONT: OnceLock<Result<FontArc, String>> = OnceLock::new();
    static FILLED_FONT: OnceLock<Result<FontArc, String>> = OnceLock::new();
    static SEEK_FONT: OnceLock<Result<FontArc, String>> = OnceLock::new();
    let (font, compressed) = if seek {
        (&SEEK_FONT, MATERIAL_SYMBOLS_SEEK_FONT)
    } else if filled {
        (&FILLED_FONT, MATERIAL_SYMBOLS_FILLED_FONT)
    } else {
        (&OUTLINED_FONT, MATERIAL_SYMBOLS_OUTLINED_FONT)
    };
    font.get_or_init(|| {
        let bytes = miniz_oxide::inflate::decompress_to_vec_zlib(compressed)
            .map_err(|error| format!("could not decompress Material Symbols: {error:?}"))?;
        FontArc::try_from_vec(bytes)
            .map_err(|error| format!("Material Symbols font is invalid: {error}"))
    })
    .as_ref()
    .map_err(|error| anyhow!(error.clone()))
}

#[cfg(test)]
#[path = "../../../test/unit/compiler-icons.rs"]
mod tests;
