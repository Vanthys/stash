//! Typst math to LaTeX, so a formula written in Typst can be copied as LaTeX.
//! Covers the math people write in notes: symbols, shorthands, fractions,
//! attachments, roots, delimiters, matrices, cases, accents, styles and
//! alignment. Code (`#…`) isn't evaluated.

use std::fmt::Write;

use typst_syntax::ast::{self, AstNode, Expr};

use self::tables::*;
use crate::typst::{Args, dotted, parse, symbol};

mod tables;

/// LaTeX for a Typst math formula, without the `$` delimiters. Fails on
/// syntax errors and on code (`#…`), which can't be translated.
pub fn to_latex(typst: &str) -> Result<String, String> {
    let root = parse(typst)?;
    let mut out = Writer::default();
    let math = root.cast::<ast::Math>().ok_or_else(|| "not a formula".to_string())?;
    // Typst aligns and breaks lines anywhere; LaTeX only inside an environment.
    let aligned = math
        .exprs()
        .any(|expr| matches!(expr, Expr::MathAlignPoint(_) | Expr::Linebreak(_)));
    if aligned {
        out.push(r"\begin{aligned}");
    }
    out.row(math.exprs())?;
    if aligned {
        out.push(r"\end{aligned}");
    }
    Ok(out.finish())
}

#[derive(Default)]
struct Writer {
    buf: String,
    /// Set by `lr(…)`: the next brackets grow even around short content.
    stretch: bool,
}

type Result2 = Result<(), String>;

impl Writer {
    /// Runs of spaces collapse to one: commands add a space after their name,
    /// and Typst's own spacing comes through as well.
    fn finish(self) -> String {
        let mut out = String::with_capacity(self.buf.len());
        for c in self.buf.trim().chars() {
            if !(c == ' ' && out.ends_with(' ')) {
                out.push(c);
            }
        }
        out
    }

    /// A command like `\alpha`. A space follows so a letter after it can't
    /// extend its name.
    fn command(&mut self, name: &str) {
        self.buf.push('\\');
        self.buf.push_str(name);
        self.buf.push(' ');
    }

    /// LaTeX for a symbol, with a space after a command name.
    fn command_text(&mut self, latex: &str) {
        self.push(latex);
        if latex.ends_with(|c: char| c.is_ascii_alphabetic()) {
            self.buf.push(' ');
        }
    }

    fn push(&mut self, text: &str) {
        self.buf.push_str(text);
    }

    /// `expr` in braces, without the parentheses Typst uses only for grouping,
    /// as in `(a+b)/2` or `x_(i+1)`.
    fn group(&mut self, expr: Expr) -> Result2 {
        self.push("{");
        match expr {
            Expr::Math(math) if math.was_deparenthesized() => self.row(math.exprs())?,
            _ => self.expr(expr)?,
        }
        self.push("}");
        Ok(())
    }

    fn expr(&mut self, expr: Expr) -> Result2 {
        match expr {
            Expr::Space(_) => self.push(" "),
            Expr::Linebreak(_) => self.push(r" \\ "),
            Expr::Escape(escape) => self.char(escape.get()),
            Expr::Text(text) => self.text(text.get()),
            Expr::Str(string) => self.text_mode(&string.get(), false, false),
            Expr::Math(math) => self.row(math.exprs())?,
            Expr::MathText(text) => match text.get() {
                ast::MathTextKind::Number(n) => self.push(n),
                ast::MathTextKind::Grapheme(g) => self.text(g),
            },
            Expr::MathIdent(ident) => self.ident(ident.as_str(), "")?,
            Expr::MathFieldAccess(access) => {
                let (name, modifiers) = dotted(access);
                self.ident(&name, &modifiers)?;
            }
            Expr::MathShorthand(shorthand) => self.char(shorthand.get()),
            Expr::MathAlignPoint(_) => self.push(" & "),
            Expr::MathPrimes(primes) => self.push(&"'".repeat(primes.count())),
            Expr::MathFrac(frac) => {
                self.command("frac");
                self.group(frac.num())?;
                self.group(frac.denom())?;
            }
            Expr::MathRoot(root) => {
                self.push(r"\sqrt");
                if let Some(index) = root.index() {
                    write!(self.buf, "[{index}]").unwrap();
                }
                self.group(root.radicand())?;
            }
            Expr::MathAttach(attach) => {
                self.attach_base(attach.base())?;
                if let Some(primes) = attach.primes() {
                    self.push(&"'".repeat(primes.count()));
                }
                if let Some(bottom) = attach.bottom() {
                    self.push("_");
                    self.group(bottom)?;
                }
                if let Some(top) = attach.top() {
                    self.push("^");
                    self.group(top)?;
                }
            }
            Expr::MathDelimited(delimited) => {
                let open = delimiter(delimited.open());
                let close = delimiter(delimited.close());
                self.delimited(&open, &close, |w| w.row(delimited.body().exprs()))?;
            }
            Expr::MathCall(call) => self.call(call)?,
            other => {
                return Err(format!("can't translate `{}`", other.to_untyped().full_text()));
            }
        }
        Ok(())
    }

    /// A base for `_` and `^`. A lone attachment like `x^2` would bind to the
    /// last token anyway, but a group needs braces.
    fn attach_base(&mut self, base: Expr) -> Result2 {
        match base {
            Expr::Math(_) | Expr::MathFrac(_) => self.group(base),
            _ => self.expr(base),
        }
    }

    /// A row of math. Typst sets a quoted word apart from the letters next
    /// to it, as in `x "if" x > 0`; LaTeX needs those spaces written out.
    fn row<'a>(&mut self, exprs: impl Iterator<Item = Expr<'a>>) -> Result2 {
        let exprs: Vec<Expr> = exprs.collect();
        let neighbour = |e: &&Expr| !matches!(e, Expr::Space(_));
        for (i, expr) in exprs.iter().enumerate() {
            match expr {
                Expr::Str(string) if string.get().chars().count() > 1 => {
                    let before = exprs[..i].iter().rev().find(neighbour).is_some_and(word_like);
                    let after = exprs[i + 1..].iter().find(neighbour).is_some_and(word_like);
                    self.text_mode(&string.get(), before, after);
                }
                _ => self.expr(*expr)?,
            }
        }
        Ok(())
    }

    /// `body` between `open` and `close`. Typst grows brackets to fit what
    /// they hold; LaTeX's `\left`/`\right` would also space them away from a
    /// function name, as in `f (x)`, so they're used only around tall content
    /// or when `lr` asks.
    fn delimited(&mut self, open: &str, close: &str, body: impl FnOnce(&mut Self) -> Result2) -> Result2 {
        let stretch = std::mem::take(&mut self.stretch);
        let mark = self.buf.len();
        body(self)?;
        let inner = self.buf.split_off(mark);
        if stretch || is_tall(&inner) {
            let or_none = |d: &str| if d.is_empty() { ".".to_string() } else { d.to_string() };
            write!(self.buf, r"\left{}{inner}\right{}", or_none(open), or_none(close)).unwrap();
        } else {
            write!(self.buf, "{open}{inner}{close}").unwrap();
        }
        Ok(())
    }

    /// A Typst identifier: an operator like `sin`, a symbol like `alpha` or
    /// `arrow.r.long`, or a name Typst would reject, kept as letters.
    fn ident(&mut self, name: &str, modifiers: &str) -> Result2 {
        if modifiers.is_empty() {
            if OPERATORS.contains(&name) {
                self.command(name);
                return Ok(());
            }
            let special = match name {
                "dif" => Some(r"\mathrm{d}"),
                "Dif" => Some(r"\mathrm{D}"),
                "thin" => Some(r"\,"),
                "med" => Some(r"\:"),
                "thick" => Some(r"\;"),
                "quad" => Some(r"\quad"),
                "wide" => Some(r"\qquad"),
                _ => None,
            };
            if let Some(latex) = special {
                self.command_text(latex);
                return Ok(());
            }
        }
        if let Some(c) = symbol(name, modifiers) {
            self.symbol(c);
            return Ok(());
        }
        if modifiers.is_empty() {
            self.text(name);
            return Ok(());
        }
        Err(format!("unknown symbol `{name}.{modifiers}`"))
    }

    fn symbol(&mut self, symbol: &str) {
        let mut chars = symbol.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => self.char(c),
            _ => self.text(symbol),
        }
    }

    fn char(&mut self, c: char) {
        if let Some(command) = unicode_command(c) {
            self.command_text(command);
        } else {
            self.text(c.encode_utf8(&mut [0; 4]));
        }
    }

    /// Text in math, with LaTeX's special characters escaped.
    fn text(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '{' | '}' | '#' | '%' | '&' | '$' | '_' => {
                    self.buf.push('\\');
                    self.buf.push(c);
                }
                '\\' => self.command("backslash"),
                '~' => self.command("sim"),
                '^' => self.command("hat{}"),
                c => {
                    if let Some(command) = unicode_command(c) {
                        self.command_text(command);
                    } else {
                        self.buf.push(c);
                    }
                }
            }
        }
    }

    /// `"quoted"` text in Typst math: upright, as in `\text{…}`, with a space
    /// on the sides given.
    fn text_mode(&mut self, text: &str, space_before: bool, space_after: bool) {
        self.push(r"\text{");
        if space_before {
            self.push(" ");
        }
        for c in text.chars() {
            match c {
                '{' | '}' | '#' | '%' | '&' | '$' | '_' => {
                    self.buf.push('\\');
                    self.buf.push(c);
                }
                '\\' => self.push(r"\textbackslash{}"),
                '~' => self.push(r"\textasciitilde{}"),
                '^' => self.push(r"\textasciicircum{}"),
                c => self.buf.push(c),
            }
        }
        if space_after {
            self.push(" ");
        }
        self.push("}");
    }

    fn call(&mut self, call: ast::MathCall) -> Result2 {
        let (name, modifiers) = match call.callee() {
            ast::MathAccess::MathIdent(ident) => (ident.as_str().to_string(), String::new()),
            ast::MathAccess::MathFieldAccess(access) => dotted(access),
        };
        let args = Args::of(call.args());
        let callee = if modifiers.is_empty() {
            name.clone()
        } else {
            format!("{name}.{modifiers}")
        };
        match callee.as_str() {
            "sqrt" => {
                self.push(r"\sqrt");
                self.group(args.pos(0)?)?;
            }
            "root" => {
                self.push(r"\sqrt[");
                self.expr(args.pos(0)?)?;
                self.push("]");
                self.group(args.pos(1)?)?;
            }
            "frac" | "binom" => {
                self.command(&callee);
                self.group(args.pos(0)?)?;
                self.group(args.pos(1)?)?;
            }
            "abs" => self.wrap("|", "|", args.pos(0)?)?,
            "norm" => self.wrap(r"\|", r"\|", args.pos(0)?)?,
            "floor" => self.wrap(r"\lfloor ", r"\rfloor ", args.pos(0)?)?,
            "ceil" => self.wrap(r"\lceil ", r"\rceil ", args.pos(0)?)?,
            "round" => self.wrap(r"\lfloor ", r"\rceil ", args.pos(0)?)?,
            "lr" => {
                self.stretch = true;
                let result = self.expr(args.pos(0)?);
                self.stretch = false;
                result?;
            }
            "limits" | "scripts" => self.expr(args.pos(0)?)?,
            "display" => self.style("displaystyle", args.pos(0)?)?,
            "inline" => self.style("textstyle", args.pos(0)?)?,
            "script" => self.style("scriptstyle", args.pos(0)?)?,
            "sscript" => self.style("scriptscriptstyle", args.pos(0)?)?,
            "op" => {
                let name = args.pos(0)?;
                if let Some(text) = quoted(name) {
                    self.push(r"\operatorname{");
                    self.text(&text);
                    self.push("}");
                } else {
                    self.push(r"\operatorname");
                    self.group(name)?;
                }
            }
            "vec" => {
                let delim = args.named_text("delim").unwrap_or_else(|| "(".into());
                let rows: Vec<Vec<Expr>> = args.positional().into_iter().map(|e| vec![e]).collect();
                self.matrix(&delim, &rows)?;
            }
            "mat" => {
                let delim = args.named_text("delim").unwrap_or_else(|| "(".into());
                self.matrix(&delim, &args.rows())?;
            }
            "cases" => {
                self.push(r"\begin{cases}");
                for (i, case) in args.positional().into_iter().enumerate() {
                    if i > 0 {
                        self.push(r" \\ ");
                    }
                    self.expr(case)?;
                }
                self.push(r"\end{cases}");
            }
            "overbrace" | "underbrace" | "overbracket" | "underbracket" => {
                let command = match callee.as_str() {
                    "overbracket" => "overbrace",
                    "underbracket" => "underbrace",
                    other => other,
                };
                self.command(command);
                self.group(args.pos(0)?)?;
                if let Ok(label) = args.pos(1) {
                    self.push(if command == "overbrace" { "^" } else { "_" });
                    self.group(label)?;
                }
            }
            "boxed" => {
                self.command("boxed");
                self.group(args.pos(0)?)?;
            }
            "phantom" => {
                let off = |name| args.named_text(name).as_deref() == Some("false");
                self.command(match (off("width"), off("height")) {
                    (false, false) => "phantom",
                    (false, true) => "hphantom",
                    (true, false) => "vphantom",
                    (true, true) => return Err("an empty phantom".into()),
                });
                self.group(args.pos(0)?)?;
            }
            "cancel" => {
                self.command("cancel");
                self.group(args.pos(0)?)?;
            }
            _ => {
                if let Some(command) = accent(&callee).or_else(|| style(&callee)) {
                    self.command(command);
                    self.group(args.pos(0)?)?;
                } else {
                    // Not a function: Typst shows the name, then the
                    // parenthesized arguments.
                    self.ident(&name, &modifiers)?;
                    self.push("(");
                    for (i, arg) in args.positional().into_iter().enumerate() {
                        if i > 0 {
                            self.push(", ");
                        }
                        self.expr(arg)?;
                    }
                    self.push(")");
                }
            }
        }
        Ok(())
    }

    fn wrap(&mut self, open: &str, close: &str, expr: Expr) -> Result2 {
        self.delimited(open, close, |w| w.expr(expr))
    }

    fn style(&mut self, command: &str, expr: Expr) -> Result2 {
        self.push("{");
        self.command(command);
        self.expr(expr)?;
        self.push("}");
        Ok(())
    }

    fn matrix(&mut self, delim: &str, rows: &[Vec<Expr>]) -> Result2 {
        let env = match delim {
            "(" => "pmatrix",
            "[" => "bmatrix",
            "{" => "Bmatrix",
            "|" => "vmatrix",
            "||" | "‖" => "Vmatrix",
            "none" => "matrix",
            other => return Err(format!("unsupported matrix delimiter `{other}`")),
        };
        write!(self.buf, r"\begin{{{env}}}").unwrap();
        for (i, row) in rows.iter().enumerate() {
            if i > 0 {
                self.push(r" \\ ");
            }
            for (j, cell) in row.iter().enumerate() {
                if j > 0 {
                    self.push(" & ");
                }
                self.expr(*cell)?;
            }
        }
        write!(self.buf, r"\end{{{env}}}").unwrap();
        Ok(())
    }
}

/// LaTeX for a Typst bracket, or nothing for a missing one.
fn delimiter(expr: Expr) -> String {
    let text = expr.to_untyped().full_text();
    match text.as_str() {
        "{" => r"\{",
        "}" => r"\}",
        "⟨" | "angle.l" => r"\langle ",
        "⟩" | "angle.r" => r"\rangle ",
        "‖" | "||" => r"\| ",
        "⌊" => r"\lfloor ",
        "⌋" => r"\rfloor ",
        "⌈" => r"\lceil ",
        "⌉" => r"\rceil ",
        "⟦" | "[|" => r"[\![",
        "⟧" | "|]" => r"]\!]",
        other => other,
    }
    .to_string()
}

fn is_tall(latex: &str) -> bool {
    latex.split('\\').skip(1).any(|rest| {
        let name: String = rest.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
        TALL.contains(&name.as_str())
    })
}

/// Whether a quoted word next to `expr` gets a space between them: not next
/// to an operator or a relation, which bring their own spacing.
fn word_like(expr: &Expr) -> bool {
    match expr {
        Expr::MathShorthand(_) | Expr::MathAlignPoint(_) | Expr::Linebreak(_) => false,
        Expr::MathText(text) => match text.get() {
            ast::MathTextKind::Number(_) => true,
            ast::MathTextKind::Grapheme(g) => g.chars().all(char::is_alphanumeric),
        },
        _ => true,
    }
}

/// The text of `"quoted"`, also when Typst wraps it as an argument.
fn quoted(expr: Expr) -> Option<String> {
    match expr {
        Expr::Str(string) => Some(string.get().to_string()),
        Expr::Math(math) => {
            let mut items = math.exprs().filter(|e| !matches!(e, Expr::Space(_)));
            match (items.next(), items.next()) {
                (Some(only), None) => quoted(only),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
