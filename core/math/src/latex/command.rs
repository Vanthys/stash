//! Commands, as `\frac`.

use super::Result;
use super::output::*;
use super::parser::Parser;
use super::tables::*;
use super::token::{Token, describe};

impl Parser {
    pub(super) fn command(&mut self, name: &str) -> Result<Option<Piece>> {
        let atom = |s: String| Ok(Some(Piece::Atom(s)));
        if let Some(c) = symbol(name) {
            return atom(c.chars().map(char_atom).collect::<Vec<_>>().join(" "));
        }
        if let Some(op) = OPERATORS
            .iter()
            .find(|&&(latex, _)| latex == name)
            .map(|&(_, typst)| typst)
        {
            return atom(op.into());
        }
        if let Some(space) = spacing(name) {
            return atom(space.into());
        }
        if let Some(open) = style_wrap(name) {
            if name.starts_with("text") {
                let text = self.text_arg()?;
                return Ok(Some(Piece::Text(format!(
                    "{open}{}{}",
                    string_literal(&text),
                    close_wrap(open)
                ))));
            }
            let arg = self.arg()?;
            return atom(format!("{open}{arg}{}", close_wrap(open)));
        }
        if let Some(accent) = accent(name) {
            let arg = self.arg()?;
            return atom(format!("{accent}({arg})"));
        }
        match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" | "binom" | "dbinom" | "tbinom" => {
                let num = self.arg()?;
                let den = self.arg()?;
                let function = if name.ends_with("binom") { "binom" } else { "frac" };
                let inner = format!("{function}({num}, {den})");
                match name {
                    "dfrac" | "cfrac" | "dbinom" => atom(format!("display({inner})")),
                    "tfrac" | "tbinom" => atom(format!("inline({inner})")),
                    _ => atom(inner),
                }
            }
            "sqrt" => {
                let index = self.optional_math_arg()?;
                let radicand = self.arg()?;
                match index {
                    Some(index) => atom(format!(
                        "root({}, {radicand})",
                        if index.is_empty() { r"\u{200B}" } else { &index }
                    )),
                    None => atom(format!("sqrt({radicand})")),
                }
            }
            "left" => self.left_right(),
            "big" | "Big" | "bigg" | "Bigg" | "bigl" | "Bigl" | "biggl" | "Biggl" | "bigr" | "Bigr" | "biggr"
            | "Biggr" | "bigm" | "Bigm" | "biggm" | "Biggm" => {
                let delimiter = self.delimiter()?;
                let size = match name.trim_end_matches(['l', 'r', 'm']) {
                    "big" => "1.2em",
                    "Big" => "1.8em",
                    "bigg" => "2.4em",
                    _ => "3em",
                };
                let Some(delimiter) = delimiter else {
                    return atom("#h(0em)".into());
                };
                let class = match name.chars().last() {
                    Some('l') => "opening",
                    Some('r') => "closing",
                    Some('m') => "relation",
                    _ => "normal",
                };
                atom(format!("class(\"{class}\", stretch({delimiter}, size: #{size}))"))
            }
            "text" | "textup" | "mbox" | "hbox" | "textnormal" => {
                let text = self.text_arg()?;
                Ok(Some(Piece::Text(string_literal(&text))))
            }
            "operatorname" | "operatorname*" => {
                let text = self.text_arg()?;
                let limits = if name.ends_with('*') { ", limits: #true" } else { "" };
                atom(format!("op({}{limits})", string_literal(&text)))
            }
            "mathop" => atom(format!("op({})", self.arg()?)),
            "mathbin" | "mathrel" | "mathopen" | "mathclose" | "mathpunct" | "mathord" | "mathinner" => {
                let class = match name {
                    "mathbin" => "binary",
                    "mathrel" => "relation",
                    "mathopen" => "opening",
                    "mathclose" => "closing",
                    "mathpunct" => "punctuation",
                    _ => "normal",
                };
                atom(format!("class(\"{class}\", {})", self.arg()?))
            }
            "overline" | "underline" => atom(format!("{name}({})", self.arg()?)),
            "overbrace" | "underbrace" | "overbracket" | "underbracket" | "overparen" | "underparen" => {
                let body = self.arg()?;
                let script = if name.starts_with("over") {
                    Token::Sup
                } else {
                    Token::Sub
                };
                self.skip_spaces();
                if self.peek() == Some(&script) {
                    self.pos += 1;
                    let annotation = self.arg()?;
                    return atom(format!("{name}({body}, {annotation})"));
                }
                atom(format!("{name}({body})"))
            }
            "overset" | "underset" | "stackrel" => {
                let script = self.arg()?;
                let base = self.arg()?;
                let base = if name == "stackrel" {
                    format!("class(\"relation\", {base})")
                } else {
                    format!("limits({base})")
                };
                let position = if name == "underset" { "b" } else { "t" };
                atom(format!("attach({base}, {position}: {script})"))
            }
            "xrightarrow" | "xleftarrow" | "xRightarrow" | "xLeftarrow" | "xleftrightarrow" | "xLeftrightarrow"
            | "xmapsto" | "xhookrightarrow" | "xhookleftarrow" => {
                let below = self.optional_math_arg()?;
                let above = self.arg()?;
                let arrow = match name {
                    "xrightarrow" => "→",
                    "xleftarrow" => "←",
                    "xRightarrow" => "⇒",
                    "xLeftarrow" => "⇐",
                    "xleftrightarrow" => "↔",
                    "xLeftrightarrow" => "⇔",
                    "xmapsto" => "↦",
                    "xhookrightarrow" => "↪",
                    _ => "↩",
                };
                let mut out = format!("attach(stretch({arrow}, size: #(100% + 0.6em)), t: {above}");
                if let Some(below) = below {
                    out.push_str(&format!(", b: {below}"));
                }
                out.push(')');
                atom(out)
            }
            "cancel" => atom(format!("cancel({})", self.arg()?)),
            "bcancel" => atom(format!("cancel({}, inverted: #true)", self.arg()?)),
            "xcancel" => atom(format!("cancel({}, cross: #true)", self.arg()?)),
            "boxed" => atom(format!("boxed(display({}))", self.arg()?)),
            "phantom" => atom(format!("phantom({})", self.arg()?)),
            "hphantom" => atom(format!("phantom({}, height: #false)", self.arg()?)),
            "vphantom" => atom(format!("phantom({}, width: #false)", self.arg()?)),
            "not" => {
                self.skip_spaces();
                let next = match self.next() {
                    Some(Token::Char(c)) => c.to_string(),
                    Some(Token::Command(name)) => symbol(&name).map(str::to_string).unwrap_or(name),
                    _ => return Err(r"\not without a relation".into()),
                };
                let negated = negate(&next).ok_or_else(|| format!("can't negate `{next}`"))?;
                atom(char_atom(negated))
            }
            "pmod" => atom(format!("quad \\( mod {} \\)", self.arg()?)),
            "pod" => atom(format!("quad \\( {} \\)", self.arg()?)),
            "bmod" | "mod" => atom("mod".into()),
            "substack" => {
                self.skip_spaces();
                if self.next() != Some(Token::Open) {
                    return Err(r"\substack needs a group".into());
                }
                let rows = self.rows()?;
                self.expect_close()?;
                atom(stacked(&rows))
            }
            "textcolor" => {
                self.raw_arg()?;
                atom(self.arg()?)
            }
            "hspace" | "hspace*" | "kern" | "mkern" | "hskip" | "mskip" => {
                let raw = if matches!(self.peek(), Some(Token::Open)) {
                    self.raw_arg()?
                } else {
                    self.raw_length()?
                };
                atom(format!(
                    "#h({}em)",
                    round(length_em(&raw).ok_or_else(|| format!("unsupported length `{raw}`"))?)
                ))
            }
            "begin" | "begin*" => self.environment(),
            "tag" | "tag*" | "label" => {
                self.raw_arg()?;
                Ok(None)
            }
            "nonumber" | "notag" | "mathstrut" | "strut" | "relax" | "displaylimits" => Ok(None),
            _ => Err(format!("unsupported command \\{name}")),
        }
    }

    /// A delimiter after `\left`, `\right`, `\middle` or `\big`; `None` for `.`.
    pub(super) fn delimiter(&mut self) -> Result<Option<String>> {
        self.skip_spaces();
        let c = match self.next() {
            Some(Token::Char('.')) => return Ok(None),
            Some(Token::Char('<')) => '⟨',
            Some(Token::Char('>')) => '⟩',
            Some(Token::Char(c)) => c,
            Some(Token::Command(name)) => {
                let s = match name.as_str() {
                    "{" | "lbrace" => "{",
                    "}" | "rbrace" => "}",
                    "|" | "Vert" | "lVert" | "rVert" => "‖",
                    "vert" | "lvert" | "rvert" => "|",
                    "lbrack" => "[",
                    "rbrack" => "]",
                    "backslash" => "\\",
                    "lgroup" => "⟮",
                    "rgroup" => "⟯",
                    "lmoustache" => "⎰",
                    "rmoustache" => "⎱",
                    other => symbol(other).ok_or_else(|| format!("unsupported delimiter \\{other}"))?,
                };
                s.chars().next().unwrap()
            }
            Some(token) => return Err(format!("expected a delimiter, found {}", describe(&token))),
            None => return Err("missing delimiter".into()),
        };
        Ok(Some(char_atom(c)))
    }

    /// `\left … \middle … \right`, after `\left`.
    pub(super) fn left_right(&mut self) -> Result<Option<Piece>> {
        let mut parts = vec![];
        if let Some(open) = self.delimiter()? {
            parts.push(open);
        }
        loop {
            let rows = self.rows()?;
            let body = join_rows(&rows);
            if !body.is_empty() {
                parts.push(body);
            }
            match self.next() {
                Some(Token::Command(name)) if name == "middle" => {
                    let delimiter = self.delimiter()?.ok_or(r"\middle. isn't supported")?;
                    parts.push(format!("mid({delimiter})"));
                }
                Some(Token::Command(name)) if name == "right" => {
                    if let Some(close) = self.delimiter()? {
                        parts.push(close);
                    }
                    break;
                }
                _ => return Err(r"\left without \right".into()),
            }
        }
        if parts.is_empty() {
            return Ok(Some(Piece::Atom(r"\u{200B}".into())));
        }
        Ok(Some(Piece::Atom(format!("lr({})", parts.join(" ")))))
    }
}

/// A TeX length in em, a point being a tenth of an em as in 10pt TeX.
pub(super) fn length_em(raw: &str) -> Option<f64> {
    let raw = raw.trim().replace(' ', "");
    let split = raw.find(|c: char| c.is_ascii_alphabetic())?;
    let (number, unit) = raw.split_at(split);
    let value: f64 = number.parse().ok()?;
    Some(match unit {
        "em" => value,
        "ex" => value * 0.43,
        "mu" => value / 18.0,
        "pt" => value / 10.0,
        "mm" => value * 72.27 / 25.4 / 10.0,
        "cm" => value * 72.27 / 2.54 / 10.0,
        "in" => value * 72.27 / 10.0,
        _ => return None,
    })
}
