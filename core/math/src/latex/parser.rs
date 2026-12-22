//! The parser: rows, cells, atoms, scripts and arguments.

use super::Result;
use super::output::*;
use super::tables::*;
use super::token::{Token, describe};
use super::translate;

/// The deepest nesting of lists and atoms, about 25 nested fractions, so
/// parsing can't overflow the stack.
const MAX_DEPTH: usize = 50;

pub(super) struct Parser {
    pub(super) tokens: Vec<Token>,
    pub(super) pos: usize,
    pub(super) depth: usize,
}

impl Parser {
    pub(super) fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    pub(super) fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).cloned();
        self.pos += 1;
        token
    }

    /// Runs `f` one level deeper.
    pub(super) fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.depth >= MAX_DEPTH {
            return Err("nested too deeply".into());
        }
        self.depth += 1;
        let result = f(self);
        self.depth -= 1;
        result
    }

    pub(super) fn skip_spaces(&mut self) {
        while self.peek() == Some(&Token::Space) {
            self.pos += 1;
        }
    }

    pub(super) fn peek_command(&self, name: &str) -> bool {
        matches!(self.peek(), Some(Token::Command(n)) if n == name)
    }

    pub(super) fn expect_close(&mut self) -> Result<()> {
        match self.next() {
            Some(Token::Close) => Ok(()),
            Some(token) => Err(format!("expected `}}`, found {}", describe(&token))),
            None => Err("missing `}`".into()),
        }
    }

    /// Rows of cells up to a `}`, `\right`, `\middle`, `\end` or the end.
    pub(super) fn rows(&mut self) -> Result<Cells> {
        let mut rows = vec![vec![]];
        loop {
            let cell = self.list()?;
            rows.last_mut().unwrap().push(cell);
            match self.peek() {
                Some(Token::Amp) => {
                    self.pos += 1;
                }
                Some(Token::Command(name)) if name == "\\" || name == "cr" || name == "newline" => {
                    self.pos += 1;
                    self.optional_arg()?;
                    rows.push(vec![]);
                }
                _ => break,
            }
        }
        // A trailing `\\` leaves an empty row.
        if rows.len() > 1 && rows.last().is_some_and(|row| row.len() == 1 && row[0].is_empty()) {
            rows.pop();
        }
        Ok(rows)
    }

    /// Atoms up to the end of a cell.
    pub(super) fn list(&mut self) -> Result<Vec<Piece>> {
        self.nested(Self::list_inner)
    }

    pub(super) fn list_inner(&mut self) -> Result<Vec<Piece>> {
        let mut pieces: Vec<Piece> = vec![];
        loop {
            self.skip_spaces();
            let Some(token) = self.peek().cloned() else { break };
            match token {
                Token::Close | Token::Amp => break,
                Token::Command(ref name)
                    if matches!(name.as_str(), "\\" | "cr" | "newline" | "right" | "middle" | "end") =>
                {
                    break;
                }
                Token::Sup | Token::Sub | Token::Prime => {
                    let base = pieces.pop();
                    let piece = self.scripts(base)?;
                    pieces.push(piece);
                }
                Token::Command(ref name) if name == "limits" || name == "nolimits" => {
                    self.pos += 1;
                    let wrap = if name == "limits" { "limits" } else { "scripts" };
                    let base = pieces.pop().ok_or_else(|| format!("\\{name} without an operator"))?;
                    pieces.push(Piece::Atom(format!("{wrap}({})", base.text())));
                }
                Token::Command(ref name) if name == "over" || name == "choose" || name == "atop" => {
                    self.pos += 1;
                    let rest = self.list()?;
                    let function = match name.as_str() {
                        "over" => "frac",
                        "choose" => "binom",
                        _ => return Err(r"\atop isn't supported".into()),
                    };
                    let left = content(&pieces);
                    return Ok(vec![Piece::Atom(format!("{function}({left}, {})", content(&rest)))]);
                }
                Token::Command(ref name) if style_wrap(name).is_some() && is_switch(name) => {
                    // A switch styles the rest of the group.
                    self.pos += 1;
                    let rest = self.list()?;
                    if !rest.is_empty() {
                        let open = style_wrap(name).unwrap();
                        pieces.push(Piece::Atom(format!("{open}{}{}", join(&rest), close_wrap(open))));
                    }
                    break;
                }
                Token::Command(ref name) if name == "color" => {
                    // Color isn't drawn: the switch is dropped.
                    self.pos += 1;
                    self.raw_arg()?;
                }
                _ => {
                    if let Some(piece) = self.atom()? {
                        pieces.push(piece);
                    }
                }
            }
        }
        Ok(pieces)
    }

    /// Scripts and primes after a base.
    pub(super) fn scripts(&mut self, base: Option<Piece>) -> Result<Piece> {
        let mut primes = 0;
        let mut sup = None;
        let mut sub = None;
        loop {
            self.skip_spaces();
            match self.peek() {
                Some(Token::Prime) if sup.is_none() => {
                    self.pos += 1;
                    primes += 1;
                }
                Some(Token::Sup) if sup.is_none() => {
                    self.pos += 1;
                    sup = Some(self.arg()?);
                }
                Some(Token::Sub) if sub.is_none() => {
                    self.pos += 1;
                    sub = Some(self.arg()?);
                }
                Some(Token::Sup) => return Err("double superscript".into()),
                Some(Token::Sub) => return Err("double subscript".into()),
                _ => break,
            }
        }
        let base = match base {
            Some(base) => base.text().to_string(),
            None => r"\u{200B}".into(),
        };
        let mut out = base;
        out.push_str(&"'".repeat(primes));
        if let Some(sub) = sub {
            out.push_str(&format!("_({sub})"));
        }
        if let Some(sup) = sup {
            out.push_str(&format!("^({sup})"));
        }
        Ok(Piece::Atom(out))
    }

    /// One argument: a group or a single atom, as content.
    pub(super) fn arg(&mut self) -> Result<String> {
        self.skip_spaces();
        match self.peek() {
            Some(Token::Open) => {
                self.pos += 1;
                let rows = self.rows()?;
                self.expect_close()?;
                Ok(rows_content(&rows))
            }
            Some(Token::Close) | None => Err("missing argument".into()),
            // An argument is one token: `\frac12` is ½.
            Some(&Token::Char(c)) if c.is_ascii_digit() => {
                self.pos += 1;
                Ok(c.to_string())
            }
            _ => {
                let piece = self.atom()?.ok_or("missing argument")?;
                Ok(piece.text().to_string())
            }
        }
    }

    /// One argument as raw text, for names, colors and lengths.
    pub(super) fn raw_arg(&mut self) -> Result<String> {
        self.skip_spaces();
        match self.next() {
            Some(Token::Open) => {
                let mut out = String::new();
                let mut depth = 0;
                loop {
                    match self.next() {
                        Some(Token::Open) => {
                            depth += 1;
                            Token::Open.write_source(&mut out);
                        }
                        Some(Token::Close) if depth == 0 => break,
                        Some(Token::Close) => {
                            depth -= 1;
                            Token::Close.write_source(&mut out);
                        }
                        Some(token) => token.write_source(&mut out),
                        None => return Err("missing `}`".into()),
                    }
                }
                Ok(out)
            }
            Some(Token::Char(c)) => Ok(c.to_string()),
            Some(token) => Err(format!("expected an argument, found {}", describe(&token))),
            None => Err("missing argument".into()),
        }
    }

    /// `[…]` if present, as raw text.
    pub(super) fn optional_arg(&mut self) -> Result<Option<String>> {
        let save = self.pos;
        self.skip_spaces();
        if self.peek() != Some(&Token::Char('[')) {
            self.pos = save;
            return Ok(None);
        }
        self.pos += 1;
        let mut out = String::new();
        let mut depth = 0;
        loop {
            match self.next() {
                Some(Token::Char(']')) if depth == 0 => break,
                Some(Token::Open) => {
                    depth += 1;
                    Token::Open.write_source(&mut out);
                }
                Some(Token::Close) => {
                    depth -= 1;
                    Token::Close.write_source(&mut out);
                }
                Some(token) => token.write_source(&mut out),
                None => return Err("missing `]`".into()),
            }
        }
        Ok(Some(out))
    }

    /// The `[…]` argument parsed as math.
    pub(super) fn optional_math_arg(&mut self) -> Result<Option<String>> {
        let Some(raw) = self.optional_arg()? else {
            return Ok(None);
        };
        translate(&raw, self.depth).map(Some)
    }

    /// One atom, or nothing for what draws nothing.
    pub(super) fn atom(&mut self) -> Result<Option<Piece>> {
        self.nested(Self::atom_inner)
    }

    pub(super) fn atom_inner(&mut self) -> Result<Option<Piece>> {
        let Some(token) = self.next() else {
            return Err("missing atom".into());
        };
        let atom = |s: String| Ok(Some(Piece::Atom(s)));
        match token {
            Token::Open => {
                let rows = self.rows()?;
                self.expect_close()?;
                if rows.len() == 1 && rows[0].len() == 1 && rows[0][0].len() == 1 {
                    return Ok(rows[0][0].first().cloned());
                }
                if rows.len() == 1 && rows[0].len() == 1 && rows[0][0].is_empty() {
                    return atom(r"\u{200B}".into());
                }
                if rows.len() > 1 || rows[0].len() > 1 {
                    return atom(stacked(&rows));
                }
                // A group is one ordinary atom.
                atom(format!("class(\"normal\", {})", join(&rows[0][0])))
            }
            Token::Char(c) if c.is_ascii_digit() || c == '.' && self.next_is_digit() => {
                let mut number = c.to_string();
                while let Some(Token::Char(c)) = self.peek().cloned() {
                    if c.is_ascii_digit() || (c == '.' && self.peek_digit_at(self.pos + 1)) {
                        number.push(c);
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                atom(number)
            }
            Token::Char('~') => atom("#h(0.25em)".into()),
            Token::Char(c) => atom(char_atom(c)),
            Token::Command(name) => self.command(&name),
            Token::Close | Token::Amp | Token::Sup | Token::Sub | Token::Prime | Token::Space => {
                Err(format!("unexpected {}", describe(&token)))
            }
        }
    }

    pub(super) fn next_is_digit(&self) -> bool {
        self.peek_digit_at(self.pos)
    }

    pub(super) fn peek_digit_at(&self, index: usize) -> bool {
        matches!(self.tokens.get(index), Some(Token::Char(c)) if c.is_ascii_digit())
    }

    /// A length written without braces, as `\kern 3mu`.
    pub(super) fn raw_length(&mut self) -> Result<String> {
        self.skip_spaces();
        let mut out = String::new();
        while let Some(Token::Char(c)) = self.peek().cloned() {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                out.push(c);
                self.pos += 1;
                if out.ends_with(|c: char| c.is_ascii_alphabetic())
                    && out.chars().filter(|c| c.is_ascii_alphabetic()).count() == 2
                {
                    break;
                }
            } else {
                break;
            }
        }
        Ok(out)
    }

    /// Text in braces, with text-mode escapes resolved.
    pub(super) fn text_arg(&mut self) -> Result<String> {
        self.skip_spaces();
        match self.next() {
            Some(Token::Open) => {}
            Some(Token::Char(c)) => return Ok(c.to_string()),
            _ => return Err("missing text".into()),
        }
        let mut out = String::new();
        let mut depth = 0;
        loop {
            match self.next() {
                Some(Token::Open) => depth += 1,
                Some(Token::Close) if depth == 0 => break,
                Some(Token::Close) => depth -= 1,
                Some(Token::Char('~')) => out.push('\u{A0}'),
                Some(Token::Char(c)) => out.push(c),
                Some(Token::Space) => out.push(' '),
                Some(Token::Prime) => out.push('’'),
                Some(Token::Command(name)) => match name.as_str() {
                    " " => out.push(' '),
                    "," => out.push('\u{2009}'),
                    ";" | ":" | ">" => out.push('\u{2005}'),
                    "quad" => out.push('\u{2003}'),
                    "qquad" => out.push_str("\u{2003}\u{2003}"),
                    "textbackslash" => out.push('\\'),
                    "textasciitilde" => out.push('~'),
                    "textasciicircum" => out.push('^'),
                    "textendash" => out.push('–'),
                    "textemdash" => out.push('—'),
                    "ldots" | "dots" | "textellipsis" => out.push('…'),
                    "%" | "&" | "#" | "$" | "_" | "{" | "}" => out.push_str(&name),
                    "-" | "/" => {}
                    "textbf" | "textit" | "textrm" | "textup" | "textsf" | "texttt" | "text" | "emph" => {}
                    _ => return Err(format!("unsupported command \\{name} in text")),
                },
                Some(token) => return Err(format!("unexpected {} in text", describe(&token))),
                None => return Err("missing `}`".into()),
            }
        }
        Ok(out.replace("---", "—").replace("--", "–"))
    }
}
