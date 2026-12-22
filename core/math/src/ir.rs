//! The math IR, ported from Typst's (`typst-library/src/math/ir`, Apache-2.0,
//! see LICENSE-typst). Styles are a small value carried by each item instead
//! of Typst's style chains, and there is one font.

use std::cell::Cell;

use codex::styling::MathVariant;
use unicode_math_class::MathClass;

use crate::font::{Axis, FONT};

/// Thin, medium and thick space, a quad and two, in em.
pub const THIN: f64 = 1.0 / 6.0;
pub const MEDIUM: f64 = 2.0 / 9.0;
pub const THICK: f64 = 5.0 / 18.0;
pub const QUAD: f64 = 1.0;
pub const WIDE: f64 = 2.0;

pub const FRAC_PADDING: f64 = 0.1;
pub const DELIM_SHORT_FALL: f64 = 0.1;
pub const ACCENT_SHORT_FALL: f64 = 0.5;
pub const ROW_GAP: f64 = 0.2;
pub const COLUMN_GAP: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MathSize {
    ScriptScript,
    Script,
    Text,
    Display,
}

/// What Typst keeps in a style chain for math.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub size: MathSize,
    pub cramped: bool,
    pub variant: Option<MathVariant>,
    pub bold: bool,
    pub italic: Option<bool>,
    /// Use dotless glyphs, under a top accent.
    pub dtls: bool,
}

impl Style {
    pub fn new(display: bool) -> Self {
        Self {
            size: if display { MathSize::Display } else { MathSize::Text },
            cramped: false,
            variant: None,
            bold: false,
            italic: None,
            dtls: false,
        }
    }

    /// The font size relative to the text size.
    pub fn font_size(&self) -> f64 {
        let c = &FONT.constants;
        match self.size {
            MathSize::Display | MathSize::Text => 1.0,
            MathSize::Script => c.script_scale,
            MathSize::ScriptScript => c.script_script_scale,
        }
    }

    pub fn cramped(self) -> Self {
        Self { cramped: true, ..self }
    }

    pub fn with_size(self, size: MathSize) -> Self {
        Self { size, ..self }
    }

    pub fn superscript(self) -> Self {
        self.with_size(match self.size {
            MathSize::Display | MathSize::Text => MathSize::Script,
            MathSize::Script | MathSize::ScriptScript => MathSize::ScriptScript,
        })
    }

    pub fn subscript(self) -> Self {
        self.superscript().cramped()
    }

    pub fn numerator(self) -> Self {
        self.with_size(match self.size {
            MathSize::Display => MathSize::Text,
            MathSize::Text => MathSize::Script,
            MathSize::Script | MathSize::ScriptScript => MathSize::ScriptScript,
        })
    }

    pub fn denominator(self) -> Self {
        self.numerator().cramped()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limits {
    Never,
    Display,
    Always,
}

impl Limits {
    pub fn for_char(c: char, class: Option<MathClass>) -> Self {
        match class {
            Some(MathClass::Large) if is_integral(c) => Self::Never,
            Some(MathClass::Large) => Self::Display,
            Some(MathClass::Relation) => Self::Always,
            _ => Self::Never,
        }
    }

    pub fn for_class(class: MathClass) -> Self {
        match class {
            MathClass::Large => Self::Display,
            MathClass::Relation => Self::Always,
            _ => Self::Never,
        }
    }

    pub fn active(self, style: Style) -> bool {
        match self {
            Self::Always => true,
            Self::Display => style.size == MathSize::Display,
            Self::Never => false,
        }
    }
}

fn is_integral(c: char) -> bool {
    ('∫'..='∳').contains(&c) || ('⨋'..='⨜').contains(&c)
}

/// The math class Typst gives a character.
pub fn default_math_class(c: char) -> Option<MathClass> {
    match c {
        ':' => Some(MathClass::Relation),
        '⋯' | '⋱' | '⋰' | '⋮' => Some(MathClass::Normal),
        '.' | '/' => Some(MathClass::Normal),
        '\u{22A5}' => Some(MathClass::Normal),
        '⅋' => Some(MathClass::Binary),
        '⎰' | '⟅' => Some(MathClass::Opening),
        '⎱' | '⟆' => Some(MathClass::Closing),
        '⟇' => Some(MathClass::Binary),
        '،' => Some(MathClass::Punctuation),
        c => unicode_math_class::class(c),
    }
}

/// A length relative to a reference size, plus an absolute part, in em.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rel {
    pub ratio: f64,
    pub abs: f64,
}

impl Rel {
    pub const ONE: Self = Self { ratio: 1.0, abs: 0.0 };

    pub fn of(self, whole: f64) -> f64 {
        self.ratio * whole + self.abs
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StretchInfo {
    pub target: Rel,
    pub short_fall: f64,
    /// Whether this stretch was asked for, not only that of a large operator
    /// in display style.
    pub explicit: bool,
    pub relative_to: Option<f64>,
    pub font_size: Option<f64>,
}

impl StretchInfo {
    pub fn new(target: Rel, short_fall: f64) -> Self {
        Self {
            target,
            short_fall,
            explicit: false,
            relative_to: None,
            font_size: None,
        }
    }
}

impl Default for StretchInfo {
    fn default() -> Self {
        Self::new(Rel::ONE, 0.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stretch {
    pub x: Option<StretchInfo>,
    pub y: Option<StretchInfo>,
}

impl Stretch {
    pub fn with(mut self, axis: Axis, info: StretchInfo) -> Self {
        *self.get_mut(axis) = Some(info);
        self
    }

    pub fn get(&self, axis: Axis) -> Option<StretchInfo> {
        match axis {
            Axis::X => self.x,
            Axis::Y => self.y,
        }
    }

    fn get_mut(&mut self, axis: Axis) -> &mut Option<StretchInfo> {
        match axis {
            Axis::X => &mut self.x,
            Axis::Y => &mut self.y,
        }
    }

    pub fn is_explicit(&self, axis: Axis) -> bool {
        self.get(axis).is_some_and(|info| info.explicit)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    Above,
    Below,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
}

/// How cells in a row of aligned columns are aligned, alternating.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alternator {
    None,
    Left,
    Right,
}

impl Iterator for Alternator {
    type Item = Self;

    fn next(&mut self) -> Option<Self> {
        let current = *self;
        if let Some(next) = match current {
            Self::None => None,
            Self::Left => Some(Self::Right),
            Self::Right => Some(Self::Left),
        } {
            *self = next;
        }
        Some(current)
    }
}

/// Lines drawn between a matrix's rows and columns, counted from zero
/// before the first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Augment {
    pub hlines: Vec<usize>,
    pub vlines: Vec<usize>,
}

#[derive(Debug)]
pub enum Item {
    Component(Component),
    /// Explicit spacing, in em of the formula's size as resolved where it
    /// was written; weak spacing collapses.
    Spacing(f64, bool),
    /// A space, as wide as the font's space where it was written.
    Space(f64),
}

#[derive(Debug)]
pub struct Component {
    pub kind: Kind,
    pub props: Props,
    pub style: Style,
}

#[derive(Debug, Clone, Copy)]
pub struct Props {
    pub limits: Limits,
    pub class: Option<MathClass>,
    pub spaced: bool,
    pub lspace: Option<f64>,
    pub rspace: Option<f64>,
    pub align_form_infix: bool,
}

impl Props {
    pub fn new(class: Option<MathClass>) -> Self {
        Self {
            limits: Limits::Never,
            class,
            spaced: false,
            lspace: None,
            rspace: None,
            align_form_infix: false,
        }
    }

    pub fn class(&self) -> MathClass {
        self.class.unwrap_or(MathClass::Normal)
    }
}

#[derive(Debug)]
pub enum Kind {
    Group(Vec<Item>),
    /// Rows split into columns at alignment points, padded to one length.
    Multiline {
        rows: Vec<Vec<Item>>,
        centered: bool,
    },
    Radical {
        radicand: Box<Item>,
        index: Option<Box<Item>>,
        sqrt: Box<Item>,
    },
    Fenced {
        open: Option<Box<Item>>,
        close: Option<Box<Item>>,
        body: Box<Item>,
        balanced: bool,
    },
    Fraction {
        numerator: Box<Item>,
        denominator: Box<Item>,
        line: bool,
    },
    /// Rows of cells, each split into sub-columns at alignment points.
    Table {
        cells: Vec<Vec<Vec<Item>>>,
        gap: (Rel, Rel),
        augment: Option<Augment>,
        align: Align,
        alternator: Alternator,
    },
    Scripts(Box<Scripts>),
    Accent {
        base: Box<Item>,
        accent: Box<Item>,
        position: Position,
        exact_frame_width: bool,
    },
    Cancel {
        base: Box<Item>,
        cross: bool,
        inverted: bool,
    },
    Line {
        base: Box<Item>,
        position: Position,
    },
    Boxed(Box<Item>),
    /// Takes the base's space, or only its width or height, drawing nothing.
    Phantom {
        base: Box<Item>,
        width: bool,
        height: bool,
    },
    Primes(usize),
    Text(String),
    Number(String),
    Glyph(GlyphItem),
}

#[derive(Debug)]
pub struct Scripts {
    pub base: Item,
    pub top: Option<Item>,
    pub bottom: Option<Item>,
    pub top_left: Option<Item>,
    pub bottom_left: Option<Item>,
    pub top_right: Option<Item>,
    pub bottom_right: Option<Item>,
}

#[derive(Debug)]
pub struct GlyphItem {
    pub text: String,
    /// The class for layout: large glyphs are centered on the axis and, in
    /// display style, grow.
    pub class: MathClass,
    pub stretch: Cell<Stretch>,
    pub mid_stretched: Cell<Option<bool>>,
    pub flac: Cell<bool>,
}

impl Item {
    pub fn component(kind: Kind, props: Props, style: Style) -> Self {
        Self::Component(Component { kind, props, style })
    }

    pub fn group(mut items: Vec<Item>, style: Style) -> Self {
        if items.len() == 1 {
            items.pop().unwrap()
        } else {
            Self::component(Kind::Group(items), Props::new(None), style)
        }
    }

    pub fn glyph(text: impl Into<String>, style: Style) -> Self {
        let text = text.into();
        let c = text.chars().next().unwrap_or(' ');
        let class = default_math_class(c);
        let mut props = Props::new(class);
        props.limits = Limits::for_char(c, class);
        let glyph = GlyphItem {
            text,
            class: class.unwrap_or(MathClass::Normal),
            stretch: Cell::new(Stretch::default()),
            mid_stretched: Cell::new(None),
            flac: Cell::new(false),
        };
        Self::component(Kind::Glyph(glyph), props, style)
    }

    pub fn as_component(&self) -> Option<&Component> {
        match self {
            Self::Component(comp) => Some(comp),
            _ => None,
        }
    }

    fn glyph_item(&self) -> Option<&GlyphItem> {
        match self {
            Self::Component(Component {
                kind: Kind::Glyph(glyph),
                ..
            }) => Some(glyph),
            _ => None,
        }
    }

    pub fn limits(&self) -> Limits {
        self.as_component().map_or(Limits::Never, |comp| comp.props.limits)
    }

    pub fn raw_class(&self) -> Option<MathClass> {
        match self {
            Self::Component(comp) => comp.props.class,
            Self::Spacing(..) | Self::Space(_) => Some(MathClass::Space),
        }
    }

    pub fn class(&self) -> MathClass {
        self.raw_class().unwrap_or(MathClass::Normal)
    }

    /// The class on the right side: a fence with a closing delimiter closes.
    pub fn rclass(&self) -> MathClass {
        match self {
            Self::Component(Component {
                kind: Kind::Fenced { close: Some(_), .. },
                props: Props { class: None, .. },
                ..
            }) => MathClass::Closing,
            _ => self.class(),
        }
    }

    /// The class on the left side: a fence with an opening delimiter opens.
    pub fn lclass(&self) -> MathClass {
        match self {
            Self::Component(Component {
                kind: Kind::Fenced { open: Some(_), .. },
                props: Props { class: None, .. },
                ..
            }) => MathClass::Opening,
            _ => self.class(),
        }
    }

    pub fn size(&self) -> Option<MathSize> {
        self.as_component().map(|comp| comp.style.size)
    }

    pub fn style(&self) -> Option<Style> {
        self.as_component().map(|comp| comp.style)
    }

    pub fn is_spaced(&self) -> bool {
        if self.class() == MathClass::Fence {
            return true;
        }
        self.as_component().is_some_and(|comp| {
            comp.props.spaced && matches!(comp.props.class(), MathClass::Normal | MathClass::Alphabetic)
        })
    }

    /// The items of a group, or this one alone.
    pub fn as_slice(&self) -> &[Item] {
        match self {
            Self::Component(Component {
                kind: Kind::Group(items),
                ..
            }) => items,
            _ => std::slice::from_ref(self),
        }
    }

    pub fn mid_stretched(&self) -> Option<bool> {
        self.glyph_item().and_then(|glyph| glyph.mid_stretched.get())
    }

    pub fn set_mid_stretched(&self, value: Option<bool>) {
        if let Some(glyph) = self.glyph_item() {
            glyph.mid_stretched.set(value);
        }
    }

    pub fn set_limits(&mut self, limits: Limits) {
        if let Self::Component(comp) = self {
            comp.props.limits = limits;
        }
    }

    pub fn set_class(&mut self, class: MathClass) {
        if let Self::Component(comp) = self {
            comp.props.class = Some(class);
        }
    }

    /// Sets the class and lays the glyph out as that class.
    pub fn set_explicit_class(&mut self, class: MathClass) {
        self.set_class(class);
        if let Self::Component(Component {
            kind: Kind::Glyph(glyph),
            style,
            ..
        }) = self
        {
            glyph.class = class;
            if class == MathClass::Large && style.size == MathSize::Display && !glyph.stretch.get().is_explicit(Axis::Y)
            {
                glyph
                    .stretch
                    .set(glyph.stretch.get().with(Axis::Y, StretchInfo::default()));
            }
        }
    }

    pub fn set_lspace(&mut self, lspace: f64) {
        if let Self::Component(comp) = self
            && comp.props.lspace.is_none()
        {
            comp.props.lspace = Some(lspace);
        }
    }

    pub fn set_rspace(&mut self, rspace: f64) {
        if let Self::Component(comp) = self
            && comp.props.rspace.is_none()
        {
            comp.props.rspace = Some(rspace);
        }
    }

    pub fn set_flac(&self) {
        if let Some(glyph) = self.glyph_item() {
            glyph.flac.set(true);
        }
    }

    /// Replaces the glyph's stretch, marking it as asked for.
    pub fn set_stretch(&self, mut stretch: Stretch) {
        for info in [&mut stretch.x, &mut stretch.y].into_iter().flatten() {
            info.explicit = true;
        }
        if let Some(glyph) = self.glyph_item() {
            glyph.stretch.set(stretch);
        }
    }

    /// Replaces the glyph's stretch as it is.
    pub fn replace_stretch(&self, stretch: Stretch) {
        if let Some(glyph) = self.glyph_item() {
            glyph.stretch.set(stretch);
        }
    }

    /// Stretches the glyph along both axes, as `stretch` does.
    pub fn update_stretch(&self, mut info: StretchInfo) {
        info.explicit = true;
        if let Some(glyph) = self.glyph_item() {
            glyph.stretch.set(Stretch {
                x: Some(info),
                y: Some(info),
            });
        }
    }

    pub fn set_y_stretch(&self, mut info: StretchInfo) {
        info.explicit = true;
        if let Some(glyph) = self.glyph_item() {
            glyph.stretch.set(glyph.stretch.get().with(Axis::Y, info));
        }
    }

    /// The size a relative stretch along `axis` is measured against, unless
    /// one was set.
    pub fn set_stretch_relative_to(&self, relative_to: f64, axis: Axis) {
        self.update_stretch_info(axis, |info| {
            info.relative_to.get_or_insert(relative_to);
        });
    }

    /// The font size the short fall along `axis` is measured in.
    pub fn set_stretch_font_size(&self, font_size: f64, axis: Axis) {
        self.update_stretch_info(axis, |info| {
            info.font_size.get_or_insert(font_size);
        });
    }

    fn update_stretch_info(&self, axis: Axis, f: impl FnOnce(&mut StretchInfo)) {
        if let Some(glyph) = self.glyph_item() {
            let mut stretch = glyph.stretch.get();
            if let Some(info) = stretch.get_mut(axis) {
                f(info);
                glyph.stretch.set(stretch);
            }
        }
    }

    /// Marks a multiline item as centered on the axis.
    pub fn with_multiline_centering(mut self) -> Self {
        if let Self::Component(Component {
            kind: Kind::Multiline { centered, .. },
            ..
        }) = &mut self
        {
            *centered = true;
        }
        self
    }
}
