//! Typst math syntax to the IR. This does the part of Typst's evaluation
//! that math needs (symbols, shorthands and the math functions) and then
//! resolves like `typst-library/src/math/ir/resolve.rs` (Apache-2.0, see
//! LICENSE-typst). Code (`#…`) isn't evaluated, except `#h(…)`.

use codex::styling::{MathStyle, MathVariant, to_style};
use codex::{Def, ModifierSet, SYM};
use typst_syntax::ast::{self, AstNode, Expr};
use unicode_math_class::MathClass;
use unicode_segmentation::UnicodeSegmentation;

use crate::font::{Axis, FONT};
use crate::ir::*;
use crate::process::{Grouped, RawItem, pad_to, process_group, process_table_cell};

type Result<T> = std::result::Result<T, String>;

/// The IR for a Typst math formula, without its `$` delimiters.
pub fn resolve(typst: &str, display: bool) -> Result<Item> {
    let root = crate::parse(typst)?;
    let math = root.cast::<ast::Math>().ok_or("not a formula")?;
    let mut resolver = Resolver::default();
    let style = Style::new(display);
    resolver.item(style, |r| r.exprs(math.exprs(), style))
}

/// A piece of content to resolve: written math or a character a function
/// adds, as the bars of `abs`.
#[derive(Clone, Copy)]
enum Part<'a> {
    Expr(Expr<'a>),
    Char(char),
}

#[derive(Default)]
struct Resolver {
    items: Vec<RawItem>,
}

impl Resolver {
    fn push(&mut self, item: Item) {
        self.items.push(RawItem::Item(item));
    }

    /// Resolves what `f` pushes into one item.
    fn item(&mut self, style: Style, f: impl FnOnce(&mut Self) -> Result<()>) -> Result<Item> {
        let start = self.items.len();
        f(self)?;
        if self.items.len() == start + 1 && matches!(self.items.last(), Some(RawItem::Item(_))) {
            let Some(RawItem::Item(item)) = self.items.pop() else {
                unreachable!()
            };
            return Ok(item);
        }
        let items = self.items.drain(start..).collect();
        Ok(match process_group(items, style, false, true, false) {
            Grouped::Multiline(rows) => {
                Item::component(Kind::Multiline { rows, centered: false }, Props::new(None), style)
            }
            Grouped::Flat(items) => Item::group(items, style),
        })
    }

    fn expr_item(&mut self, expr: Expr, style: Style) -> Result<Item> {
        self.item(style, |r| r.expr(expr, style))
    }

    fn parts(&mut self, parts: &[Part], style: Style) -> Result<()> {
        for part in parts {
            match *part {
                Part::Expr(expr) => self.expr(expr, style)?,
                Part::Char(c) => self.symbol(&c.to_string(), style),
            }
        }
        Ok(())
    }

    fn exprs<'a>(&mut self, exprs: impl Iterator<Item = Expr<'a>>, style: Style) -> Result<()> {
        for expr in exprs {
            self.expr(expr, style)?;
        }
        Ok(())
    }

    fn expr(&mut self, expr: Expr, style: Style) -> Result<()> {
        match expr {
            Expr::Space(_) => self.push(Item::Space(FONT.space_width * style.font_size())),
            Expr::Linebreak(_) => self.items.push(RawItem::Linebreak),
            Expr::MathAlignPoint(_) => self.items.push(RawItem::Align),
            Expr::Escape(escape) => self.symbol(&escape.get().to_string(), style),
            Expr::Text(text) => self.symbol(text.get(), style),
            Expr::Str(string) => self.text(&string.get(), style),
            Expr::Math(math) => self.exprs(math.exprs(), style)?,
            Expr::MathText(text) => match text.get() {
                ast::MathTextKind::Number(number) => self.text(number, style),
                ast::MathTextKind::Grapheme(grapheme) => self.symbol(grapheme, style),
            },
            Expr::MathIdent(ident) => self.ident(ident.as_str(), "", style)?,
            Expr::MathFieldAccess(access) => {
                let (name, modifiers) = dotted(access);
                self.ident(&name, &modifiers, style)?;
            }
            Expr::MathShorthand(shorthand) => self.symbol(&shorthand.get().to_string(), style),
            Expr::MathPrimes(primes) => self.primes(primes.count(), style),
            Expr::MathFrac(frac) => self.frac(Part::Expr(frac.num()), Part::Expr(frac.denom()), style)?,
            Expr::MathRoot(root) => {
                let index = root.index().map(|i| i.to_string());
                self.root(index.as_deref().map(Index::Text), Part::Expr(root.radicand()), style)?;
            }
            Expr::MathAttach(attach) => {
                let attachments = Attachments {
                    top: attach.top().map(Part::Expr),
                    bottom: attach.bottom().map(Part::Expr),
                    primes: attach.primes().map(|p| p.count()),
                    ..Attachments::default()
                };
                self.attach(Part::Expr(attach.base()), attachments, style)?;
            }
            Expr::MathDelimited(delimited) => {
                let mut parts = vec![Part::Expr(delimited.open())];
                parts.extend(delimited.body().exprs().map(Part::Expr));
                parts.push(Part::Expr(delimited.close()));
                self.lr(&parts, Rel::ONE, style)?;
            }
            Expr::MathCall(call) => self.call(call, style)?,
            Expr::FuncCall(call) => self.code_call(call, style)?,
            other => return Err(format!("can't show `{}`", other.to_untyped().full_text())),
        }
        Ok(())
    }

    /// Each grapheme of `text` as a glyph, in the style's alphabet.
    fn symbol(&mut self, text: &str, style: Style) {
        for cluster in text.graphemes(true) {
            if cluster.chars().all(is_default_ignorable) {
                continue;
            }
            let styled: String = cluster
                .chars()
                .flat_map(|c| to_style(c, MathStyle::select(c, style.variant, style.bold, style.italic)))
                .collect();
            let item = Item::glyph(styled, style);
            if item.class() == MathClass::Large && style.size == MathSize::Display {
                item.replace_stretch(Stretch::default().with(Axis::Y, StretchInfo::default()));
            }
            self.push(item);
        }
    }

    /// Upright text, as `"text"` and numbers, line by line.
    fn text(&mut self, text: &str, style: Style) {
        let make = |line: &str| {
            let dots = line.chars().filter(|&c| c == '.').count();
            let number =
                line.chars().all(|c| c.is_ascii_digit() || c == '.') && dots != line.chars().count() && dots <= 1;
            let italic = style.italic.or(Some(false));
            let styled: String = line
                .chars()
                .flat_map(|c| to_style(c, MathStyle::select(c, style.variant, style.bold, italic)))
                .collect();
            if number {
                Item::component(Kind::Number(styled), Props::new(None), style)
            } else {
                let mut props = Props::new(Some(MathClass::Alphabetic));
                props.spaced = true;
                Item::component(Kind::Text(styled), props, style)
            }
        };
        let mut lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
        if lines.len() > 1 && lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        let item = if let [line] = lines.as_slice() {
            make(line)
        } else {
            let rows = lines.into_iter().map(|line| vec![make(line)]).collect();
            Item::component(Kind::Multiline { rows, centered: false }, Props::new(None), style)
                .with_multiline_centering()
        };
        self.push(item);
    }

    fn ident(&mut self, name: &str, modifiers: &str, style: Style) -> Result<()> {
        if modifiers.is_empty() {
            let space = match name {
                "thin" => Some(THIN),
                "med" => Some(MEDIUM),
                "thick" => Some(THICK),
                "quad" => Some(QUAD),
                "wide" => Some(WIDE),
                _ => None,
            };
            if let Some(space) = space {
                self.push(Item::Spacing(space * style.font_size(), false));
                return Ok(());
            }
            if let Some(&(_, text, limits)) = OPERATORS.iter().find(|(n, ..)| *n == name) {
                self.op(text, limits, style);
                return Ok(());
            }
            if let "dif" | "Dif" = name {
                self.push(Item::Spacing(THIN * style.font_size(), true));
                let upright = Style {
                    italic: Some(false),
                    ..style
                };
                let mut d = Item::glyph(if name == "dif" { "d" } else { "D" }, upright);
                d.set_explicit_class(MathClass::Unary);
                d.set_limits(Limits::for_class(MathClass::Unary));
                self.push(d);
                return Ok(());
            }
        }
        let symbol = symbol(name, modifiers).ok_or_else(|| {
            if modifiers.is_empty() {
                format!("unknown variable: {name}")
            } else {
                format!("unknown symbol: {name}.{modifiers}")
            }
        })?;
        self.symbol(symbol, style);
        Ok(())
    }

    fn op(&mut self, text: &str, limits: bool, style: Style) {
        let mut item = self
            .item(style, |r| {
                r.text(text, style);
                Ok(())
            })
            .unwrap();
        item.set_class(MathClass::Large);
        item.set_limits(if limits { Limits::Display } else { Limits::Never });
        self.push(item);
    }

    fn primes(&mut self, count: usize, style: Style) {
        match count {
            1..=4 => self.symbol(&['′', '″', '‴', '⁗'][count - 1].to_string(), style),
            count => self.push(Item::component(Kind::Primes(count), Props::new(None), style)),
        }
    }

    fn frac(&mut self, num: Part, denom: Part, style: Style) -> Result<()> {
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

    fn binom(&mut self, upper: Expr, lower: &[Expr], style: Style) -> Result<()> {
        let numerator = self.expr_item_in(upper, style.numerator())?;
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

    fn expr_item_in(&mut self, expr: Expr, style: Style) -> Result<Item> {
        self.expr_item(expr, style)
    }

    fn root(&mut self, index: Option<Index>, radicand: Part, style: Style) -> Result<()> {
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

    fn attach(&mut self, base: Part, attachments: Attachments, style: Style) -> Result<()> {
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
    fn lr(&mut self, parts: &[Part], size: Rel, style: Style) -> Result<()> {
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
        let body = match process_group(inner, style, close.is_some(), false, true) {
            Grouped::Multiline(rows) => {
                Item::component(Kind::Multiline { rows, centered: true }, Props::new(None), style)
            }
            Grouped::Flat(items) => Item::component(Kind::Group(items), Props::new(None), style),
        };
        self.push(fenced(open, close, body, true, style));
        Ok(())
    }

    fn mid(&mut self, expr: Expr, style: Style) -> Result<()> {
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
    fn cells(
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

    fn delimiters(&mut self, cells: Item, open: Option<char>, close: Option<char>, style: Style) {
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

    fn accent(&mut self, base: Expr, accent: char, size: Rel, style: Style) -> Result<()> {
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
    fn spreader(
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

    fn call(&mut self, call: ast::MathCall, style: Style) -> Result<()> {
        let (name, modifiers) = match call.callee() {
            ast::MathAccess::MathIdent(ident) => (ident.as_str().to_string(), String::new()),
            ast::MathAccess::MathFieldAccess(access) => dotted(access),
        };
        let callee = if modifiers.is_empty() {
            name.clone()
        } else {
            format!("{name}.{modifiers}")
        };
        let args = Args::of(call.args());
        let delimited = |r: &mut Self, open: char, close: char| -> Result<()> {
            let size = args.rel("size")?.unwrap_or(Rel::ONE);
            r.lr(
                &[Part::Char(open), Part::Expr(args.pos(0)?), Part::Char(close)],
                size,
                style,
            )
        };
        let styled = |r: &mut Self, style: Style| -> Result<()> {
            let item = r.expr_item(args.pos(0)?, style)?;
            r.push(item);
            Ok(())
        };
        match callee.as_str() {
            "frac" => self.frac(Part::Expr(args.pos(0)?), Part::Expr(args.pos(1)?), style)?,
            "binom" => {
                let positional = args.positional();
                let (upper, lower) = positional.split_first().ok_or("missing argument 1")?;
                if lower.is_empty() {
                    return Err("missing argument 2".into());
                }
                self.binom(*upper, lower, style)?;
            }
            "sqrt" => self.root(None, Part::Expr(args.pos(0)?), style)?,
            "root" => self.root(Some(Index::Expr(args.pos(0)?)), Part::Expr(args.pos(1)?), style)?,
            "lr" => {
                let size = args.rel("size")?.unwrap_or(Rel::ONE);
                let body = args.pos(0)?;
                let parts: Vec<Part> = match body {
                    Expr::MathDelimited(delimited) => {
                        let mut parts = vec![Part::Expr(delimited.open())];
                        parts.extend(delimited.body().exprs().map(Part::Expr));
                        parts.push(Part::Expr(delimited.close()));
                        parts
                    }
                    Expr::Math(math) => math.exprs().map(Part::Expr).collect(),
                    other => vec![Part::Expr(other)],
                };
                self.lr(&parts, size, style)?;
            }
            "mid" => self.mid(args.pos(0)?, style)?,
            "abs" => delimited(self, '|', '|')?,
            "norm" => delimited(self, '‖', '‖')?,
            "floor" => delimited(self, '⌊', '⌋')?,
            "ceil" => delimited(self, '⌈', '⌉')?,
            "round" => delimited(self, '⌊', '⌉')?,
            "attach" => {
                let attachments = Attachments {
                    top: args.named("t").map(Part::Expr),
                    bottom: args.named("b").map(Part::Expr),
                    top_left: args.named("tl").map(Part::Expr),
                    bottom_left: args.named("bl").map(Part::Expr),
                    top_right: args.named("tr").map(Part::Expr),
                    bottom_right: args.named("br").map(Part::Expr),
                    primes: None,
                };
                self.attach(Part::Expr(args.pos(0)?), attachments, style)?;
            }
            "scripts" | "limits" => {
                let mut item = self.expr_item(args.pos(0)?, style)?;
                item.set_limits(match callee.as_str() {
                    "scripts" => Limits::Never,
                    _ if args.bool("inline")?.unwrap_or(true) => Limits::Always,
                    _ => Limits::Display,
                });
                self.push(item);
            }
            "stretch" => {
                let item = self.expr_item(args.pos(0)?, style)?;
                let size = args.rel("size")?.unwrap_or(Rel::ONE);
                item.update_stretch(StretchInfo::new(size, 0.0));
                self.push(item);
            }
            "op" => {
                let limits = args.bool("limits")?.unwrap_or(false);
                let mut item = self.expr_item(
                    args.pos(0)?,
                    Style {
                        italic: style.italic.or(Some(false)),
                        ..style
                    },
                )?;
                item.set_class(MathClass::Large);
                item.set_limits(if limits { Limits::Display } else { Limits::Never });
                self.push(item);
            }
            "class" => {
                let class = match args.string(0)?.as_str() {
                    "normal" => MathClass::Normal,
                    "punctuation" => MathClass::Punctuation,
                    "opening" => MathClass::Opening,
                    "closing" => MathClass::Closing,
                    "fence" => MathClass::Fence,
                    "large" => MathClass::Large,
                    "relation" => MathClass::Relation,
                    "unary" => MathClass::Unary,
                    "binary" => MathClass::Binary,
                    "vary" => MathClass::Vary,
                    other => return Err(format!("unknown math class `{other}`")),
                };
                let mut item = self.expr_item(args.pos(1)?, style)?;
                item.set_explicit_class(class);
                item.set_limits(Limits::for_class(class));
                self.push(item);
            }
            "mat" => {
                let (open, close) = args.delims("(")?;
                let augment = args.augment()?;
                let gap = args.rel("gap")?;
                let row_gap = args.rel("row-gap")?.or(gap).unwrap_or(Rel {
                    ratio: 0.0,
                    abs: ROW_GAP,
                });
                let column_gap = args.rel("column-gap")?.or(gap).unwrap_or(Rel {
                    ratio: 0.0,
                    abs: COLUMN_GAP,
                });
                let align = args.align()?.unwrap_or(Align::Center);
                let cells = self.cells(
                    args.rows(),
                    style,
                    align,
                    Alternator::Right,
                    (column_gap, row_gap),
                    augment,
                )?;
                self.delimiters(cells, open, close, style);
            }
            "vec" => {
                let (open, close) = args.delims("(")?;
                let gap = args.rel("gap")?.unwrap_or(Rel {
                    ratio: 0.0,
                    abs: ROW_GAP,
                });
                let align = args.align()?.unwrap_or(Align::Center);
                let rows = args.positional().into_iter().map(|e| vec![e]).collect();
                let cells = self.cells(
                    rows,
                    style,
                    align,
                    Alternator::Right,
                    (Rel { ratio: 0.0, abs: 0.0 }, gap),
                    None,
                )?;
                self.delimiters(cells, open, close, style);
            }
            "cases" => {
                let (open, close) = args.delims("{")?;
                let gap = args.rel("gap")?.unwrap_or(Rel {
                    ratio: 0.0,
                    abs: ROW_GAP,
                });
                let rows = args.positional().into_iter().map(|e| vec![e]).collect();
                let cells = self.cells(
                    rows,
                    style,
                    Align::Start,
                    Alternator::None,
                    (Rel { ratio: 0.0, abs: 0.0 }, gap),
                    None,
                )?;
                let (open, close) = if args.bool("reverse")?.unwrap_or(false) {
                    (None, close)
                } else {
                    (open, None)
                };
                self.delimiters(cells, open, close, style);
            }
            "accent" => {
                let accent = accent_char(&args.string(1)?).ok_or("unknown accent")?;
                let size = args.rel("size")?.unwrap_or(Rel::ONE);
                self.accent(args.pos(0)?, accent, size, style)?;
            }
            "overline" | "underline" => {
                let (position, base_style) = if callee == "overline" {
                    (Position::Above, style.cramped())
                } else {
                    (Position::Below, style)
                };
                let base = self.expr_item(args.pos(0)?, base_style)?;
                let kind = Kind::Line {
                    base: Box::new(base),
                    position,
                };
                let class = kind_class(&kind);
                self.push(Item::component(kind, Props::new(class), style));
            }
            "overbrace" | "underbrace" | "overbracket" | "underbracket" | "overparen" | "underparen" | "overshell"
            | "undershell" => {
                let (c, position) = match callee.as_str() {
                    "overbrace" => ('⏞', Position::Above),
                    "underbrace" => ('⏟', Position::Below),
                    "overbracket" => ('⎴', Position::Above),
                    "underbracket" => ('⎵', Position::Below),
                    "overparen" => ('⏜', Position::Above),
                    "underparen" => ('⏝', Position::Below),
                    "overshell" => ('⏠', Position::Above),
                    _ => ('⏡', Position::Below),
                };
                let annotation = args.positional().get(1).copied().or_else(|| args.named("annotation"));
                self.spreader(args.pos(0)?, annotation, c, position, style)?;
            }
            "cancel" => {
                let base = self.expr_item(args.pos(0)?, style)?;
                let kind = Kind::Cancel {
                    base: Box::new(base),
                    cross: args.bool("cross")?.unwrap_or(false),
                    inverted: args.bool("inverted")?.unwrap_or(false),
                };
                let class = kind_class(&kind);
                self.push(Item::component(kind, Props::new(class), style));
            }
            // Not Typst's own, whose `#rect($x$)` and `#hide($x$)` need `$`
            // inside the formula.
            "boxed" => {
                let base = self.expr_item(args.pos(0)?, style)?;
                self.push(Item::component(Kind::Boxed(Box::new(base)), Props::new(None), style));
            }
            "phantom" => {
                let base = self.expr_item(args.pos(0)?, style)?;
                let width = args.bool("width")?.unwrap_or(true);
                let height = args.bool("height")?.unwrap_or(true);
                let class = if width && height { base.raw_class() } else { None };
                let kind = Kind::Phantom {
                    base: Box::new(base),
                    width,
                    height,
                };
                self.push(Item::component(kind, Props::new(class), style));
            }
            "upright" => styled(
                self,
                Style {
                    italic: Some(false),
                    ..style
                },
            )?,
            "italic" => styled(
                self,
                Style {
                    italic: Some(true),
                    ..style
                },
            )?,
            "bold" => styled(self, Style { bold: true, ..style })?,
            "serif" => styled(
                self,
                Style {
                    variant: Some(MathVariant::Plain),
                    ..style
                },
            )?,
            "sans" => styled(
                self,
                Style {
                    variant: Some(MathVariant::SansSerif),
                    ..style
                },
            )?,
            "frak" => styled(
                self,
                Style {
                    variant: Some(MathVariant::Fraktur),
                    ..style
                },
            )?,
            "mono" => styled(
                self,
                Style {
                    variant: Some(MathVariant::Monospace),
                    ..style
                },
            )?,
            "bb" => styled(
                self,
                Style {
                    variant: Some(MathVariant::DoubleStruck),
                    ..style
                },
            )?,
            "cal" => styled(
                self,
                Style {
                    variant: Some(MathVariant::Chancery),
                    ..style
                },
            )?,
            "scr" => styled(
                self,
                Style {
                    variant: Some(MathVariant::Roundhand),
                    ..style
                },
            )?,
            "display" | "inline" | "script" | "sscript" => {
                let (size, cramped) = match callee.as_str() {
                    "display" => (MathSize::Display, false),
                    "inline" => (MathSize::Text, false),
                    "script" => (MathSize::Script, true),
                    _ => (MathSize::ScriptScript, true),
                };
                let cramped = args.bool("cramped")?.unwrap_or(cramped);
                styled(self, Style { size, cramped, ..style })?;
            }
            _ => {
                if let Some(accent) = ACCENTS.iter().find(|(n, _)| *n == callee).map(|&(_, c)| c) {
                    let size = args.rel("size")?.unwrap_or(Rel::ONE);
                    return self.accent(args.pos(0)?, accent, size, style);
                }
                // Not a function: the symbol, then its arguments in
                // parentheses, as Typst shows `f(x)`.
                self.ident(&name, &modifiers, style)?;
                let mut parts = vec![Part::Char('(')];
                for (i, arg) in args.positional().into_iter().enumerate() {
                    if i > 0 {
                        parts.push(Part::Char(','));
                    }
                    parts.push(Part::Expr(arg));
                }
                parts.push(Part::Char(')'));
                self.lr(&parts, Rel::ONE, style)?;
            }
        }
        Ok(())
    }

    /// `#h(…)`, the only code a formula may hold.
    fn code_call(&mut self, call: ast::FuncCall, style: Style) -> Result<()> {
        let Expr::Ident(ident) = call.callee() else {
            return Err("code isn't supported in note math".into());
        };
        if ident.as_str() != "h" {
            return Err(format!("`{}` isn't supported in note math", ident.as_str()));
        }
        let amount = call
            .args()
            .items()
            .find_map(|arg| match arg {
                ast::Arg::Pos(expr) => Some(expr),
                _ => None,
            })
            .ok_or("missing argument 1")?;
        let weak = call.args().items().any(|arg| {
            matches!(arg, ast::Arg::Named(named) if named.name().as_str() == "weak"
                && named.expr().to_untyped().full_text() == "true")
        });
        let em = length(&amount.to_untyped().full_text()).ok_or("unsupported length")?;
        self.push(Item::Spacing(em * style.font_size(), weak));
        Ok(())
    }
}

enum Index<'a> {
    Text(&'a str),
    Expr(Expr<'a>),
}

#[derive(Default, Clone, Copy)]
struct Attachments<'a> {
    top: Option<Part<'a>>,
    bottom: Option<Part<'a>>,
    top_left: Option<Part<'a>>,
    bottom_left: Option<Part<'a>>,
    top_right: Option<Part<'a>>,
    bottom_right: Option<Part<'a>>,
    primes: Option<usize>,
}

fn raw_item(raw: RawItem) -> Box<Item> {
    match raw {
        RawItem::Item(item) => Box::new(item),
        _ => unreachable!("delimiters are items"),
    }
}

fn fenced(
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
fn kind_class(kind: &Kind) -> Option<MathClass> {
    match kind {
        Kind::Accent { base, .. } | Kind::Cancel { base, .. } | Kind::Line { base, .. } => base.raw_class(),
        _ => None,
    }
}

/// `arrow.r.long` as (`arrow`, `r.long`).
fn dotted(access: ast::MathFieldAccess) -> (String, String) {
    let mut parts = vec![access.field().as_str().to_string()];
    let mut target = access.target();
    loop {
        match target {
            ast::MathAccess::MathIdent(ident) => {
                parts.push(ident.as_str().to_string());
                break;
            }
            ast::MathAccess::MathFieldAccess(inner) => {
                parts.push(inner.field().as_str().to_string());
                target = inner.target();
            }
        }
    }
    parts.reverse();
    let name = parts.remove(0);
    (name, parts.join("."))
}

fn symbol(name: &str, modifiers: &str) -> Option<&'static str> {
    let Def::Symbol(symbol) = SYM.get(name)?.def else {
        return None;
    };
    symbol.get(ModifierSet::from_raw_dotted(modifiers)).map(|(c, _)| c)
}

fn is_default_ignorable(c: char) -> bool {
    matches!(c, '\u{00AD}' | '\u{034F}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}')
}

fn is_bottom_accent(c: char) -> bool {
    matches!(c, '\u{0316}'..='\u{0319}' | '\u{031C}'..='\u{0333}' | '\u{0339}'..='\u{033C}' | '\u{0347}'..='\u{0349}'
        | '\u{034D}' | '\u{034E}' | '\u{0353}'..='\u{0356}' | '\u{0359}' | '\u{035A}' | '\u{20E8}' | '\u{20EC}'..='\u{20EF}')
}

/// Typst's accent functions.
const ACCENTS: &[(&str, char)] = &[
    ("grave", '\u{0300}'),
    ("acute", '\u{0301}'),
    ("hat", '\u{0302}'),
    ("tilde", '\u{0303}'),
    ("macron", '\u{0304}'),
    ("dash", '\u{0305}'),
    ("breve", '\u{0306}'),
    ("dot", '\u{0307}'),
    ("dot.double", '\u{0308}'),
    ("diaer", '\u{0308}'),
    ("dot.triple", '\u{20DB}'),
    ("dot.quad", '\u{20DC}'),
    ("circle", '\u{030A}'),
    ("acute.double", '\u{030B}'),
    ("caron", '\u{030C}'),
    ("arrow", '\u{20D7}'),
    ("arrow.l", '\u{20D6}'),
    ("arrow.l.r", '\u{20E1}'),
    ("harpoon", '\u{20D1}'),
    ("harpoon.lt", '\u{20D0}'),
];

/// The combining accent for what `accent` was given: the mark itself, or
/// a character that stands for it, as `^` for a hat.
fn accent_char(text: &str) -> Option<char> {
    const ALIASES: &[(char, &[&str])] = &[
        ('\u{0300}', &["`"]),
        ('\u{0301}', &["´"]),
        ('\u{0302}', &["^", "ˆ"]),
        ('\u{0303}', &["~", "∼", "˜"]),
        ('\u{0304}', &["¯"]),
        ('\u{0305}', &["-", "–", "‾", "−"]),
        ('\u{0306}', &["˘"]),
        ('\u{0307}', &[".", "˙", "⋅"]),
        ('\u{0308}', &["¨"]),
        ('\u{030a}', &["∘", "○"]),
        ('\u{030b}', &["˝"]),
        ('\u{030c}', &["ˇ"]),
        ('\u{20d6}', &["←"]),
        ('\u{20d7}', &["→", "⟶"]),
        ('\u{20e1}', &["↔", "⟷"]),
        ('\u{20d0}', &["↼"]),
        ('\u{20d1}', &["⇀"]),
    ];
    let mut chars = text.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && ALIASES.iter().any(|(mark, _)| *mark == c)
    {
        return Some(c);
    }
    ALIASES.iter().find(|(_, names)| names.contains(&text)).map(|(c, _)| *c)
}

/// Typst's predefined operators: name, text and whether they take limits.
const OPERATORS: &[(&str, &str, bool)] = &[
    ("arccos", "arccos", false),
    ("arcsin", "arcsin", false),
    ("arctan", "arctan", false),
    ("arg", "arg", false),
    ("cos", "cos", false),
    ("cosh", "cosh", false),
    ("cot", "cot", false),
    ("coth", "coth", false),
    ("csc", "csc", false),
    ("csch", "csch", false),
    ("ctg", "ctg", false),
    ("deg", "deg", false),
    ("det", "det", true),
    ("dim", "dim", false),
    ("exp", "exp", false),
    ("gcd", "gcd", true),
    ("lcm", "lcm", true),
    ("hom", "hom", false),
    ("id", "id", false),
    ("im", "im", false),
    ("inf", "inf", true),
    ("ker", "ker", false),
    ("lg", "lg", false),
    ("lim", "lim", true),
    ("liminf", "lim inf", true),
    ("limsup", "lim sup", true),
    ("ln", "ln", false),
    ("log", "log", false),
    ("max", "max", true),
    ("min", "min", true),
    ("mod", "mod", false),
    ("Pr", "Pr", true),
    ("sec", "sec", false),
    ("sech", "sech", false),
    ("sin", "sin", false),
    ("sinc", "sinc", false),
    ("sinh", "sinh", false),
    ("sup", "sup", true),
    ("tan", "tan", false),
    ("tanh", "tanh", false),
    ("tg", "tg", false),
    ("tr", "tr", false),
];

/// A length like `1em`, `-0.5em` or `3pt` in em, a point being an eleventh
/// of an em as in Typst's default 11pt text.
fn length(text: &str) -> Option<f64> {
    let text = text.trim();
    let (number, unit) = text.split_at(text.find(|c: char| c.is_ascii_alphabetic() || c == '%')?);
    let value: f64 = number.trim().parse().ok()?;
    match unit {
        "em" => Some(value),
        "pt" => Some(value / 11.0),
        "mm" => Some(value * 72.0 / 25.4 / 11.0),
        "cm" => Some(value * 72.0 / 2.54 / 11.0),
        "in" => Some(value * 72.0 / 11.0),
        _ => None,
    }
}

/// A relative length like `150%`, `1em` or `(150% + 1em)`.
fn rel(text: &str) -> Option<Rel> {
    let text = text.trim();
    let text = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')).unwrap_or(text);
    let mut result = Rel { ratio: 0.0, abs: 0.0 };
    for term in text.split('+') {
        let term = term.trim();
        if let Some(percent) = term.strip_suffix('%') {
            result.ratio += percent.trim().parse::<f64>().ok()? / 100.0;
        } else {
            result.abs += length(term)?;
        }
    }
    Some(result)
}

struct Args<'a> {
    items: Vec<ast::MathArg<'a>>,
}

impl<'a> Args<'a> {
    fn of(args: ast::MathArgs<'a>) -> Self {
        Self {
            items: args.arg_items().collect(),
        }
    }

    fn positional(&self) -> Vec<Expr<'a>> {
        self.items
            .iter()
            .filter_map(|item| match item.arg {
                ast::Arg::Pos(expr) => Some(expr),
                _ => None,
            })
            .collect()
    }

    fn pos(&self, i: usize) -> Result<Expr<'a>> {
        self.positional()
            .get(i)
            .copied()
            .ok_or_else(|| format!("missing argument {}", i + 1))
    }

    fn named(&self, name: &str) -> Option<Expr<'a>> {
        self.items.iter().find_map(|item| match item.arg {
            ast::Arg::Named(named) if named.name().as_str() == name => Some(named.expr()),
            _ => None,
        })
    }

    /// A named argument's value as written, without `#` and quotes.
    fn named_text(&self, name: &str) -> Option<String> {
        self.named(name).map(|expr| value_text(expr))
    }

    /// A positional argument as a string, quoted or not.
    fn string(&self, i: usize) -> Result<String> {
        Ok(value_text(self.pos(i)?))
    }

    fn bool(&self, name: &str) -> Result<Option<bool>> {
        self.named_text(name)
            .map(|text| match text.as_str() {
                "true" => Ok(true),
                "false" => Ok(false),
                other => Err(format!("expected a boolean for `{name}`, found `{other}`")),
            })
            .transpose()
    }

    fn rel(&self, name: &str) -> Result<Option<Rel>> {
        self.named_text(name)
            .map(|text| rel(&text).ok_or_else(|| format!("unsupported `{name}`: `{text}`")))
            .transpose()
    }

    fn align(&self) -> Result<Option<Align>> {
        self.named_text("align")
            .map(|text| match text.as_str() {
                "left" | "start" => Ok(Align::Start),
                "center" => Ok(Align::Center),
                "right" | "end" => Ok(Align::End),
                other => Err(format!("unsupported alignment `{other}`")),
            })
            .transpose()
    }

    /// A `delim` argument as an opening and closing delimiter.
    fn delims(&self, default: &str) -> Result<(Option<char>, Option<char>)> {
        let text = self.named_text("delim").unwrap_or_else(|| default.to_string());
        Ok(match text.as_str() {
            "none" => (None, None),
            "(" => (Some('('), Some(')')),
            "[" => (Some('['), Some(']')),
            "{" => (Some('{'), Some('}')),
            "|" => (Some('|'), Some('|')),
            "||" | "‖" => (Some('‖'), Some('‖')),
            "⟨" | "angle.l" | "chevron.l" => (Some('⟨'), Some('⟩')),
            "[|" | "⟦" => (Some('⟦'), Some('⟧')),
            other => return Err(format!("unsupported delimiter `{other}`")),
        })
    }

    /// `augment: 2` or `augment: (hline: 1, vline: 2)`, as lines.
    fn augment(&self) -> Result<Option<Augment>> {
        let Some(text) = self.named_text("augment") else {
            return Ok(None);
        };
        let unsupported = || format!("unsupported augment `{text}`");
        let mut augment = Augment::default();
        if let Ok(column) = text.trim().parse::<usize>() {
            augment.vlines.push(column);
            return Ok(Some(augment));
        }
        let inner = text
            .trim()
            .strip_prefix('(')
            .and_then(|t| t.strip_suffix(')'))
            .ok_or_else(unsupported)?;
        for pair in inner.split(',').filter(|p| !p.trim().is_empty()) {
            let (key, value) = pair.split_once(':').ok_or_else(unsupported)?;
            let value = value.trim().parse().map_err(|_| unsupported())?;
            match key.trim() {
                "hline" => augment.hlines.push(value),
                "vline" => augment.vlines.push(value),
                _ => return Err(unsupported()),
            }
        }
        Ok(Some(augment))
    }

    /// Positional arguments split into rows at `;`.
    fn rows(&self) -> Vec<Vec<Expr<'a>>> {
        let mut rows = vec![vec![]];
        for item in &self.items {
            if let ast::Arg::Pos(expr) = item.arg {
                rows.last_mut().unwrap().push(expr);
            }
            if item.ends_in_semicolon {
                rows.push(vec![]);
            }
        }
        if rows.last().is_some_and(Vec::is_empty) && rows.len() > 1 {
            rows.pop();
        }
        rows
    }
}

fn value_text(expr: Expr) -> String {
    let text = expr.to_untyped().full_text();
    let text = text.trim().trim_start_matches('#');
    text.strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(text)
        .to_string()
}
