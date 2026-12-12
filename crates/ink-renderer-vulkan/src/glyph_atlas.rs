use std::{collections::HashMap, sync::Arc};

use ab_glyph::{Font, GlyphId, PxScale, ScaleFont};
use anyhow::{Result, anyhow};
use ink_core::{FontFace, FontWeight, Mask, font_for_character};

use crate::gpu;

// One small page is enough for simple screens. On pressure switch once to
// the normal paged atlas, retaining the CPU rasters for the retry.
const INITIAL_SIZE: u32 = 512;
const PAGE_SIZE: u32 = 2048;
const MAX_SIZE: u32 = 4096;
const PADDING: u32 = 1;
pub(crate) const MAX_PAGES: usize = (MAX_SIZE / PAGE_SIZE).pow(2) as usize;
const GLYPH_RASTER_CACHE_BYTES: usize = 2 * 1024 * 1024;
const MAX_GLYPH_RASTERS: usize = 4096;

#[derive(Clone, Copy)]
pub(crate) struct CachedGlyph {
    pub location: AtlasLocation,
    pub atlas_x: u32,
    pub atlas_y: u32,
    pub width: u32,
    pub height: u32,
    pub offset_x: f32,
    pub offset_y: f32,
}

struct GlyphRaster {
    width: u32,
    height: u32,
    offset_x: f32,
    offset_y: f32,
    pixels: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct GlyphRasterCache {
    glyphs: HashMap<(usize, GlyphId, u16), Arc<GlyphRaster>>,
    pub bytes: usize,
    #[cfg(feature = "perf")]
    pub rasterisations: u64,
    #[cfg(feature = "perf")]
    pub hits: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct CachedCharacter {
    pub font_index: usize,
    pub font: &'static FontFace,
    pub id: GlyphId,
    pub advance: f32,
    pub bitmap: Option<CachedGlyph>,
}

#[derive(Clone, Copy)]
pub(crate) struct CachedMask {
    pub location: AtlasLocation,
    pub atlas_x: u32,
    pub atlas_y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct AtlasLocation {
    pub page: usize,
    // Resident entries use batch 0. Streamed batches are numbered from 1.
    pub batch: usize,
}

#[derive(Debug)]
pub(crate) enum AtlasSpace {
    LargerPage(u32),
    AllPagesInUse,
}

impl std::fmt::Display for AtlasSpace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the Ink glyph atlas has no room for this raster")
    }
}

impl std::error::Error for AtlasSpace {}

pub(crate) struct MaskUpload {
    pub origin: [u32; 2],
    pub size: [u32; 2],
    pub pixels: Arc<[u8]>,
}

struct GlyphStream {
    page: usize,
    batches: Vec<Vec<MaskUpload>>,
}

#[derive(Default)]
struct Shelf {
    x: u32,
    y: u32,
    height: u32,
}

impl Shelf {
    fn place(&mut self, side: u32, width: u32, height: u32) -> Option<[u32; 2]> {
        let new_row = self.x + width > side;
        let x = if new_row { 0 } else { self.x };
        let y = if new_row {
            self.y + self.height
        } else {
            self.y
        };
        if y + height > side {
            return None;
        }
        *self = Self {
            x: x + width,
            y,
            height: if new_row {
                height
            } else {
                self.height.max(height)
            },
        };
        Some([x, y])
    }
}

struct Page {
    texture: gpu::Texture,
    bind_group: gpu::BindGroup,
    shelf: Shelf,
    last_used: u64,
    generation: u64,
    needs_clear: bool,
}

pub(crate) struct GlyphAtlas {
    pub size: u32,
    pub rasters: GlyphRasterCache,
    pub characters: HashMap<(char, FontWeight, u16), CachedCharacter>,
    pages: Vec<Page>,
    glyphs: HashMap<(usize, GlyphId, u16), CachedGlyph>,
    masks: HashMap<u64, CachedMask>,
    frame: u64,
    next_generation: u64,
    stream: Option<GlyphStream>,
    #[cfg(feature = "perf")]
    cache_misses: u64,
    #[cfg(feature = "perf")]
    uploaded_bytes: u64,
}

impl GlyphAtlas {
    pub fn new() -> Result<Self> {
        Ok(Self {
            size: INITIAL_SIZE,
            rasters: GlyphRasterCache::default(),
            characters: HashMap::new(),
            pages: Vec::new(),
            glyphs: HashMap::new(),
            masks: HashMap::new(),
            frame: 0,
            next_generation: 1,
            stream: None,
            #[cfg(feature = "perf")]
            cache_misses: 0,
            #[cfg(feature = "perf")]
            uploaded_bytes: 0,
        })
    }

    pub fn begin_frame(&mut self) {
        self.frame += 1;
    }

    pub fn bind_group(&self, page: usize) -> &gpu::BindGroup {
        &self.pages[page].bind_group
    }

    pub fn texture(&self, page: usize) -> &gpu::Texture {
        &self.pages[page].texture
    }

    #[cfg(feature = "perf")]
    pub fn texture_bytes(&self) -> usize {
        self.pages.len() * self.size as usize * self.size as usize
    }

    pub fn generation(&self, page: usize) -> u64 {
        self.pages[page].generation
    }

    pub fn reuse(&mut self, generations: &[u64; MAX_PAGES]) -> bool {
        if generations.iter().enumerate().any(|(index, &generation)| {
            generation != 0
                && self
                    .pages
                    .get(index)
                    .is_none_or(|page| page.generation != generation)
        }) {
            return false;
        }
        for (page, &generation) in self.pages.iter_mut().zip(generations) {
            if generation != 0 {
                page.last_used = self.frame;
            }
        }
        true
    }

    fn check_size(&self, width: u32, height: u32) -> Result<()> {
        let side = width.max(height) + 2 * PADDING;
        if side > MAX_SIZE {
            return Err(anyhow!(
                "an Ink glyph or mask exceeds the 4096 px atlas dimension"
            ));
        }
        if side > self.size {
            let size = if side <= PAGE_SIZE { PAGE_SIZE } else { MAX_SIZE };
            return Err(AtlasSpace::LargerPage(size).into());
        }
        Ok(())
    }

    pub fn restore_pages(&mut self, queue: &gpu::Queue) {
        self.resize(queue, PAGE_SIZE);
    }

    pub fn resize(&mut self, queue: &gpu::Queue, size: u32) {
        queue.discard_texture_uploads(
            &self
                .pages
                .iter()
                .map(|page| &page.texture)
                .collect::<Vec<_>>(),
        );
        self.pages.clear();
        self.glyphs.clear();
        self.characters.clear();
        self.masks.clear();
        self.size = size;
    }

    pub fn is_large(&self) -> bool {
        self.size == MAX_SIZE
    }

    fn recycle(&mut self, index: usize) {
        let page = &mut self.pages[index];
        page.shelf = Shelf::default();
        page.generation = self.next_generation;
        self.next_generation += 1;
        page.needs_clear = true;
        self.glyphs.retain(|_, glyph| glyph.location.page != index);
        self.characters.retain(|_, character| {
            character
                .bitmap
                .is_none_or(|glyph| glyph.location.page != index)
        });
        self.masks.retain(|_, mask| mask.location.page != index);
    }

    pub fn begin_stream(&mut self, queue: &gpu::Queue) {
        let page = self.pages.len() - 1;
        queue.discard_texture_uploads(&[&self.pages[page].texture]);
        self.recycle(page);
        self.stream = Some(GlyphStream {
            page,
            batches: vec![Vec::new()],
        });
    }

    pub fn end_stream(&mut self) -> Vec<Vec<MaskUpload>> {
        let stream = self.stream.take().unwrap();
        self.recycle(stream.page);
        stream.batches
    }

    fn resident_slot(
        &mut self,
        queue: &gpu::Queue,
        width: u32,
        height: u32,
    ) -> Result<(usize, [u32; 2])> {
        for (index, page) in self.pages.iter_mut().enumerate() {
            if let Some(origin) = page.shelf.place(self.size, width, height) {
                return Ok((index, origin));
            }
        }

        if self.size == INITIAL_SIZE && !self.pages.is_empty() {
            return Err(AtlasSpace::LargerPage(PAGE_SIZE).into());
        }
        let page_limit = if self.is_large() { 1 } else { MAX_PAGES };
        let index = if self.pages.len() < page_limit {
            let texture = queue.texture(self.size, self.size, true);
            self.pages.push(Page {
                bind_group: texture.bind_group(),
                texture,
                shelf: Shelf::default(),
                last_used: self.frame,
                generation: self.next_generation,
                needs_clear: false,
            });
            self.next_generation += 1;
            self.pages.len() - 1
        } else {
            let Some((index, _)) = self
                .pages
                .iter()
                .enumerate()
                .filter(|(_, page)| page.last_used != self.frame)
                .min_by_key(|(_, page)| page.last_used)
            else {
                return Err(AtlasSpace::AllPagesInUse.into());
            };
            self.recycle(index);
            index
        };
        Ok((
            index,
            self.pages[index]
                .shelf
                .place(self.size, width, height)
                .unwrap(),
        ))
    }

    fn upload(
        &mut self,
        queue: &gpu::Queue,
        size: [u32; 2],
        pixels: &[u8],
    ) -> Result<(AtlasLocation, [u32; 2])> {
        let [width, height] = size.map(|side| side + 2 * PADDING);
        let (page, batch, [x, y]) = if let Some(stream) = &self.stream {
            let page = stream.page;
            if let Some(origin) = self.pages[page].shelf.place(self.size, width, height) {
                (page, stream.batches.len(), origin)
            } else {
                self.recycle(page);
                let stream = self.stream.as_mut().unwrap();
                stream.batches.push(Vec::new());
                (
                    page,
                    stream.batches.len(),
                    self.pages[page]
                        .shelf
                        .place(self.size, width, height)
                        .unwrap(),
                )
            }
        } else {
            let (page, origin) = self.resident_slot(queue, width, height)?;
            (page, 0, origin)
        };

        let origin = [x + PADDING, y + PADDING];
        let slot = &mut self.pages[page];
        slot.last_used = self.frame;
        if let Some(stream) = &mut self.stream {
            stream.batches.last_mut().unwrap().push(MaskUpload {
                origin,
                size,
                pixels: Arc::from(pixels),
            });
        } else {
            if std::mem::take(&mut slot.needs_clear) {
                queue.clear_texture(&slot.texture);
            }
            queue.write_texture(&slot.texture, origin, size, pixels);
        }

        #[cfg(feature = "perf")]
        {
            self.cache_misses += 1;
            self.uploaded_bytes += pixels.len() as u64;
        }
        Ok((AtlasLocation { page, batch }, [x, y]))
    }

    pub fn character(
        &mut self,
        queue: &gpu::Queue,
        character: char,
        weight: FontWeight,
        size: u16,
    ) -> Result<CachedCharacter> {
        if let Some(&cached) = self.characters.get(&(character, weight, size)) {
            if let Some(glyph) = cached.bitmap {
                self.pages[glyph.location.page].last_used = self.frame;
            }
            return Ok(cached);
        }
        let (font_index, font) = font_for_character(character, weight);
        let id = font.glyph_id(character);
        let cached = CachedCharacter {
            font_index,
            font,
            id,
            advance: font.as_scaled(PxScale::from(size as f32)).h_advance(id),
            bitmap: self.glyph(queue, font_index, font, id, size)?,
        };
        if self.characters.len() == 4096 {
            self.characters.clear();
        }
        self.characters.insert((character, weight, size), cached);
        Ok(cached)
    }

    fn glyph(
        &mut self,
        queue: &gpu::Queue,
        font_index: usize,
        font: &impl Font,
        id: GlyphId,
        size: u16,
    ) -> Result<Option<CachedGlyph>> {
        if let Some(&glyph) = self.glyphs.get(&(font_index, id, size)) {
            self.pages[glyph.location.page].last_used = self.frame;
            return Ok(Some(glyph));
        }

        let key = (font_index, id, size);
        let raster = if let Some(raster) = self.rasters.glyphs.get(&key) {
            #[cfg(feature = "perf")]
            {
                self.rasters.hits += 1;
            }
            raster.clone()
        } else {
            let Some(outlined) = font.outline_glyph(id.with_scale(size as f32)) else {
                return Ok(None);
            };
            let bounds = outlined.px_bounds();
            let width = bounds.width() as u32;
            let height = bounds.height() as u32;
            if width == 0 || height == 0 {
                return Ok(None);
            }
            self.check_size(width, height)?;
            let mut pixels = vec![0; (width * height) as usize];
            outlined.draw(|x, y, coverage| {
                pixels[(y * width + x) as usize] = (coverage * 255.0).round() as u8;
            });
            let raster = Arc::new(GlyphRaster {
                width,
                height,
                offset_x: bounds.min.x - PADDING as f32,
                offset_y: bounds.min.y - PADDING as f32,
                pixels,
            });
            #[cfg(feature = "perf")]
            {
                self.rasters.rasterisations += 1;
            }
            if raster.pixels.len() <= GLYPH_RASTER_CACHE_BYTES {
                if self.rasters.bytes + raster.pixels.len() > GLYPH_RASTER_CACHE_BYTES
                    || self.rasters.glyphs.len() == MAX_GLYPH_RASTERS
                {
                    self.rasters.glyphs.clear();
                    self.rasters.bytes = 0;
                }
                self.rasters.bytes += raster.pixels.len();
                self.rasters.glyphs.insert(key, raster.clone());
            }
            raster
        };
        self.check_size(raster.width, raster.height)?;
        let (location, [atlas_x, atlas_y]) =
            self.upload(queue, [raster.width, raster.height], &raster.pixels)?;
        let glyph = CachedGlyph {
            location,
            atlas_x,
            atlas_y,
            width: raster.width + PADDING * 2,
            height: raster.height + PADDING * 2,
            offset_x: raster.offset_x,
            offset_y: raster.offset_y,
        };
        self.glyphs.insert(key, glyph);
        Ok(Some(glyph))
    }

    pub fn mask(&mut self, queue: &gpu::Queue, mask: &Mask) -> Result<CachedMask> {
        if let Some(&cached) = self.masks.get(&mask.id) {
            self.pages[cached.location.page].last_used = self.frame;
            return Ok(cached);
        }

        let width = u32::from(mask.width);
        let height = u32::from(mask.height);
        self.check_size(width, height)?;
        let pixels = mask.raster_pixels();
        if pixels.len() != (width * height) as usize {
            return Err(anyhow!("an Ink mask has invalid dimensions"));
        }
        let (location, [x, y]) = self.upload(queue, [width, height], pixels.as_ref())?;
        let cached = CachedMask {
            location,
            atlas_x: x + PADDING,
            atlas_y: y + PADDING,
            width,
            height,
        };
        self.masks.insert(mask.id, cached);
        Ok(cached)
    }

    #[cfg(feature = "perf")]
    pub fn take_perf(&mut self) -> (u64, u64) {
        (
            std::mem::take(&mut self.cache_misses),
            std::mem::take(&mut self.uploaded_bytes),
        )
    }
}
