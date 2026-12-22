//! Typst math syntax to the IR. This does the part of Typst's evaluation
//! that math needs (symbols, shorthands and the math functions) and then
//! resolves like `typst-library/src/math/ir/resolve.rs` (Apache-2.0, see
//! LICENSE-typst). Code (`#…`) isn't evaluated, except `#h(…)`.

use codex::styling::{MathStyle, to_style};
use typst_syntax::ast::{self, AstNode, Expr};
use unicode_math_class::MathClass;
use unicode_segmentation::UnicodeSegmentation;

use crate::font::{Axis, FONT};
use crate::ir::*;
use crate::process::{Grouped, RawItem, process_group};

use self::parts::*;
use self::tables::*;
use crate::typst::{dotted, parse, symbol};

mod args;
mod call;
mod parts;
mod tables;

type Result<T> = std::result::Result<T, String>;

/// The IR for a Typst math formula, without its `$` delimiters.
pub fn resolve(typst: &str, display: bool) -> Result<Item> {
    let root = parse(typst)?;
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
        Ok(match process_group(items, style, false, false) {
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
}
