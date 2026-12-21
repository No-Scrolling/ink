use std::{path::Path, sync::{OnceLock, RwLock}};

use ab_glyph::{Font, FontArc, FontRef, GlyphId};
use rustc_hash::FxHashMap;

use super::{FontWeight, PRIMARY_FACES};

/// Android's font configurations, newest first. A file that reads but does not parse or
/// select must not hide the next one.
#[cfg(target_os = "android")]
fn configs() -> impl Iterator<Item = String> {
    ["/system/etc/font_fallback.xml", "/system/etc/fonts.xml"].into_iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
}

fn is_ignored(node: &roxmltree::Node) -> bool {
    matches!(node.attribute("ignore"), Some("true" | "1"))
}

fn font_file(font: &roxmltree::Node, directory: &Path) -> Option<SystemFont> {
    // Only direct text belongs to the filename; <axis> children carry metadata.
    let filename: String = font.children().filter(|node| node.is_text())
        .filter_map(|node| node.text()).collect();
    let filename = filename.trim();
    if filename.is_empty() { return None; }
    let index = font.attribute("index").unwrap_or("0").parse().ok()?;
    Some(SystemFont { path: directory.join(filename), index, data: OnceLock::new(), font: OnceLock::new() })
}

fn font_weight(font: &roxmltree::Node) -> u16 {
    font.attribute("weight").unwrap_or("400").parse().unwrap_or(400)
}

/// The static Roboto that Android 14 and later ship for renderers without variable font support.
#[cfg(target_os = "android")]
const FALLBACK: &str = "/system/fonts/RobotoStatic-Regular.ttf";

/// Android's default sans-serif family: the first family in the font configuration, or a
/// single fallback face when Ink cannot draw that.
///
/// Ink draws static faces only. ab_glyph renders a variable font at its default instance, so
/// it cannot honour the weights that `<axis>` settings select; such families are left out.
pub(super) struct SystemFamily {
    /// Distinct faces chosen for Ink's weights. The regular face comes first.
    fonts: Vec<SystemFont>,
    /// The face in `fonts` for each [`FontWeight`] slot.
    slots: [usize; PRIMARY_FACES],
    /// Which configuration the family came from; the fallback chain must use the same one.
    /// The fallback face comes from none.
    config: Option<usize>,
}

impl SystemFamily {
    #[cfg(target_os = "android")]
    pub(super) fn load() -> &'static Self {
        Self::first_usable(configs(), Path::new("/system/fonts"))
            .or_else(|| Self::single(FALLBACK.into()))
            .unwrap_or_else(|| panic!("no usable system font: the default sans-serif family and {FALLBACK} cannot be opened"))
    }

    /// One face that draws every weight, if it opens.
    pub(super) fn single(path: std::path::PathBuf) -> Option<&'static Self> {
        let font = SystemFont { path, index: 0, data: OnceLock::new(), font: OnceLock::new() };
        let family = &*Box::leak(Box::new(Self { fonts: vec![font], slots: [0; PRIMARY_FACES], config: None }));
        family.is_usable().then_some(family)
    }

    /// The family from the first configuration whose regular face opens. Faces map into a
    /// static family, so a rejected candidate is leaked; there are at most two.
    pub(super) fn first_usable(configs: impl Iterator<Item = String>, directory: &Path) -> Option<&'static Self> {
        configs.enumerate()
            .filter_map(|(config, xml)| Some(Self { config: Some(config), ..Self::from_xml(&xml, directory)? }))
            .map(|family| &*Box::leak(Box::new(family)))
            .find(|family| family.is_usable())
    }

    pub(super) fn from_xml(xml: &str, directory: &Path) -> Option<Self> {
        let document = roxmltree::Document::parse(xml).ok()?;
        let root = document.root_element();
        if !root.has_tag_name("familyset") { return None; }
        let family = root.children().find(|node| node.has_tag_name("family"))?;
        if is_ignored(&family) { return None; }
        let faces: Vec<_> = family.children()
            .filter(|node| node.has_tag_name("font"))
            .filter(|node| node.attribute("style").unwrap_or("normal") == "normal")
            .filter(|node| !node.has_attribute("fallbackFor") && !node.has_attribute("supportedAxes"))
            .filter(|node| !node.children().any(|child| child.has_tag_name("axis")))
            .collect();
        let mut fonts: Vec<SystemFont> = Vec::new();
        let mut slots = [0; PRIMARY_FACES];
        for weight in FontWeight::ALL {
            // The nearest weight wins; the earlier face wins a tie, as in fonts.xml order.
            let face = faces.iter().min_by_key(|node| font_weight(node).abs_diff(weight.value()))?;
            let font = font_file(face, directory)?;
            slots[weight.slot()] = fonts.iter()
                .position(|known| known.path == font.path && known.index == font.index)
                .unwrap_or_else(|| { fonts.push(font); fonts.len() - 1 });
        }
        Some(Self { fonts, slots, config: None })
    }

    /// Whether the regular face opens.
    pub(super) fn is_usable(&'static self) -> bool {
        self.fonts[self.slots[FontWeight::Regular.slot()]].get().is_some()
    }

    /// The face for `weight` and its font index. Maps it on first use. A face that fails to
    /// open uses the regular face, which keeps the family's metrics.
    pub(super) fn face(&'static self, weight: FontWeight) -> (usize, &'static FontArc) {
        let slot = self.slots[weight.slot()];
        if let Some(font) = self.fonts[slot].get() { return (slot, font); }
        let regular = self.slots[FontWeight::Regular.slot()];
        (regular, self.fonts[regular].get().expect("the regular face was checked before use"))
    }

    pub(super) fn regular_data(&'static self) -> (&'static [u8], u32) {
        let font = &self.fonts[self.slots[FontWeight::Regular.slot()]];
        font.get().expect("the regular face was checked before use");
        (font.data.get().and_then(Option::as_ref).map(|data| &data[..]).expect("an opened face is mapped"), font.index)
    }
}

#[derive(Default)]
pub(super) struct SystemFonts {
    fonts: Vec<SystemFont>,
    characters: RwLock<FxHashMap<char, Option<(usize, GlyphId)>>>,
}

struct SystemFont {
    path: std::path::PathBuf,
    index: u32,
    data: OnceLock<Option<memmap2::Mmap>>,
    font: OnceLock<Option<FontArc>>,
}

impl SystemFont {
    fn get(&'static self) -> Option<&'static FontArc> {
        self.font.get_or_init(|| {
            let data = self.data.get_or_init(|| {
                let file = std::fs::File::open(&self.path).ok()?;
                // System fonts are read-only. The static collection owns the mapping
                // for the font's lifetime; the OS pages in only what is used.
                unsafe { memmap2::Mmap::map(&file).ok() }
            }).as_ref()?;
            FontRef::try_from_slice_and_index(data, self.index).ok().map(FontArc::new)
        }).as_ref()
    }
}

impl SystemFonts {
    /// The fallback chain after the primary faces. Leave out the default family when Ink
    /// already draws it as the primary font.
    #[cfg(target_os = "android")]
    pub(super) fn load(primary: &SystemFamily) -> Self {
        Self::for_primary(configs(), Path::new("/system/fonts"), primary)
    }

    /// With the default family as the primary font, the chain comes from its configuration,
    /// which may not be the first that parses. Otherwise the first parsing configuration is used.
    pub(super) fn for_primary(configs: impl Iterator<Item = String>, directory: &Path, primary: &SystemFamily) -> Self {
        let mut configs = configs.enumerate();
        match primary.config {
            Some(config) => configs.nth(config)
                .and_then(|(_, xml)| Self::from_xml(&xml, directory, true)),
            // A config with no usable face must not hide the next one's chain.
            None => configs.find_map(|(_, xml)| Self::from_xml(&xml, directory, false).filter(|chain| !chain.fonts.is_empty())),
        }.unwrap_or_default()
    }

    pub(super) fn from_xml(xml: &str, directory: &Path, skip_default: bool) -> Option<Self> {
        let document = roxmltree::Document::parse(xml).ok()?;
        let root = document.root_element();
        if !root.has_tag_name("familyset") { return None; }
        let mut fonts = Vec::new();
        let families: Vec<_> = root.children().filter(|node| node.has_tag_name("family")).collect();
        for (position, family) in families.iter().enumerate() {
            if is_ignored(family) || (position == 0 && skip_default) { continue; }
            // The first family is Android's default. Other named families are
            // alternatives (serif, monospace, etc.), not the sans-serif fallback.
            if position != 0 && family.has_attribute("name") { continue; }
            // Prefer non-UI metrics, as TextView does for apps targeting API 35+.
            // Keep compact-only families on devices without an elegant counterpart.
            if family.attribute("variant") == Some("compact") && families.iter().any(|other| {
                other.attribute("variant") == Some("elegant")
                    && other.attribute("lang") == family.attribute("lang")
                    && !is_ignored(other)
            }) { continue; }
            let candidates: Vec<_> = family.children()
                .filter(|node| node.has_tag_name("font"))
                .filter(|node| node.attribute("style").unwrap_or("normal") == "normal")
                .filter(|node| matches!(node.attribute("fallbackFor"), None | Some("sans-serif")))
                .collect();
            let specific = candidates.iter().any(|node| node.attribute("fallbackFor") == Some("sans-serif"));
            let font = candidates.into_iter()
                .filter(|node| !specific || node.attribute("fallbackFor") == Some("sans-serif"))
                .min_by_key(|node| node.attribute("weight").unwrap_or("400").parse::<u16>()
                    .unwrap_or(400).abs_diff(400));
            let Some(font) = font else { continue; };
            if font.attribute("index").is_some_and(|index| index.parse::<u32>().is_err()) { return None; }
            let Some(font) = font_file(&font, directory) else { continue; };
            if fonts.iter().any(|known: &SystemFont| known.path == font.path && known.index == font.index) { continue; }
            fonts.push(font);
        }
        Some(Self { fonts, characters: RwLock::new(FxHashMap::default()) })
    }

    pub(super) fn resolve(&'static self, character: char) -> Option<(usize, &'static FontArc, GlyphId)> {
        let cached = self.characters.read().unwrap().get(&character).copied();
        let resolved = cached.unwrap_or_else(|| {
            // Cache misses too: unsupported characters must not scan the chain each frame.
            let resolved = self.fonts.iter().enumerate().find_map(|(index, font)| {
                let font = font.get()?;
                let glyph = font.glyph_id(character);
                // Colour emoji fonts precede some symbol fonts in Android's chain, but
                // their bitmap glyphs have no outline to rasterise; keep looking.
                let drawable = character.is_whitespace() || font.outline(glyph).is_some();
                (glyph.0 != 0 && drawable).then_some((index + PRIMARY_FACES, glyph))
            });
            self.characters.write().unwrap().insert(character, resolved);
            resolved
        });
        let (index, glyph) = resolved?;
        // Primary faces own the lowest indices. Failed files never renumber later fonts.
        Some((index, self.fonts[index - PRIMARY_FACES].get()?, glyph))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(xml: &str) -> &'static SystemFonts {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fonts");
        Box::leak(Box::new(SystemFonts::from_xml(xml, &directory, false).unwrap()))
    }

    #[test]
    fn configured_thai_fallback_rasterises_a_glyph_from_the_selected_collection_face() {
        let fonts = fixture(include_str!("../../tests/fixtures/fonts/fonts.xml"));
        assert!(fonts.fonts.iter().all(|font| font.data.get().is_none()));
        assert_eq!(fonts.resolve('A').unwrap().0, PRIMARY_FACES + 1);
        assert!(fonts.fonts[2].data.get().is_none(), "later fonts stay unopened");
        let (index, font, glyph) = fonts.resolve('ฅ').expect("Thai must resolve through fonts.xml");
        assert_eq!(index, PRIMARY_FACES + 2, "missing files must not renumber atlas keys");
        assert_eq!(glyph, GlyphId(1));
        assert_eq!(font.glyph_id('ฅ'), glyph);
        assert_eq!(font.glyph_id('A'), GlyphId(0), "TTC face zero is the Latin font");
        let outline = font.outline_glyph(glyph.with_scale(40.0)).unwrap();
        let mut covered = 0;
        outline.draw(|_, _, coverage| { if coverage > 0.5 { covered += 1; } });
        assert!(covered > 200, "the synthetic triangle must produce visible pixels");
        let again = fonts.resolve('ฅ').unwrap();
        assert_eq!((again.0, again.2), (index, glyph));
        assert!(std::ptr::eq(again.1, font));
        assert!(fonts.fonts[3].data.get().is_none(), "lookup stops at the matching font");
        assert_eq!(fonts.characters.read().unwrap().get(&'ฅ'), Some(&Some((PRIMARY_FACES + 2, GlyphId(1)))));
        assert!(fonts.resolve('\u{10ffff}').is_none());
        assert_eq!(fonts.characters.read().unwrap().get(&'\u{10ffff}'), Some(&None));
    }

    #[test]
    fn modern_config_defaults_and_sans_specific_fallback_keep_their_order() {
        let fonts = fixture(r#"<familyset>
            <family name="sans-serif"><font supportedAxes="wght,ital">missing.ttf</font></family>
            <family lang="und-Thai" ignore="1"><font index="1">fallback.ttc</font></family>
            <family lang="und-Thai">
                <font>fallback.ttc</font>
                <font fallbackFor="serif">fallback.ttc</font>
                <font fallbackFor="sans-serif" index="1" supportedAxes="wght">fallback.ttc</font>
            </family>
            <family lang="und-Thai"><font index="1">fallback.ttc</font></family>
            <family lang="und-Latn" variant="compact"><font>fallback.ttc</font></family>
        </familyset>"#);
        assert_eq!(fonts.resolve('ฅ').unwrap().0, PRIMARY_FACES + 1);
        assert_eq!(fonts.resolve('A').unwrap().0, PRIMARY_FACES + 2);
        assert_eq!(fonts.fonts.len(), 3, "duplicate file/face pairs share an atlas index");
    }

    #[test]
    fn symbols_skip_an_earlier_colour_emoji_font_without_outlines() {
        let fonts = fixture(r#"<familyset>
            <family name="sans-serif"><font>missing.ttf</font></family>
            <family lang="und-Zsye"><font index="2">fallback.ttc</font></family>
            <family lang="und-Zsym"><font index="3">fallback.ttc</font></family>
        </familyset>"#);
        let (index, font, glyph) = fonts.resolve('♥').expect("the symbol font draws the heart");
        assert_eq!(index, PRIMARY_FACES + 2);
        assert!(font.outline(glyph).is_some());
    }

    fn family(xml: &str) -> Option<&'static SystemFamily> {
        // Public Sans stands in for the device family: real files with known weights.
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
        SystemFamily::from_xml(xml, &directory).map(|family| &*Box::leak(Box::new(family)))
    }

    fn advance(font: &FontArc, character: char) -> f32 {
        font.h_advance_unscaled(font.glyph_id(character))
    }

    // The Light Phone III's first family: static faces at 100, 300, 400, 700 and 900.
    const LIGHT_PHONE_FAMILY: &str = r#"<familyset version="23">
        <!-- first font is default -->
        <family name="sans-serif">
            <font weight="100" style="normal">AkkuratLLTT-Thin.ttf</font>
            <font weight="100" style="italic">AkkuratLLTT-ThinItalic.ttf</font>
            <font weight="300" style="normal">PublicSans-Light.ttf</font>
            <font weight="300" style="italic">AkkuratLLTT-LightItalic.ttf</font>
            <font weight="400" style="normal">PublicSans-Regular.ttf</font>
            <font weight="400" style="italic">AkkuratLLTT-Italic.ttf</font>
            <font weight="700" style="normal">AkkuratLLTT-Bold.ttf</font>
            <font weight="900" style="normal">AkkuratLLTT-Black.ttf</font>
        </family>
        <alias name="sans-serif-light" to="sans-serif" weight="300" />
        <family lang="und-Thai"><font weight="400">NotoSansThai-Regular.ttf</font></family>
    </familyset>"#;

    #[test]
    fn the_first_family_supplies_each_weight_from_its_static_faces() {
        let family = family(LIGHT_PHONE_FAMILY).unwrap();
        assert!(family.fonts.iter().all(|font| font.data.get().is_none()), "selection opens no files");
        assert!(family.is_usable());
        let (regular_index, regular) = family.face(FontWeight::Regular);
        assert_eq!(regular_index, 0, "the regular face keeps font index zero");
        // Advances of '0' in the Public Sans files, in font units.
        assert_eq!(advance(regular, '0'), 1224.0);
        assert!(family.fonts[1].data.get().is_none(), "the light face maps on first use");
        let (light_index, light) = family.face(FontWeight::Light);
        assert_eq!(light_index, 1);
        assert_eq!(advance(light, '0'), 1206.0);
        assert_eq!(family.fonts.len(), 2, "unused weights are never opened");
        let (data, index) = family.regular_data();
        assert_eq!((data.len(), index), (60_816, 0), "text fields receive the regular file");
    }

    #[test]
    fn a_missing_weight_uses_the_nearest_face_and_shares_its_index() {
        let family = family(r#"<familyset>
            <family name="sans-serif">
                <font weight="100">missing-thin.ttf</font>
                <font weight="400">PublicSans-Regular.ttf</font>
                <font weight="700">missing-bold.ttf</font>
            </family>
        </familyset>"#).unwrap();
        assert_eq!(family.face(FontWeight::Light).0, 0, "300 is nearer 400 than 100");
        assert_eq!(advance(family.face(FontWeight::Light).1, '0'), 1224.0);

        let family = self::family(r#"<familyset><family name="sans-serif">
            <font weight="300">missing-light.ttf</font>
            <font weight="400">PublicSans-Regular.ttf</font>
        </family></familyset>"#).unwrap();
        assert_eq!(family.face(FontWeight::Light).0, 0, "an unreadable light file keeps the family's regular face");
    }

    #[test]
    fn variable_ignored_or_unreadable_default_families_are_not_used() {
        // The emulator's Roboto selects weights with axes, which Ink cannot apply.
        assert!(family(r#"<familyset><family name="sans-serif">
            <font weight="300" style="normal">PublicSans-Light.ttf<axis tag="wght" stylevalue="300" /></font>
            <font weight="400" style="normal">PublicSans-Regular.ttf<axis tag="wght" stylevalue="400" /></font>
        </family></familyset>"#).is_none());
        assert!(family(r#"<familyset><family name="sans-serif">
            <font weight="400" supportedAxes="wght,ital">PublicSans-Regular.ttf</font>
        </family></familyset>"#).is_none());
        assert!(family(r#"<familyset><family name="sans-serif" ignore="true">
            <font weight="400">PublicSans-Regular.ttf</font>
        </family></familyset>"#).is_none());
        assert!(family(r#"<familyset><family name="sans-serif">
            <font weight="400" style="italic">PublicSans-Regular.ttf</font>
        </family></familyset>"#).is_none());
        assert!(!family(r#"<familyset><family name="sans-serif">
            <font weight="400">missing.ttf</font>
        </family></familyset>"#).unwrap().is_usable());
    }

    #[test]
    fn the_fallback_chain_leaves_out_a_default_family_drawn_as_the_primary_font() {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fonts");
        let xml = r#"<familyset>
            <family name="sans-serif"><font weight="400">fallback.ttc</font></family>
            <family lang="und-Thai"><font index="1">fallback.ttc</font></family>
        </familyset>"#;
        let with_default = Box::leak(Box::new(SystemFonts::from_xml(xml, &directory, false).unwrap()));
        assert_eq!(with_default.resolve('A').unwrap().0, PRIMARY_FACES, "the default family is the first fallback");
        let without_default = Box::leak(Box::new(SystemFonts::from_xml(xml, &directory, true).unwrap()));
        assert!(without_default.resolve('A').is_none(), "the primary font already had its chance");
        assert_eq!(without_default.resolve('ฅ').unwrap().0, PRIMARY_FACES);
    }

    #[test]
    fn an_unusable_first_config_does_not_hide_the_next() {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
        let unusable = r#"<familyset><family name="sans-serif"><font weight="400">missing.ttf</font></family></familyset>"#;
        let usable = r#"<familyset><family name="sans-serif"><font weight="400">PublicSans-Regular.ttf</font></family></familyset>"#;
        let family = SystemFamily::first_usable(["<familyset><family>".to_owned(), unusable.to_owned(), usable.to_owned()].into_iter(), &assets)
            .expect("fonts.xml supplies the family when font_fallback.xml cannot");
        assert_eq!(advance(family.face(FontWeight::Regular).1, '0'), 1224.0);
        assert!(SystemFamily::first_usable([unusable.to_owned()].into_iter(), &assets).is_none());

        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fonts");
        let fallback = SystemFamily::single(assets.join("PublicSans-Regular.ttf")).unwrap();
        let chain = Box::leak(Box::new(SystemFonts::for_primary(
            ["<familyset><family>".to_owned(), include_str!("../../tests/fixtures/fonts/fonts.xml").to_owned()].into_iter(),
            &fixtures, fallback,
        )));
        assert!(chain.resolve('ฅ').is_some(), "a malformed first config keeps the fallback chain");
        let chain = Box::leak(Box::new(SystemFonts::for_primary(
            ["<familyset/>".to_owned(), include_str!("../../tests/fixtures/fonts/fonts.xml").to_owned()].into_iter(),
            &fixtures, fallback,
        )));
        assert!(chain.resolve('ฅ').is_some(), "an empty first config keeps the fallback chain");
    }

    #[test]
    fn the_fallback_chain_comes_from_the_config_that_supplied_the_primary_font() {
        // The first config parses, but its regular face is missing and its fallback lacks Thai.
        // The second supplies both the primary font and the Thai fallback.
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fonts");
        let configs = || [
            r#"<familyset><family name="sans-serif"><font weight="400">missing.ttf</font></family>
                <family><font>missing-fallback.ttf</font></family></familyset>"#.to_owned(),
            r#"<familyset><family name="sans-serif"><font weight="400">fallback.ttc</font></family>
                <family lang="und-Thai"><font index="1">fallback.ttc</font></family></familyset>"#.to_owned(),
        ].into_iter();
        let family = SystemFamily::first_usable(configs(), &directory).expect("the second config's face opens");
        let chain = Box::leak(Box::new(SystemFonts::for_primary(configs(), &directory, family)));
        assert_eq!(chain.resolve('ฅ').map(|(index, _, _)| index), Some(PRIMARY_FACES), "Thai comes from the same config");
        assert!(chain.resolve('A').is_none(), "the default family is the primary font, not a fallback");
    }

    #[test]
    fn the_fallback_face_draws_every_weight_and_keeps_the_default_family_as_a_fallback() {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
        assert!(SystemFamily::single(assets.join("missing.ttf")).is_none());
        let fallback = SystemFamily::single(assets.join("PublicSans-Regular.ttf")).unwrap();
        for weight in FontWeight::ALL {
            let (index, font) = fallback.face(weight);
            assert_eq!((index, advance(font, '0')), (0, 1224.0));
        }
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fonts");
        let xml = r#"<familyset><family name="sans-serif"><font weight="400">fallback.ttc</font></family></familyset>"#;
        let chain = Box::leak(Box::new(SystemFonts::for_primary([xml.to_owned()].into_iter(), &fixtures, fallback)));
        assert_eq!(chain.resolve('A').map(|(index, _, _)| index), Some(PRIMARY_FACES));
    }

    #[test]
    fn malformed_config_does_not_produce_a_partial_chain() {
        let directory = Path::new("/system/fonts");
        assert!(SystemFonts::from_xml("<familyset><family>", directory, false).is_none());
        assert!(SystemFonts::from_xml("<unrelated/>", directory, false).is_none());
    }
}
