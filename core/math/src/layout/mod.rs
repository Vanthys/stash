//! Math layout, ported from Typst's `typst-layout/src/math` (Apache-2.0, see
//! LICENSE-typst). Lengths are in em of the text size.

mod attach;
mod glyph;
mod parts;
mod run;

use ttf_parser::GlyphId;

use crate::font::{Corner, FONT};
use crate::ir::{Component, Item, Kind, MathSize, Props, Style};

pub use self::glyph::GlyphFragment;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn with_x(x: f64) -> Self {
        Self { x, y: 0.0 }
    }

    pub fn with_y(y: f64) -> Self {
        Self { x: 0.0, y }
    }
}

impl std::ops::Add for Point {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self::new(self.x + other.x, self.y + other.y)
    }
}

/// A box with a baseline, holding positioned items, y down.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    pub width: f64,
    pub height: f64,
    baseline: Option<f64>,
    pub items: Vec<(Point, FrameItem)>,
}

#[derive(Debug, Clone)]
pub enum FrameItem {
    Frame(Frame),
    /// Glyphs at a size, placed from the point on their baseline.
    Glyphs {
        size: f64,
        glyphs: Vec<ShapedGlyph>,
    },
    /// A filled rectangle from the point.
    Rect {
        width: f64,
        height: f64,
    },
    /// A stroked line from the point to the point plus `delta`.
    Line {
        delta: Point,
        thickness: f64,
    },
}

/// A glyph in a run, its advances and offsets in em of the run's size and,
/// as in fonts, y up.
#[derive(Debug, Clone, Copy)]
pub struct ShapedGlyph {
    pub id: GlyphId,
    pub x_advance: f64,
    pub x_offset: f64,
    pub y_advance: f64,
    pub y_offset: f64,
}

impl Frame {
    pub fn soft(width: f64, height: f64) -> Self {
        Self {
            width,
            height,
            baseline: None,
            items: vec![],
        }
    }

    pub fn has_baseline(&self) -> bool {
        self.baseline.is_some()
    }

    pub fn baseline(&self) -> f64 {
        self.baseline.unwrap_or(self.height)
    }

    pub fn set_baseline(&mut self, baseline: f64) {
        self.baseline = Some(baseline);
    }

    pub fn ascent(&self) -> f64 {
        self.baseline()
    }

    pub fn descent(&self) -> f64 {
        self.height - self.ascent()
    }

    pub fn push(&mut self, pos: Point, item: FrameItem) {
        self.items.push((pos, item));
    }

    pub fn push_frame(&mut self, pos: Point, frame: Frame) {
        if !frame.items.is_empty() {
            self.items.push((pos, FrameItem::Frame(frame)));
        }
    }
}

#[derive(Debug, Clone)]
pub enum Fragment {
    Glyph(GlyphFragment),
    Frame(FrameFragment),
    Space(f64),
}

impl Fragment {
    pub fn width(&self) -> f64 {
        match self {
            Self::Glyph(glyph) => glyph.width,
            Self::Frame(fragment) => fragment.frame.width,
            Self::Space(amount) => *amount,
        }
    }

    pub fn height(&self) -> f64 {
        match self {
            Self::Glyph(glyph) => glyph.height,
            Self::Frame(fragment) => fragment.frame.height,
            Self::Space(_) => 0.0,
        }
    }

    pub fn ascent(&self) -> f64 {
        match self {
            Self::Glyph(glyph) => glyph.ascent(),
            Self::Frame(fragment) => fragment.frame.ascent(),
            Self::Space(_) => 0.0,
        }
    }

    pub fn descent(&self) -> f64 {
        match self {
            Self::Glyph(glyph) => glyph.descent(),
            Self::Frame(fragment) => fragment.frame.descent(),
            Self::Space(_) => 0.0,
        }
    }

    pub fn base_ascent(&self) -> f64 {
        match self {
            Self::Frame(fragment) => fragment.base_ascent,
            _ => self.ascent(),
        }
    }

    pub fn base_descent(&self) -> f64 {
        match self {
            Self::Frame(fragment) => fragment.base_descent,
            _ => self.descent(),
        }
    }

    pub fn math_size(&self) -> Option<MathSize> {
        match self {
            Self::Glyph(glyph) => Some(glyph.math_size),
            Self::Frame(fragment) => Some(fragment.math_size),
            Self::Space(_) => None,
        }
    }

    /// The font size the fragment was laid out at.
    pub fn font_size(&self) -> Option<f64> {
        match self {
            Self::Glyph(glyph) => Some(glyph.font_size),
            Self::Frame(fragment) => Some(fragment.font_size),
            Self::Space(_) => None,
        }
    }

    pub fn is_text_like(&self) -> bool {
        match self {
            Self::Glyph(glyph) => !glyph.extended_shape,
            Self::Frame(fragment) => fragment.text_like,
            Self::Space(_) => false,
        }
    }

    pub fn italics_correction(&self) -> f64 {
        match self {
            Self::Glyph(glyph) => glyph.italics_correction,
            Self::Frame(fragment) => fragment.italics_correction,
            Self::Space(_) => 0.0,
        }
    }

    pub fn accent_attach(&self) -> (f64, f64) {
        match self {
            Self::Glyph(glyph) => glyph.accent_attach,
            Self::Frame(fragment) => fragment.accent_attach,
            Self::Space(_) => (self.width() / 2.0, self.width() / 2.0),
        }
    }

    pub fn into_frame(self) -> Frame {
        match self {
            Self::Glyph(glyph) => glyph.into_frame(),
            Self::Frame(fragment) => fragment.frame,
            Self::Space(width) => Frame::soft(width, 0.0),
        }
    }

    /// The math kern at a corner. A glyph assembly kerns with its end part
    /// at that corner.
    pub fn kern_at_height(&self, corner: Corner, height: f64) -> f64 {
        let Self::Glyph(glyph) = self else { return 0.0 };
        let vertical = glyph.glyphs.iter().all(|g| g.y_advance != 0.0);
        let index = match (vertical, corner) {
            (true, Corner::TopLeft | Corner::TopRight) => glyph.glyphs.len() - 1,
            (false, Corner::TopRight | Corner::BottomRight) => glyph.glyphs.len() - 1,
            _ => 0,
        };
        FONT.kern_at_height(glyph.glyphs[index].id, corner, height / glyph.font_size) * glyph.font_size
    }
}

impl From<GlyphFragment> for Fragment {
    fn from(glyph: GlyphFragment) -> Self {
        Self::Glyph(glyph)
    }
}

impl From<FrameFragment> for Fragment {
    fn from(fragment: FrameFragment) -> Self {
        Self::Frame(fragment)
    }
}

#[derive(Debug, Clone)]
pub struct FrameFragment {
    pub frame: Frame,
    pub font_size: f64,
    pub math_size: MathSize,
    pub base_ascent: f64,
    pub base_descent: f64,
    pub italics_correction: f64,
    pub accent_attach: (f64, f64),
    pub text_like: bool,
}

impl FrameFragment {
    pub fn new(_props: &Props, style: Style, frame: Frame) -> Self {
        let attach = frame.width / 2.0;
        Self {
            font_size: style.font_size(),
            math_size: style.size,
            base_ascent: frame.ascent(),
            base_descent: frame.descent(),
            italics_correction: 0.0,
            accent_attach: (attach, attach),
            text_like: false,
            frame,
        }
    }

    pub fn with_base_ascent(self, base_ascent: f64) -> Self {
        Self { base_ascent, ..self }
    }

    pub fn with_base_descent(self, base_descent: f64) -> Self {
        Self { base_descent, ..self }
    }

    pub fn with_italics_correction(self, italics_correction: f64) -> Self {
        Self {
            italics_correction,
            ..self
        }
    }

    pub fn with_accent_attach(self, accent_attach: (f64, f64)) -> Self {
        Self { accent_attach, ..self }
    }

    pub fn with_text_like(self, text_like: bool) -> Self {
        Self { text_like, ..self }
    }
}

pub type Run = Vec<Fragment>;

/// Lays out an item: the run of fragments it makes, and the run's frame.
pub struct Ctx {
    fragments: Run,
}

pub type Result<T> = std::result::Result<T, String>;

impl Ctx {
    pub fn new() -> Self {
        Self { fragments: vec![] }
    }

    fn push(&mut self, fragment: impl Into<Fragment>) {
        self.fragments.push(fragment.into());
    }

    fn extend(&mut self, fragments: impl IntoIterator<Item = Fragment>) {
        self.fragments.extend(fragments);
    }

    pub fn layout_into_fragments(&mut self, item: &Item, style: Style) -> Result<Run> {
        let start = self.fragments.len();
        self.layout_into_self(item, style)?;
        Ok(self.fragments.drain(start..).collect())
    }

    pub fn layout_into_fragment(&mut self, item: &Item, style: Style) -> Result<Fragment> {
        let fragments = self.layout_into_fragments(item, style)?;
        if fragments.len() == 1 {
            return Ok(fragments.into_iter().next().unwrap());
        }
        let text_like = fragments
            .iter()
            .filter(|f| f.math_size().is_some())
            .all(Fragment::is_text_like);
        let style = item.style().unwrap_or(style);
        let frame = run::into_frame(fragments);
        Ok(FrameFragment::new(&Props::new(None), style, frame)
            .with_text_like(text_like)
            .into())
    }

    fn layout_into_self(&mut self, item: &Item, style: Style) -> Result<()> {
        for item in item.as_slice() {
            self.layout_realized(item, style)?;
        }
        Ok(())
    }

    fn layout_realized(&mut self, item: &Item, _style: Style) -> Result<()> {
        let comp = match item {
            Item::Component(comp) => comp,
            Item::Spacing(amount, _) | Item::Space(amount) => {
                self.push(Fragment::Space(*amount));
                return Ok(());
            }
        };
        let Component { kind, props, style } = comp;
        let style = *style;

        if let Some(lspace) = props.lspace
            && !props.align_form_infix
            && lspace != 0.0
        {
            self.push(Fragment::Space(lspace * style.font_size()));
        }

        match kind {
            Kind::Glyph(glyph) => glyph::layout_glyph(glyph, self, style, props)?,
            Kind::Text(text) => glyph::layout_text(text, self, style, props)?,
            Kind::Number(text) => glyph::layout_number(text, self, style, props)?,
            Kind::Cancel { base, cross, inverted } => {
                parts::layout_cancel(base, *cross, *inverted, self, style, props)?
            }
            Kind::Boxed(base) => parts::layout_boxed(base, self, style, props)?,
            Kind::Phantom { base, width, height } => parts::layout_phantom(base, *width, *height, self, style, props)?,
            Kind::Radical { radicand, index, sqrt } => {
                parts::layout_radical(radicand, index.as_deref(), sqrt, self, style, props)?
            }
            Kind::Line { base, position } => parts::layout_line(base, *position, self, style, props)?,
            Kind::Accent {
                base,
                accent,
                position,
                exact_frame_width,
            } => parts::layout_accent(base, accent, *position, *exact_frame_width, self, style, props)?,
            Kind::Scripts(scripts) => attach::layout_scripts(scripts, self, style, props)?,
            Kind::Primes(count) => attach::layout_primes(*count, self, style, props),
            Kind::Table {
                cells,
                gap,
                augment,
                align,
                alternator,
            } => run::layout_table(cells, *gap, augment.as_ref(), *align, *alternator, self, style, props)?,
            Kind::Fraction {
                numerator,
                denominator,
                line,
            } => parts::layout_fraction(numerator, denominator, *line, self, style, props)?,
            Kind::Fenced {
                open,
                close,
                body,
                balanced,
            } => parts::layout_fenced(open.as_deref(), close.as_deref(), body, *balanced, self, style)?,
            Kind::Multiline { rows, centered } => {
                let mut frame = run::layout_multiline(rows, self, style)?.build(false);
                if *centered {
                    frame.set_baseline(frame.height / 2.0 + FONT.constants.axis_height * style.font_size());
                }
                self.push(FrameFragment::new(props, style, frame));
            }
            Kind::Group(_) => {
                let fragment = self.layout_into_fragment(item, style)?;
                let italics = fragment.italics_correction();
                let accent_attach = fragment.accent_attach();
                self.push(
                    FrameFragment::new(props, style, fragment.into_frame())
                        .with_italics_correction(italics)
                        .with_accent_attach(accent_attach),
                );
            }
        }

        if let Some(rspace) = props.rspace
            && rspace != 0.0
        {
            self.push(Fragment::Space(rspace * style.font_size()));
        }
        Ok(())
    }
}

/// Lays out a whole formula into a frame with its baseline.
pub fn layout(item: &Item, display: bool) -> Result<Frame> {
    let style = Style::new(display);
    let mut ctx = Ctx::new();
    if let Item::Component(Component {
        kind: Kind::Multiline { rows, .. },
        style,
        ..
    }) = item
    {
        let builder = run::layout_multiline(rows, &mut ctx, *style)?;
        return Ok(builder.build(true));
    }
    let fragments = ctx.layout_into_fragments(item, style)?;
    Ok(run::into_frame(fragments))
}
