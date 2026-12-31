//! Calls to Typst's math functions.

use codex::styling::MathVariant;
use typst_syntax::ast::{self, AstNode, Expr};
use unicode_math_class::MathClass;

use super::args::length;
use super::parts::*;
use super::tables::*;
use super::{Part, Resolver, Result};
use crate::ir::*;
use crate::typst::{Args, dotted};

impl Resolver {
    pub(super) fn call(&mut self, call: ast::MathCall, style: Style) -> Result<()> {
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
    pub(super) fn code_call(&mut self, call: ast::FuncCall, style: Style) -> Result<()> {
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
