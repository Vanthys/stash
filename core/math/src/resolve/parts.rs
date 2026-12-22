//! The items math functions and syntax build: fractions, roots, scripts,
//! delimiters, tables and accents.

use typst_syntax::ast::Expr;
use unicode_math_class::MathClass;

use super::tables::*;
use super::{Part, Resolver, Result};
use crate::font::Axis;
use crate::ir::*;
use crate::process::{Grouped, RawItem, pad_to, process_group, process_table_cell};

impl Resolver {
    pub(super) fn frac(&mut self, num: Part, denom: Part, style: Style) -> Result<()> {
        let numerator = self.item(style.numerator(), |r| r.parts(&[num], style.numerator()))?;
        let denominator = self.item(style.denominator(), |r| r.parts(&[denom], style.denominator()))?;
        let kind = Kind::Fraction {
            numerator: Box::new(numerator),
            denominator: Box::new(denominator),
            line: true,
        };
        self.push(Item::component(kind, Props::new(None), style));
        Ok(())
    }

    pub(super) fn binom(&mut self, upper: Expr, lower: &[Expr], style: Style) -> Result<()> {
        let numerator = self.expr_item(upper, style.numerator())?;
        let denominator = self.item(style.denominator(), |r| {
            for (i, expr) in lower.iter().enumerate() {
                if i > 0 {
                    r.symbol(",", style.denominator());
                }
                r.expr(*expr, style.denominator())?;
            }
            Ok(())
        })?;
        let frac = Item::component(
            Kind::Fraction {
                numerator: Box::new(numerator),
                denominator: Box::new(denominator),
                line: false,
            },
            Props::new(None),
            style,
        );
        let stretch = Stretch::default().with(Axis::Y, StretchInfo::new(Rel::ONE, DELIM_SHORT_FALL));
        let open = Item::glyph("(", style);
        open.set_stretch(stretch);
        let close = Item::glyph(")", style);
        close.set_stretch(stretch);
        self.push(fenced(Some(open), Some(close), frac, false, style));
        Ok(())
    }

    pub(super) fn root(&mut self, index: Option<Index>, radicand: Part, style: Style) -> Result<()> {
        let cramped = style.cramped();
        let radicand = self
            .item(cramped, |r| r.parts(&[radicand], cramped))?
            .with_multiline_centering();
        let index_style = cramped.with_size(MathSize::ScriptScript);
        let index = match index {
            Some(Index::Text(text)) => Some(self.item(index_style, |r| {
                r.text(text, index_style);
                Ok(())
            })?),
            Some(Index::Expr(expr)) => Some(self.expr_item(expr, index_style)?),
            None => None,
        };
        let sqrt = Item::glyph("√", style);
        sqrt.set_stretch(Stretch::default().with(Axis::Y, StretchInfo::new(Rel::ONE, 0.0)));
        let kind = Kind::Radical {
            radicand: Box::new(radicand),
            index: index.map(Box::new),
            sqrt: Box::new(sqrt),
        };
        self.push(Item::component(kind, Props::new(None), style));
        Ok(())
    }

    pub(super) fn attach(&mut self, base: Part, attachments: Attachments, style: Style) -> Result<()> {
        let base = self.item(style, |r| r.parts(&[base], style))?;
        let Attachments {
            top,
            bottom,
            top_left,
            bottom_left,
            top_right,
            bottom_right,
            primes,
        } = attachments;
        if [top, bottom, top_left, bottom_left, top_right, bottom_right]
            .iter()
            .all(Option::is_none)
            && primes.is_none()
        {
            self.push(base);
            return Ok(());
        }

        let limits = base.limits().active(style);
        let sup = style.superscript();
        let sub = style.subscript();
        let script = |r: &mut Self, part: Option<Part>, style: Style| -> Result<Option<Item>> {
            part.map(|part| r.item(style, |r| r.parts(&[part], style))).transpose()
        };

        // Primes go top-right, joined by a top attachment unless it's a limit.
        let (top, top_right) = match (top, top_right, primes) {
            (top, None, Some(count)) if !limits => {
                let item = self.item(sup, |r| {
                    r.primes(count, sup);
                    if let Some(top) = top {
                        r.parts(&[top], sup)?;
                    }
                    Ok(())
                })?;
                (None, Some(item))
            }
            (top, top_right, Some(count)) => {
                let primes = self.item(sup, |r| {
                    r.primes(count, sup);
                    Ok(())
                })?;
                let top_right = match top_right {
                    Some(part) => Some(self.item(sup, |r| {
                        r.push(primes);
                        r.parts(&[part], sup)
                    })?),
                    None => Some(primes),
                };
                (script(self, top, sup)?, top_right)
            }
            (Some(top), None, None) if !limits => (None, script(self, Some(top), sup)?),
            (top, top_right, None) => (script(self, top, sup)?, script(self, top_right, sup)?),
        };
        let (bottom, bottom_right) = if limits || bottom_right.is_some() {
            (script(self, bottom, sub)?, script(self, bottom_right, sub)?)
        } else {
            (None, script(self, bottom, sub)?)
        };
        let top_left = script(self, top_left, sup)?;
        let bottom_left = script(self, bottom_left, sub)?;

        let class = base.raw_class();
        let scripts = Scripts {
            base,
            top,
            bottom,
            top_left,
            bottom_left,
            top_right,
            bottom_right,
        };
        self.push(Item::component(
            Kind::Scripts(Box::new(scripts)),
            Props::new(class),
            style,
        ));
        Ok(())
    }

    /// Grows the delimiters at both ends of `parts` to fit what's between.
    pub(super) fn lr(&mut self, parts: &[Part], size: Rel, style: Style) -> Result<()> {
        let start = self.items.len();
        self.parts(parts, style)?;

        let stretch = Stretch::default().with(Axis::Y, StretchInfo::new(size, DELIM_SHORT_FALL));
        let inner = &mut self.items[start..];
        match inner {
            [RawItem::Item(one)] => {
                if let Item::Component(Component {
                    kind: Kind::Fenced { open, close, body, .. },
                    ..
                }) = one
                {
                    for delimiter in [open, close].into_iter().flatten() {
                        delimiter.set_stretch(stretch);
                    }
                    for item in body.as_slice() {
                        if item.mid_stretched() == Some(true) {
                            item.set_stretch(stretch);
                        }
                    }
                } else {
                    one.set_y_stretch(StretchInfo::new(
                        Rel {
                            ratio: 0.0,
                            abs: size.abs,
                        },
                        DELIM_SHORT_FALL,
                    ));
                }
                return Ok(());
            }
            [first, .., last] => {
                for (item, class) in [(first, MathClass::Opening), (last, MathClass::Closing)] {
                    if let RawItem::Item(item) = item
                        && matches!(item.class(), MathClass::Opening | MathClass::Closing | MathClass::Fence)
                    {
                        item.set_stretch(stretch);
                        item.set_class(class);
                    }
                }
            }
            _ => {}
        }
        for item in inner.iter_mut() {
            if let RawItem::Item(item) = item
                && item.mid_stretched() == Some(false)
            {
                item.set_mid_stretched(Some(true));
                item.set_stretch(stretch);
            }
        }

        let mut inner: Vec<RawItem> = self.items.drain(start..).collect();
        let opening = matches!(inner.first(), Some(RawItem::Item(item)) if item.class() == MathClass::Opening);
        let closing = matches!(inner.last(), Some(RawItem::Item(item)) if item.class() == MathClass::Closing);
        let len = inner.len();
        let mut index = 0;
        inner.retain(|item| {
            let discard = ((index == 1 && opening) || (index + 2 == len && closing))
                && matches!(item, RawItem::Item(Item::Spacing(_, true)));
            index += 1;
            !discard
        });
        let open = opening.then(|| raw_item(inner.remove(0)));
        let close = closing.then(|| raw_item(inner.pop().unwrap()));
        let body = match process_group(inner, style, close.is_some(), true) {
            Grouped::Multiline(rows) => {
                Item::component(Kind::Multiline { rows, centered: true }, Props::new(None), style)
            }
            Grouped::Flat(items) => Item::component(Kind::Group(items), Props::new(None), style),
        };
        self.push(fenced(open, close, body, true, style));
        Ok(())
    }

    pub(super) fn mid(&mut self, expr: Expr, style: Style) -> Result<()> {
        let start = self.items.len();
        self.expr(expr, style)?;
        for item in &mut self.items[start..] {
            if let RawItem::Item(item) = item {
                item.set_mid_stretched(Some(false));
                item.set_class(MathClass::Relation);
            }
        }
        Ok(())
    }

    /// The cells of a matrix, vector or cases, in denominator style.
    pub(super) fn cells(
        &mut self,
        rows: Vec<Vec<Expr>>,
        style: Style,
        align: Align,
        alternator: Alternator,
        gap: (Rel, Rel),
        augment: Option<Augment>,
    ) -> Result<Item> {
        let cell_style = style.denominator();
        let mut cells = Vec::with_capacity(rows.len());
        for row in rows {
            let mut resolved = Vec::with_capacity(row.len());
            for cell in row {
                let start = self.items.len();
                self.expr(cell, cell_style)?;
                let items = self.items.drain(start..).collect();
                resolved.push(process_table_cell(items, cell_style).sub_columns);
            }
            cells.push(resolved);
        }
        let columns = cells.iter().map(Vec::len).max().unwrap_or_default();
        for row in &mut cells {
            while row.len() < columns {
                row.push(vec![Item::group(vec![], cell_style)]);
            }
        }
        for c in 0..columns {
            let max = cells.iter().map(|row| row[c].len()).max().unwrap_or_default();
            for row in &mut cells {
                pad_to(&mut row[c], max, cell_style);
            }
        }
        Ok(Item::component(
            Kind::Table {
                cells,
                gap,
                augment,
                align,
                alternator,
            },
            Props::new(None),
            style,
        ))
    }

    pub(super) fn delimiters(&mut self, cells: Item, open: Option<char>, close: Option<char>, style: Style) {
        let stretch = Stretch::default().with(
            Axis::Y,
            StretchInfo::new(Rel { ratio: 1.1, abs: 0.0 }, DELIM_SHORT_FALL),
        );
        let delimiter = |c: char| {
            let item = Item::glyph(c.to_string(), style);
            item.set_stretch(stretch);
            item
        };
        self.push(fenced(open.map(delimiter), close.map(delimiter), cells, false, style));
    }

    pub(super) fn accent(&mut self, base: Expr, accent: char, size: Rel, style: Style) -> Result<()> {
        let position = if is_bottom_accent(accent) {
            Position::Below
        } else {
            Position::Above
        };
        let base_style = match position {
            Position::Above => Style {
                dtls: true,
                ..style.cramped()
            },
            Position::Below => style,
        };
        let base = self.expr_item(base, base_style)?;
        let mut accent = Item::glyph(accent.to_string(), style);
        accent.set_class(MathClass::Diacritic);
        accent.set_stretch(Stretch::default().with(Axis::X, StretchInfo::new(size, ACCENT_SHORT_FALL)));
        let kind = Kind::Accent {
            base: Box::new(base),
            accent: Box::new(accent),
            position,
            exact_frame_width: false,
        };
        let class = kind_class(&kind);
        self.push(Item::component(kind, Props::new(class), style));
        Ok(())
    }

    /// A brace, bracket, parenthesis or shell over or under `body`.
    pub(super) fn spreader(
        &mut self,
        body: Expr,
        annotation: Option<Expr>,
        c: char,
        position: Position,
        style: Style,
    ) -> Result<()> {
        let base = self.expr_item(body, style)?;
        let mut accent = Item::glyph(c.to_string(), style);
        accent.set_class(MathClass::Diacritic);
        accent.set_stretch(Stretch::default().with(Axis::X, StretchInfo::new(Rel::ONE, 0.0)));
        let kind = Kind::Accent {
            base: Box::new(base),
            accent: Box::new(accent),
            position,
            exact_frame_width: true,
        };
        let class = kind_class(&kind);
        let base = Item::component(kind, Props::new(class), style);
        let Some(annotation) = annotation else {
            self.push(base);
            return Ok(());
        };
        let (top, bottom) = match position {
            Position::Above => (Some(self.expr_item(annotation, style.superscript())?), None),
            Position::Below => (None, Some(self.expr_item(annotation, style.subscript())?)),
        };
        let class = base.raw_class();
        let scripts = Scripts {
            base,
            top,
            bottom,
            top_left: None,
            bottom_left: None,
            top_right: None,
            bottom_right: None,
        };
        self.push(Item::component(
            Kind::Scripts(Box::new(scripts)),
            Props::new(class),
            style,
        ));
        Ok(())
    }
}

pub(super) enum Index<'a> {
    Text(&'a str),
    Expr(Expr<'a>),
}

#[derive(Default, Clone, Copy)]
pub(super) struct Attachments<'a> {
    pub(super) top: Option<Part<'a>>,
    pub(super) bottom: Option<Part<'a>>,
    pub(super) top_left: Option<Part<'a>>,
    pub(super) bottom_left: Option<Part<'a>>,
    pub(super) top_right: Option<Part<'a>>,
    pub(super) bottom_right: Option<Part<'a>>,
    pub(super) primes: Option<usize>,
}

pub(super) fn raw_item(raw: RawItem) -> Box<Item> {
    match raw {
        RawItem::Item(item) => Box::new(item),
        _ => unreachable!("delimiters are items"),
    }
}

pub(super) fn fenced(
    open: Option<impl Into<Box<Item>>>,
    close: Option<impl Into<Box<Item>>>,
    body: Item,
    balanced: bool,
    style: Style,
) -> Item {
    let kind = Kind::Fenced {
        open: open.map(Into::into),
        close: close.map(Into::into),
        body: Box::new(body),
        balanced,
    };
    Item::component(kind, Props::new(None), style)
}

/// The class an item takes from its base.
pub(super) fn kind_class(kind: &Kind) -> Option<MathClass> {
    match kind {
        Kind::Accent { base, .. } | Kind::Cancel { base, .. } | Kind::Line { base, .. } => base.raw_class(),
        _ => None,
    }
}
