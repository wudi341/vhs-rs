use std::collections::HashMap;

use anyhow::{Context, Result, ensure};
use fontdb::{Database, ID, Style, Weight};
use swash::scale::{Render, ScaleContext, Source, StrikeWith, image::Image};
use swash::shape::ShapeContext;
use swash::text::Codepoint;
use swash::zeno::{Format, Transform};
use swash::{CacheKey, FontRef};

use crate::{config::Settings, layout::CellSize};

#[derive(Clone, Copy)]
struct Face {
    id: ID,
    key: CacheKey,
    bold: bool,
    italic: bool,
    emoji: bool,
}

impl Face {
    fn with<T>(&self, db: &Database, f: impl FnOnce(FontRef<'_>) -> Option<T>) -> Option<T> {
        db.with_face_data(self.id, |data, index| {
            let mut font = FontRef::from_index(data, index as usize)?;
            // fontdb can map the same face at a different address on each call.
            font.key = self.key;
            f(font)
        })?
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct GlyphKey {
    ch: char,
    marks: Box<[char]>,
    bold: bool,
    italic: bool,
    wide: bool,
}

pub struct Glyph {
    pub image: Image,
    pub x: i32,
    pub y: i32,
}

pub struct Fonts {
    db: Database,
    faces: [Vec<Face>; 4],
    size: f32,
    scale: ScaleContext,
    shape: ShapeContext,
    cache: HashMap<GlyphKey, Vec<Glyph>>,
    cache_bytes: usize,
}

impl Fonts {
    pub fn new(s: &Settings) -> Result<(Self, CellSize)> {
        let mut db = Database::new();
        db.load_system_fonts();
        Self::from_database(s, db)
    }

    fn from_database(s: &Settings, mut db: Database) -> Result<(Self, CellSize)> {
        if !db.faces().any(|f| {
            f.families
                .iter()
                .any(|(name, _)| name == "DejaVu Sans Mono")
        }) {
            db.load_font_data(include_bytes!("../../assets/DejaVuSansMono.ttf").to_vec());
        }
        let normalize = |name: &str| {
            name.trim_matches([' ', '\'', '"'])
                .to_lowercase()
                .replace([' ', '-'], "")
        };
        let requested: Vec<_> = s.font_family.split(',').map(normalize).collect();
        let mut ranked = Vec::new();
        for info in db.faces() {
            let names: Vec<_> = info
                .families
                .iter()
                .map(|(name, _)| normalize(name))
                .collect();
            let matches = |name: &String| {
                names.contains(name)
                    || (info.monospaced && matches!(name.as_str(), "monospace" | "uimonospace"))
            };
            let emoji = names.iter().any(|n| n.contains("emoji"));
            let rank = requested.iter().position(matches).unwrap_or_else(|| {
                requested.len()
                    + match names.first().map(String::as_str) {
                        Some("dejavusansmono") => 0,
                        Some("symbolsnerdfontmono" | "symbolsnerdfont" | "applesymbols") => 1,
                        Some("notosanscjksc" | "pingfangsc" | "microsoftyahei") => 2,
                        Some("dejavusans" | "notosans" | "segoeui") => 3,
                        _ if emoji => 4,
                        _ => 5,
                    }
            });
            let face = Face {
                id: info.id,
                key: CacheKey::new(),
                italic: info.style != Style::Normal,
                bold: info.weight >= Weight::SEMIBOLD,
                emoji,
            };
            ranked.push((face, rank, info.weight.0));
        }
        let faces = std::array::from_fn(|style| {
            let weight = if style & 1 == 0 { 400 } else { 700 };
            let mut order = ranked.clone();
            order.sort_by_key(|(face, rank, w)| {
                (*rank, face.italic != (style & 2 != 0), w.abs_diff(weight))
            });
            order
                .into_iter()
                .map(|(face, _, _)| face)
                .collect::<Vec<_>>()
        });
        let cell = faces[0]
            .iter()
            .find_map(|face| face.with(&db, |font| measure(font, s)))
            .context("could not measure a monospaced font")?;
        ensure!(
            (1..=65535).contains(&cell.w) && (1..=65535).contains(&cell.h),
            "invalid font metrics"
        );
        Ok((
            Self {
                db,
                faces,
                size: s.font_size as f32,
                scale: ScaleContext::new(),
                shape: ShapeContext::new(),
                cache: HashMap::new(),
                cache_bytes: 0,
            },
            cell,
        ))
    }

    pub fn glyphs(
        &mut self,
        ch: char,
        marks: &[char],
        bold: bool,
        italic: bool,
        wide: bool,
        cell: CellSize,
    ) -> &[Glyph] {
        let key = GlyphKey {
            ch,
            marks: marks.into(),
            bold,
            italic,
            wide,
        };
        if self.cache_bytes > 32 * 1024 * 1024 || self.cache.len() >= 32_768 {
            self.cache.clear();
            self.cache_bytes = 0;
        }
        if !self.cache.contains_key(&key) {
            let glyphs = self.rasterize(&key, cell);
            self.cache_bytes += glyphs.iter().map(|g| g.image.data.len()).sum::<usize>();
            self.cache.insert(key.clone(), glyphs);
        }
        &self.cache[&key]
    }

    fn rasterize(&mut self, key: &GlyphKey, cell: CellSize) -> Vec<Glyph> {
        if let Some(image) = super::symbols::vector_glyph(key.ch, cell.w, cell.h, self.size) {
            return vec![Glyph { image, x: 0, y: 0 }];
        }
        let style = usize::from(key.bold) + 2 * usize::from(key.italic);
        let prefer_color = (key.wide && key.ch.is_emoji() || key.marks.contains(&'\u{fe0f}'))
            && !key.marks.contains(&'\u{fe0e}');
        let faces = &self.faces[style];
        let candidates = faces
            .iter()
            .filter(|f| prefer_color && f.emoji)
            .chain(faces);
        let mut text = key.ch.to_string();
        text.extend(key.marks.iter());
        for face in candidates {
            let rendered = face.with(&self.db, |font| {
                let base = font.charmap().map(key.ch);
                if base == 0 {
                    return None;
                }
                let width = cell.w as f32 * if key.wide { 2. } else { 1. };
                let size = if face.emoji {
                    let height = (cell.h as f32).min(self.size * 1.1);
                    emoji_size(&mut self.scale, font, base, width, height)
                        .unwrap_or(height.min(width))
                } else {
                    self.size
                };
                let mut shaper = self
                    .shape
                    .builder(font)
                    .size(size)
                    .script(key.ch.script())
                    .build();
                shaper.add_str(&text);
                let mut scaler = self.scale.builder(font).size(size).hint(false).build();
                let mut render = Render::new(&[
                    Source::ColorOutline(0),
                    Source::ColorBitmap(StrikeWith::BestFit),
                    Source::Outline,
                ]);
                render.format(Format::Alpha);
                if key.bold && !face.bold {
                    render.embolden(size * 0.025);
                }
                if key.italic && !face.italic {
                    render.transform(Some(Transform::new(1., 0., 0.2, 1., 0., 0.)));
                }
                let mut glyphs = Vec::new();
                let mut pen: f32 = 0.;
                shaper.shape_with(|cluster| {
                    for glyph in cluster.glyphs {
                        if let Some(mut image) = render.render(&mut scaler, glyph.id) {
                            if image.content == swash::scale::image::Content::Mask {
                                for opacity in &mut image.data {
                                    *opacity = (f32::from(*opacity) * 255.).sqrt().round() as u8;
                                }
                            }
                            let x = (pen + glyph.x).round() as i32 + image.placement.left;
                            let y = cell.baseline - glyph.y.round() as i32 - image.placement.top;
                            glyphs.push(Glyph { image, x, y });
                        }
                        pen += glyph.advance;
                    }
                });
                for glyph in &mut glyphs {
                    if face.emoji {
                        glyph.x = (width as i32 - glyph.image.placement.width as i32) / 2;
                        glyph.y = (cell.h as i32 - glyph.image.placement.height as i32) / 2;
                    } else {
                        // The extra column reserves space for a wide glyph.
                        // Ordinary outlines retain their left side bearing.
                        glyph.x += cell.left;
                    }
                }
                (!glyphs.is_empty()).then_some(glyphs)
            });
            if let Some(glyphs) = rendered {
                return glyphs;
            }
        }
        Vec::new()
    }
}

/// A bitmap's native pixel dimensions can exceed its pixels-per-em value.
/// Fit the full image in the occupied cells, retaining its aspect ratio. This
/// probe happens only on a cache miss, never once per displayed frame.
fn emoji_size(
    scale: &mut ScaleContext,
    font: FontRef<'_>,
    base: u16,
    width: f32,
    height: f32,
) -> Option<f32> {
    let strike = font
        .color_strikes()
        .find_by_nearest_ppem(height.ceil() as u16, base)?;
    let ppem = f32::from(strike.ppem());
    let bitmap = scale
        .builder(font)
        .size(ppem)
        .build()
        .scale_color_bitmap(base, StrikeWith::ExactSize)?;
    let w = bitmap.placement.width.max(1) as f32;
    let h = bitmap.placement.height.max(1) as f32;
    let fit = (width / w).min(height / h);
    // Swash truncates scaled dimensions. Choose the lower bound that
    // includes both rounded dimensions.
    let scale = ((w * fit).round() / w).max((h * fit).round() / h);
    Some(ppem * scale)
}

fn measure(font: FontRef<'_>, s: &Settings) -> Option<CellSize> {
    let gid = font.charmap().map('W');
    if gid == 0 {
        return None;
    }
    let metrics = font.metrics(&[]).scale(s.font_size as f32);
    let upm = u64::from(metrics.units_per_em);
    if upm == 0 {
        return None;
    }
    // Preserve the fixed-point rounding of the original FreeType advance.
    let scale = ((u64::from(s.font_size) << 22) + upm / 2) / upm;
    let units = font.glyph_metrics(&[]).advance_width(gid) as u64;
    let advance = ((units * scale + 32) / 64) >> 16;
    let spacing = s.letter_spacing.round();
    let w = (advance as f64 + spacing).max(1.) as u32;
    let ascent = metrics.ascent.round() as i32;
    let x_height = if metrics.x_height > 0. {
        metrics.x_height.round() as i32
    } else {
        ascent * 2 / 3
    };
    let font_height = ascent + metrics.descent.round() as i32;
    let h = (f64::from(font_height) * s.line_height).floor().max(1.) as u32;
    let top = ((f64::from(h) - f64::from(font_height)) / 2.).round() as i32;
    Some(CellSize {
        w,
        h,
        baseline: top.saturating_add(ascent),
        strike_y: top.saturating_add(ascent) - x_height / 2,
        top,
        left: (spacing / 2.).max(0.) as i32,
        stroke: (s.font_size as f32 / 15.).round().max(1.) as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bundled_font_works_without_a_system_font_database() {
        let settings = Settings {
            font_family: "Unavailable".into(),
            font_size: 20,
            ..Settings::default()
        };
        let (mut fonts, cell) = Fonts::from_database(&settings, Database::new()).unwrap();
        assert_eq!((cell.w, cell.h), (13, 24));
        for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
            let glyphs = fonts.glyphs('W', &[], bold, italic, false, cell);
            assert!(glyphs.iter().any(|g| g.image.data.iter().any(|&v| v != 0)));
        }
    }
}
