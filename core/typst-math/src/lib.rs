//! Typst math to LaTeX, so notes can write math in Typst and still render it
//! with a LaTeX renderer. Covers the math people write in notes: symbols,
//! shorthands, fractions, attachments, roots, delimiters, matrices, cases,
//! accents, styles and alignment. Code (`#…`) isn't evaluated.

use std::fmt::Write;

use codex::{Def, ModifierSet, SYM};
use typst_syntax::ast::{self, AstNode, Expr};
use typst_syntax::parse_math;

/// LaTeX for a Typst math formula, without the `$` delimiters. Fails on
/// syntax errors and on code (`#…`), which can't be translated.
pub fn to_latex(typst: &str) -> Result<String, String> {
    let root = parse_math(typst);
    let (errors, _) = root.errors_and_warnings();
    if let Some(error) = errors.first() {
        return Err(error.message.to_string());
    }
    let mut out = Writer::default();
    let math = root.cast::<ast::Math>().ok_or_else(|| "not a formula".to_string())?;
    // Typst aligns and breaks lines anywhere; LaTeX only inside an environment.
    let aligned = math
        .exprs()
        .any(|expr| matches!(expr, Expr::MathAlignPoint(_) | Expr::Linebreak(_)));
    if aligned {
        out.push(r"\begin{aligned}");
    }
    for expr in math.exprs() {
        out.expr(expr)?;
    }
    if aligned {
        out.push(r"\end{aligned}");
    }
    Ok(out.finish())
}

#[derive(Default)]
struct Writer {
    buf: String,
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
            Expr::Math(math) if math.was_deparenthesized() => {
                for inner in math.exprs() {
                    self.expr(inner)?;
                }
            }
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
            Expr::Str(string) => self.text_mode(&string.get()),
            Expr::Math(math) => {
                for inner in math.exprs() {
                    self.expr(inner)?;
                }
            }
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
                self.push(r"\left");
                self.delimiter(delimited.open())?;
                for inner in delimited.body().exprs() {
                    self.expr(inner)?;
                }
                self.push(r"\right");
                self.delimiter(delimited.close())?;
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

    fn delimiter(&mut self, expr: Expr) -> Result2 {
        let text = expr.to_untyped().full_text();
        let text = match text.as_str() {
            "" => ".",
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
        .to_string();
        self.push(&text);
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

    /// `"quoted"` text in Typst math: upright, as in `\text{…}`.
    fn text_mode(&mut self, text: &str) {
        self.push(r"\text{");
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
            "abs" => self.wrap(r"\left|", r"\right|", args.pos(0)?)?,
            "norm" => self.wrap(r"\left\|", r"\right\|", args.pos(0)?)?,
            "floor" => self.wrap(r"\left\lfloor ", r"\right\rfloor ", args.pos(0)?)?,
            "ceil" => self.wrap(r"\left\lceil ", r"\right\rceil ", args.pos(0)?)?,
            "round" => self.wrap(r"\left\lfloor ", r"\right\rceil ", args.pos(0)?)?,
            "lr" | "limits" | "scripts" => self.expr(args.pos(0)?)?,
            "display" => self.style("displaystyle", args.pos(0)?)?,
            "inline" => self.style("textstyle", args.pos(0)?)?,
            "script" => self.style("scriptstyle", args.pos(0)?)?,
            "sscript" => self.style("scriptscriptstyle", args.pos(0)?)?,
            "op" => {
                self.push(r"\operatorname");
                self.group(args.pos(0)?)?;
            }
            "vec" => {
                let delim = args.named("delim").unwrap_or_else(|| "(".into());
                let rows: Vec<Vec<Expr>> = args.positional().into_iter().map(|e| vec![e]).collect();
                self.matrix(&delim, &rows)?;
            }
            "mat" => {
                let delim = args.named("delim").unwrap_or_else(|| "(".into());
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
        self.push(open);
        self.expr(expr)?;
        self.push(close);
        Ok(())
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

    fn pos(&self, i: usize) -> Result<Expr<'a>, String> {
        self.positional()
            .get(i)
            .copied()
            .ok_or_else(|| format!("missing argument {}", i + 1))
    }

    /// A named argument's value as written, without quotes: `delim: "["`.
    fn named(&self, name: &str) -> Option<String> {
        self.items.iter().find_map(|item| match item.arg {
            ast::Arg::Named(named) if named.name().as_str() == name => {
                let text = named.expr().to_untyped().full_text();
                Some(text.trim_matches('"').trim_start_matches('#').to_string())
            }
            _ => None,
        })
    }

    /// Positional arguments split into rows at `;`, as in `mat(1, 2; 3, 4)`.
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

/// Typst's predefined operators, all of which LaTeX has as commands.
const OPERATORS: &[&str] = &[
    "arccos", "arcsin", "arctan", "arg", "cos", "cosh", "cot", "coth", "csc", "deg", "det", "dim", "exp", "gcd", "hom",
    "inf", "ker", "lg", "lim", "liminf", "limsup", "ln", "log", "max", "min", "Pr", "sec", "sin", "sinh", "sup", "tan",
    "tanh",
];

fn accent(name: &str) -> Option<&'static str> {
    Some(match name {
        "hat" => "hat",
        "tilde" => "tilde",
        "dot" => "dot",
        "dot.double" | "diaer" => "ddot",
        "macron" | "bar" => "bar",
        "overline" => "overline",
        "underline" => "underline",
        "arrow" | "arrow.r" => "vec",
        "arrow.l" => "overleftarrow",
        "arrow.l.r" => "overleftrightarrow",
        "breve" => "breve",
        "acute" => "acute",
        "grave" => "grave",
        "caron" => "check",
        "circle" => "mathring",
        "widehat" => "widehat",
        "widetilde" => "widetilde",
        _ => return None,
    })
}

fn style(name: &str) -> Option<&'static str> {
    Some(match name {
        "bold" => "boldsymbol",
        "italic" => "mathit",
        "upright" => "mathrm",
        "serif" => "mathrm",
        "sans" => "mathsf",
        "mono" => "mathtt",
        "cal" => "mathcal",
        "frak" => "mathfrak",
        "bb" => "mathbb",
        _ => return None,
    })
}

/// LaTeX commands for the symbols notes use most. Others stay Unicode.
fn unicode_command(c: char) -> Option<&'static str> {
    Some(match c {
        // Greek.
        'α' => r"\alpha",
        'β' => r"\beta",
        'γ' => r"\gamma",
        'δ' => r"\delta",
        'ε' => r"\varepsilon",
        'ϵ' => r"\epsilon",
        'ζ' => r"\zeta",
        'η' => r"\eta",
        'θ' => r"\theta",
        'ϑ' => r"\vartheta",
        'ι' => r"\iota",
        'κ' => r"\kappa",
        'λ' => r"\lambda",
        'μ' => r"\mu",
        'ν' => r"\nu",
        'ξ' => r"\xi",
        'π' => r"\pi",
        'ϖ' => r"\varpi",
        'ρ' => r"\rho",
        'ϱ' => r"\varrho",
        'σ' => r"\sigma",
        'ς' => r"\varsigma",
        'τ' => r"\tau",
        'υ' => r"\upsilon",
        'φ' => r"\varphi",
        'ϕ' => r"\phi",
        'χ' => r"\chi",
        'ψ' => r"\psi",
        'ω' => r"\omega",
        'Γ' => r"\Gamma",
        'Δ' => r"\Delta",
        'Θ' => r"\Theta",
        'Λ' => r"\Lambda",
        'Ξ' => r"\Xi",
        'Π' => r"\Pi",
        'Σ' => r"\Sigma",
        'Υ' => r"\Upsilon",
        'Φ' => r"\Phi",
        'Ψ' => r"\Psi",
        'Ω' => r"\Omega",
        // Big operators, so limits sit where LaTeX puts them.
        '∑' => r"\sum",
        '∏' => r"\prod",
        '∐' => r"\coprod",
        '∫' => r"\int",
        '∬' => r"\iint",
        '∭' => r"\iiint",
        '∮' => r"\oint",
        '⋃' => r"\bigcup",
        '⋂' => r"\bigcap",
        '⨁' => r"\bigoplus",
        '⨂' => r"\bigotimes",
        '⋁' => r"\bigvee",
        '⋀' => r"\bigwedge",
        // Operators and relations.
        '−' => "-",
        '∗' => "*",
        '±' => r"\pm",
        '∓' => r"\mp",
        '×' => r"\times",
        '÷' => r"\div",
        '⋅' => r"\cdot",
        '∘' => r"\circ",
        '∙' => r"\bullet",
        '⊕' => r"\oplus",
        '⊗' => r"\otimes",
        '∧' => r"\wedge",
        '∨' => r"\vee",
        '¬' => r"\neg",
        '∩' => r"\cap",
        '∪' => r"\cup",
        '∖' => r"\setminus",
        '≠' => r"\neq",
        '≤' => r"\leq",
        '≥' => r"\geq",
        '≪' => r"\ll",
        '≫' => r"\gg",
        '≈' => r"\approx",
        '≡' => r"\equiv",
        '≅' => r"\cong",
        '∼' => r"\sim",
        '≃' => r"\simeq",
        '∝' => r"\propto",
        '≔' => r":=",
        '∈' => r"\in",
        '∉' => r"\notin",
        '∋' => r"\ni",
        '⊂' => r"\subset",
        '⊃' => r"\supset",
        '⊆' => r"\subseteq",
        '⊇' => r"\supseteq",
        '⊊' => r"\subsetneq",
        '⊥' => r"\perp",
        '∥' => r"\parallel",
        '∣' => r"\mid",
        '⊢' => r"\vdash",
        '⊨' => r"\models",
        '≺' => r"\prec",
        '≻' => r"\succ",
        // Arrows.
        '→' => r"\to",
        '←' => r"\leftarrow",
        '↔' => r"\leftrightarrow",
        '⇒' => r"\Rightarrow",
        '⇐' => r"\Leftarrow",
        '⇔' => r"\Leftrightarrow",
        '⟶' => r"\longrightarrow",
        '⟵' => r"\longleftarrow",
        '⟹' => r"\Longrightarrow",
        '⟸' => r"\Longleftarrow",
        '⟺' => r"\Longleftrightarrow",
        '⟷' => r"\longleftrightarrow",
        '↦' => r"\mapsto",
        '↑' => r"\uparrow",
        '↓' => r"\downarrow",
        '↪' => r"\hookrightarrow",
        '⇝' => r"\leadsto",
        // Misc.
        '∞' => r"\infty",
        '∂' => r"\partial",
        '∇' => r"\nabla",
        '∀' => r"\forall",
        '∃' => r"\exists",
        '∄' => r"\nexists",
        '∅' => r"\emptyset",
        'ℵ' => r"\aleph",
        'ℏ' => r"\hbar",
        'ℓ' => r"\ell",
        '…' => r"\ldots",
        '⋯' => r"\cdots",
        '⋮' => r"\vdots",
        '⋱' => r"\ddots",
        '′' => "'",
        '°' => r"^\circ",
        '∠' => r"\angle",
        '△' => r"\triangle",
        '□' => r"\square",
        '∴' => r"\therefore",
        '∵' => r"\because",
        '⟨' => r"\langle",
        '⟩' => r"\rangle",
        '‖' => r"\|",
        '⌊' => r"\lfloor",
        '⌋' => r"\rfloor",
        '⌈' => r"\lceil",
        '⌉' => r"\rceil",
        'ℝ' => r"\mathbb{R}",
        'ℕ' => r"\mathbb{N}",
        'ℤ' => r"\mathbb{Z}",
        'ℚ' => r"\mathbb{Q}",
        'ℂ' => r"\mathbb{C}",
        'ℙ' => r"\mathbb{P}",
        '\u{2060}' | '\u{200B}' => "",
        '\u{A0}' => "~",
        '\u{2009}' => r"\,",
        '\u{2003}' => r"\quad",
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
