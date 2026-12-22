//! Glyphs: shaping one grapheme with the math features, stretching it to a
//! variant or an assembly, and text and numbers. Ported from Typst's
//! `fragment/glyph.rs`, `shaping.rs` and `text.rs` (Apache-2.0, see
//! LICENSE-typst).

use codex::styling::{MathStyle, to_style};
use ttf_parser::math::GlyphAssembly;
use unicode_math_class::MathClass;

use super::{Ctx, Frame, FrameFragment, FrameItem, Point, Result, ShapedGlyph, run};
use crate::font::{Axis, DTLS, FLAC, FONT, SSTY};
use crate::ir::{GlyphItem, MathSize, Props, Stretch, Style, default_math_class};

const MAX_REPEATS: usize = 1024;

#[derive(Debug, Clone)]
pub struct GlyphFragment {
    pub glyphs: Vec<ShapedGlyph>,
    pub font_size: f64,
    pub width: f64,
    pub height: f64,
    baseline: Option<f64>,
    pub italics_correction: f64,
    pub accent_attach: (f64, f64),
    pub math_size: MathSize,
    pub class: MathClass,
    pub extended_shape: bool,
    /// Moves the glyphs down from where the baseline puts them.
    align: f64,
}

/// OpenType features applied to a glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Features {
    ssty: u16,
    dtls: bool,
    flac: bool,
}

impl Features {
    fn of(style: Style) -> Self {
        Self {
            ssty: match style.size {
                MathSize::Script => 1,
                MathSize::ScriptScript => 2,
                _ => 0,
            },
            dtls: style.dtls,
            flac: false,
        }
    }
}

impl GlyphFragment {
    /// A glyph for a character without stretching.
    pub fn synthetic(c: char, style: Style) -> Option<Self> {
        let class = default_math_class(c).unwrap_or(MathClass::Normal);
        Self::shape(&c.to_string(), style, Features::of(style), class)
    }

    fn shape(text: &str, style: Style, features: Features, class: MathClass) -> Option<Self> {
        let mut glyphs = vec![];
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if is_variation_selector(c) {
                continue;
            }
            let mut id = match chars.peek() {
                Some(&selector) if is_variation_selector(selector) => {
                    FONT.glyph_variant(c, selector).or_else(|| FONT.glyph(c))?
                }
                _ => FONT.glyph(c)?,
            };
            if features.dtls {
                id = FONT.substitute(id, DTLS, 1);
            }
            if features.flac && FONT.has_feature(FLAC) {
                id = FONT.substitute(id, FLAC, 1);
            }
            if features.ssty > 0 {
                id = FONT.substitute(id, SSTY, features.ssty);
            }
            glyphs.push(ShapedGlyph {
                id,
                x_advance: FONT.advance(id),
                x_offset: 0.0,
                y_advance: 0.0,
                y_offset: 0.0,
            });
        }
        if glyphs.is_empty() {
            return None;
        }
        let mut fragment = Self {
            glyphs,
            font_size: style.font_size(),
            width: 0.0,
            height: 0.0,
            baseline: None,
            italics_correction: 0.0,
            accent_attach: (0.0, 0.0),
            math_size: style.size,
            class,
            extended_shape: false,
            align: 0.0,
        };
        fragment.update_glyph();
        Some(fragment)
    }

    /// A glyph for `text`, stretched as `stretch` asks. Falls back to fewer
    /// features when the first glyph can't stretch but a plainer one can.
    fn new(text: &str, stretch: &Stretch, style: Style, features: Features, class: MathClass) -> Option<Self> {
        let mut glyph = Self::shape(text, style, features, class)?;
        let mut action = decide(&glyph, stretch);
        if matches!(action, Action::Fallback) {
            for (flac, ssty) in [(true, 2), (true, 1), (true, 0), (false, 2), (false, 1), (false, 0)] {
                if (flac && !features.flac) || ssty > features.ssty || (flac, ssty) == (features.flac, features.ssty) {
                    continue;
                }
                let Some(new) = Self::shape(text, style, Features { flac, ssty, ..features }, class) else {
                    continue;
                };
                match decide(&new, stretch) {
                    Action::Fallback => {}
                    other => {
                        glyph = new;
                        action = other;
                        break;
                    }
                }
            }
        }
        if let Action::Stretch {
            axis,
            target,
            short_fall,
        } = action
        {
            glyph.stretch(target, short_fall, axis);
            if axis == Axis::Y {
                glyph.center_on_axis();
            }
        }
        Some(glyph)
    }

    /// Measures the first glyph, as after shaping or picking a variant.
    fn update_glyph(&mut self) {
        let id = self.glyphs[0].id;
        let extended = FONT.is_extended_shape(id);
        let italics = FONT.italics_correction(id);
        let width = self.run_width();
        if !extended {
            self.glyphs[0].x_advance += italics;
        }
        let italics = italics * self.font_size;
        let (ascent, descent) = FONT.ascent_descent(id).unwrap_or((0.0, 0.0));
        let top_attach = FONT
            .top_accent_attachment(id)
            .map(|a| a * self.font_size)
            .unwrap_or((width + italics) / 2.0);
        let bottom_attach = (width - italics) / 2.0;
        self.baseline = Some(ascent * self.font_size);
        self.width = self.run_width();
        self.height = (ascent + descent) * self.font_size;
        self.italics_correction = italics;
        self.accent_attach = (top_attach, bottom_attach);
        self.extended_shape = extended;
    }

    fn run_width(&self) -> f64 {
        self.glyphs.iter().map(|g| g.x_advance).sum::<f64>() * self.font_size
    }

    pub fn ascent(&self) -> f64 {
        self.baseline.unwrap_or(self.height)
    }

    pub fn descent(&self) -> f64 {
        self.height - self.ascent()
    }

    pub fn into_frame(self) -> Frame {
        let mut frame = Frame::soft(self.width, self.height);
        frame.set_baseline(self.ascent());
        frame.push(
            Point::with_y(self.ascent() + self.align),
            FrameItem::Glyphs {
                size: self.font_size,
                glyphs: self.glyphs,
            },
        );
        frame
    }

    /// Moves the baseline so the glyph is centered on the math axis.
    pub fn center_on_axis(&mut self) {
        let axis = FONT.constants.axis_height * self.font_size;
        self.align += self.ascent();
        self.baseline = Some((self.height + axis * 2.0) / 2.0);
        self.align -= self.ascent();
    }

    fn stretch_advance(&self, axis: Axis) -> f64 {
        match axis {
            Axis::X if !self.extended_shape => self.width - self.italics_correction,
            Axis::X => self.width,
            Axis::Y => self.height,
        }
    }

    /// Grows the glyph to `target` along `axis`, by a variant or assembly.
    fn stretch(&mut self, target: f64, short_fall: f64, axis: Axis) {
        let advance = self.stretch_advance(axis);
        let short_target = target - short_fall;
        if short_target <= advance {
            return;
        }
        let id = self.glyphs[0].id;
        let Some(construction) = FONT.construction(id, axis) else {
            return;
        };

        let mut best_id = id;
        let mut best_advance = advance;
        for variant in construction.variants {
            best_id = variant.variant_glyph;
            best_advance = FONT.to_em(variant.advance_measurement) * self.font_size;
            if short_target <= best_advance {
                break;
            }
        }

        if short_target <= best_advance || construction.assembly.is_none() {
            self.glyphs = vec![ShapedGlyph {
                id: best_id,
                x_advance: FONT.advance(best_id),
                x_offset: 0.0,
                y_advance: 0.0,
                y_offset: 0.0,
            }];
            self.update_glyph();
            return;
        }

        let min_overlap = FONT.constants.min_connector_overlap * self.font_size;
        self.assemble(construction.assembly.unwrap(), min_overlap, target, axis);
    }

    fn assemble(&mut self, assembly: GlyphAssembly, min_overlap: f64, target: f64, axis: Axis) {
        let size = self.font_size;
        let em = |units: u16| FONT.to_em(units) * size;

        // How often to repeat the extenders, and how far to spread the parts
        // (0 = most overlap, 1 = least).
        let mut full;
        let mut ratio;
        let mut repeat = 0;
        loop {
            full = 0.0;
            ratio = 0.0;
            let mut growable = 0.0;
            let mut parts = parts(assembly, repeat).peekable();
            while let Some(part) = parts.next() {
                let mut advance = em(part.full_advance);
                if let Some(next) = parts.peek() {
                    let max_overlap = em(part.end_connector_length.min(next.start_connector_length));
                    advance -= max_overlap;
                    growable += (max_overlap - min_overlap).max(0.0);
                }
                full += advance;
            }
            if full < target && growable > 0.0 {
                ratio = ((target - full) / growable).min(1.0);
                full += ratio * growable;
            }
            if target <= full || repeat >= MAX_REPEATS {
                break;
            }
            repeat += 1;
        }

        let mut glyphs = vec![];
        let mut parts = parts(assembly, repeat).peekable();
        while let Some(part) = parts.next() {
            let mut advance = em(part.full_advance);
            if let Some(next) = parts.peek() {
                let max_overlap = em(part.end_connector_length.min(next.start_connector_length));
                advance -= max_overlap;
                advance += ratio * (max_overlap - min_overlap);
            }
            let advance = advance / size;
            glyphs.push(match axis {
                Axis::X => ShapedGlyph {
                    id: part.glyph_id,
                    x_advance: advance,
                    x_offset: 0.0,
                    y_advance: 0.0,
                    y_offset: 0.0,
                },
                // Parts sit on the baseline, so a part that reaches below it
                // moves up.
                Axis::Y => ShapedGlyph {
                    id: part.glyph_id,
                    x_advance: 0.0,
                    x_offset: 0.0,
                    y_advance: advance,
                    y_offset: FONT.ascent_descent(part.glyph_id).map_or(0.0, |(_, d)| d),
                },
            });
        }

        match axis {
            Axis::X => {
                self.width = full;
                let (ascent, descent) = glyphs
                    .iter()
                    .filter_map(|g| FONT.ascent_descent(g.id))
                    .fold((0.0f64, 0.0f64), |(ma, md), (a, d)| (ma.max(a), md.max(d)));
                self.baseline = Some(ascent * size);
                self.height = (ascent + descent) * size;
            }
            Axis::Y => {
                self.baseline = None;
                self.height = full;
                self.width = glyphs.iter().map(|g| FONT.advance(g.id)).fold(0.0, f64::max) * size;
            }
        }
        self.glyphs = glyphs;
        self.italics_correction = FONT.to_em(assembly.italics_correction.value) * size;
        if axis == Axis::X {
            self.accent_attach = (full / 2.0, full / 2.0);
        }
        self.extended_shape = true;
    }
}

fn is_variation_selector(c: char) -> bool {
    matches!(c, '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

fn parts(assembly: GlyphAssembly<'_>, repeat: usize) -> impl Iterator<Item = ttf_parser::math::GlyphPart> + '_ {
    assembly.parts.into_iter().flat_map(move |part| {
        let count = if part.part_flags.extender() { repeat } else { 1 };
        std::iter::repeat_n(part, count)
    })
}

#[derive(Clone, Copy)]
enum Action {
    Keep,
    Stretch { axis: Axis, target: f64, short_fall: f64 },
    Fallback,
}

fn decide(glyph: &GlyphFragment, stretch: &Stretch) -> Action {
    enum Status {
        Sufficient,
        Stretchable { target: f64, short_fall: f64 },
        Fallback,
    }

    let id = glyph.glyphs[0].id;
    let assess = |axis| {
        let Some((target, short_fall)) = resolve_stretch(glyph, stretch, axis) else {
            return Status::Sufficient;
        };
        if FONT.construction(id, axis).is_some() {
            return Status::Stretchable { target, short_fall };
        }
        // Combining marks have no advance; their ink may still be wide enough.
        let mut advance = glyph.stretch_advance(axis);
        if let Some((w, h)) = FONT.extents(id) {
            advance = advance.max(
                match axis {
                    Axis::X => w,
                    Axis::Y => h,
                } * glyph.font_size,
            );
        }
        if target - short_fall <= advance {
            Status::Sufficient
        } else {
            Status::Fallback
        }
    };

    match (assess(Axis::X), assess(Axis::Y)) {
        (Status::Stretchable { target, short_fall }, _) => Action::Stretch {
            axis: Axis::X,
            target,
            short_fall,
        },
        (_, Status::Stretchable { target, short_fall }) => Action::Stretch {
            axis: Axis::Y,
            target,
            short_fall,
        },
        (Status::Sufficient, Status::Sufficient) => Action::Keep,
        _ => Action::Fallback,
    }
}

fn resolve_stretch(glyph: &GlyphFragment, stretch: &Stretch, axis: Axis) -> Option<(f64, f64)> {
    let info = stretch.get(axis)?;
    let relative_to = info.relative_to.unwrap_or_else(|| {
        if axis == Axis::Y && glyph.class == MathClass::Large && glyph.math_size == MathSize::Display {
            FONT.constants.display_operator_min_height * glyph.font_size
        } else {
            match axis {
                Axis::X => glyph.width,
                Axis::Y => glyph.height,
            }
        }
    });
    let target = info.target.of(relative_to);
    let short_fall = info.short_fall * info.font_size.unwrap_or(glyph.font_size);
    Some((target, short_fall))
}

/// The upright letter a dotless one is drawn from with `dtls`.
fn try_dotless(c: char) -> Option<char> {
    match c {
        'ı' | '𝚤' => Some('i'),
        'ȷ' | '𝚥' => Some('j'),
        _ => None,
    }
}

pub fn layout_glyph(item: &GlyphItem, ctx: &mut Ctx, style: Style, props: &Props) -> Result<()> {
    let mut features = Features::of(style);
    features.flac = item.flac.get();
    let text: String = if item.text.chars().any(|c| try_dotless(c).is_some()) && FONT.has_feature(DTLS) {
        features.dtls = true;
        item.text
            .chars()
            .flat_map(|c| {
                let c = try_dotless(c).unwrap_or(c);
                to_style(c, MathStyle::select(c, style.variant, style.bold, style.italic))
            })
            .collect()
    } else {
        item.text.clone()
    };

    let mut glyph = GlyphFragment::new(&text, &item.stretch.get(), style, features, item.class)
        .ok_or_else(|| format!("no glyph for `{}`", item.text))?;
    if glyph.class == MathClass::Large {
        glyph.center_on_axis();
    }
    glyph.class = props.class();
    ctx.push(glyph);
    Ok(())
}

/// Upright text: its glyphs in a row, measured by their ink.
pub fn layout_text(text: &str, ctx: &mut Ctx, style: Style, props: &Props) -> Result<()> {
    let size = style.font_size();
    let features = Features::of(style);
    let mut glyphs = vec![];
    let (mut ascent, mut descent) = (0.0f64, 0.0f64);
    for c in text.chars().filter(|&c| !is_variation_selector(c)) {
        let glyph = GlyphFragment::shape(&c.to_string(), style, features, MathClass::Normal)
            .ok_or_else(|| format!("no glyph for `{c}`"))?;
        for g in &glyph.glyphs {
            if let Some((a, d)) = FONT.ascent_descent(g.id) {
                ascent = ascent.max(a);
                descent = descent.max(d);
            }
            // Text keeps its letters' own advances, without italic correction.
            glyphs.push(ShapedGlyph {
                x_advance: FONT.advance(g.id),
                ..*g
            });
        }
    }
    for i in 1..glyphs.len() {
        glyphs[i - 1].x_advance += FONT.kern(glyphs[i - 1].id, glyphs[i].id);
    }
    let width = glyphs.iter().map(|g| g.x_advance).sum::<f64>() * size;
    let mut frame = Frame::soft(width, (ascent + descent) * size);
    frame.set_baseline(ascent * size);
    frame.push(Point::with_y(ascent * size), FrameItem::Glyphs { size, glyphs });
    ctx.push(FrameFragment::new(props, style, frame).with_text_like(true));
    Ok(())
}

pub fn layout_number(text: &str, ctx: &mut Ctx, style: Style, props: &Props) -> Result<()> {
    let mut fragments = vec![];
    for c in text.chars() {
        let glyph = GlyphFragment::synthetic(c, style).ok_or_else(|| format!("no glyph for `{c}`"))?;
        fragments.push(glyph.into());
    }
    let frame = run::into_frame(fragments);
    ctx.push(FrameFragment::new(props, style, frame).with_text_like(true));
    Ok(())
}
