//! LaTeX math to Typst math, for the KaTeX subset notes use. Each LaTeX atom
//! becomes one Typst atom; pieces are separated by spaces so letters don't
//! merge into identifiers, and ASCII punctuation is escaped so it keeps its
//! LaTeX meaning (no auto-sized parentheses, no `/` fractions).

type Result<T> = std::result::Result<T, String>;

/// The deepest nesting of lists and atoms, about 25 nested fractions, so
/// parsing can't overflow the stack.
const MAX_DEPTH: usize = 50;

pub fn latex_to_typst(latex: &str) -> Result<String> {
    translate(latex, 0)
}

fn translate(latex: &str, depth: usize) -> Result<String> {
    let tokens = tokenize(latex)?;
    let mut parser = Parser { tokens, pos: 0, depth };
    let rows = parser.rows()?;
    if let Some(token) = parser.peek() {
        return Err(format!("unexpected {}", describe(token)));
    }
    Ok(join_rows(&rows))
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Command(String),
    Char(char),
    Open,
    Close,
    Sup,
    Sub,
    Amp,
    Prime,
    /// Whitespace, which only matters in text.
    Space,
}

fn describe(token: &Token) -> String {
    match token {
        Token::Command(name) => format!("\\{name}"),
        Token::Char(c) => format!("`{c}`"),
        Token::Open => "`{`".into(),
        Token::Close => "`}`".into(),
        Token::Sup => "`^`".into(),
        Token::Sub => "`_`".into(),
        Token::Amp => "`&`".into(),
        Token::Prime => "`'`".into(),
        Token::Space => "space".into(),
    }
}

fn tokenize(latex: &str) -> Result<Vec<Token>> {
    let mut tokens = vec![];
    let mut chars = latex.chars().peekable();
    while let Some(c) = chars.next() {
        tokens.push(match c {
            '\\' => {
                let Some(&next) = chars.peek() else {
                    return Err("trailing `\\`".into());
                };
                chars.next();
                if next.is_ascii_alphabetic() {
                    let mut name = String::from(next);
                    while let Some(&c) = chars.peek() {
                        if !c.is_ascii_alphabetic() {
                            break;
                        }
                        name.push(c);
                        chars.next();
                    }
                    // `\operatorname*` and friends.
                    if chars.peek() == Some(&'*') && matches!(name.as_str(), "operatorname" | "begin" | "end") {
                        chars.next();
                        name.push('*');
                    }
                    Token::Command(name)
                } else {
                    Token::Command(next.to_string())
                }
            }
            '{' => Token::Open,
            '}' => Token::Close,
            '^' => Token::Sup,
            '_' => Token::Sub,
            '&' => Token::Amp,
            '\'' => Token::Prime,
            '%' => {
                // A comment runs to the end of the line.
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
                continue;
            }
            c if c.is_whitespace() => {
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                }
                Token::Space
            }
            '#' | '$' => return Err(format!("unexpected `{c}`")),
            c => Token::Char(c),
        });
    }
    Ok(tokens)
}

/// A piece of Typst output.
#[derive(Debug, Clone)]
enum Piece {
    /// One Typst atom.
    Atom(String),
    /// A string literal, which Typst spaces when spaces touch it.
    Text(String),
}

impl Piece {
    fn text(&self) -> &str {
        match self {
            Piece::Atom(s) | Piece::Text(s) => s,
        }
    }
}

/// The pieces separated by spaces, except around text: a space beside text
/// is drawn, so text only gets an empty escape where it would merge.
fn join(pieces: &[Piece]) -> String {
    let mut out = String::new();
    for (i, piece) in pieces.iter().enumerate() {
        if i > 0 {
            let text = matches!(piece, Piece::Text(_)) || matches!(pieces[i - 1], Piece::Text(_));
            let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
            if !text {
                out.push(' ');
            } else if word(out.chars().last()) && word(piece.text().chars().next()) {
                out.push_str(r"\u{200B}");
            }
        }
        out.push_str(piece.text());
    }
    out
}

/// Content for a function argument; empty content stays an argument.
fn content(pieces: &[Piece]) -> String {
    if pieces.is_empty() {
        r"\u{200B}".into()
    } else {
        join(pieces)
    }
}

type Cells = Vec<Vec<Vec<Piece>>>;

fn join_rows(rows: &Cells) -> String {
    rows.iter()
        .map(|row| row.iter().map(|cell| join(cell)).collect::<Vec<_>>().join(" & "))
        .collect::<Vec<_>>()
        .join(r" \ ")
}

fn rows_content(rows: &Cells) -> String {
    if rows.len() == 1 && rows[0].len() == 1 {
        content(&rows[0][0])
    } else {
        join_rows(rows)
    }
}

/// A character as a Typst atom.
fn char_atom(c: char) -> String {
    match c {
        '-' => "−".into(),
        '*' => "∗".into(),
        // Safe as they are, since pieces are kept apart by spaces.
        c if c.is_ascii_alphanumeric() || matches!(c, '+' | '=' | '!' | ':' | '?' | '<' | '>') => c.to_string(),
        c if c.is_ascii() => format!("\\{c}"),
        c if is_invisible(c) => format!("\\u{{{:X}}}", c as u32),
        c => c.to_string(),
    }
}

fn is_invisible(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}' | '\u{20D0}'..='\u{20FF}' | '\u{200B}'..='\u{200F}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}')
}

fn string_literal(text: &str) -> String {
    let mut out = String::from('"');
    for c in text.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
}

/// What a font command or style switch wraps its content in.
fn style_wrap(name: &str) -> Option<&'static str> {
    Some(match name {
        "mathbf" | "bf" | "bold" | "textbf" => "bold(upright(",
        "boldsymbol" | "bm" | "pmb" => "bold(",
        "mathit" | "it" | "textit" => "italic(",
        "mathrm" | "rm" | "textrm" | "textup" | "textnormal" => "upright(",
        "mathsf" | "sf" | "textsf" => "sans(upright(",
        "mathtt" | "tt" | "texttt" => "mono(upright(",
        "mathcal" | "cal" => "cal(",
        "mathscr" => "scr(",
        "mathfrak" | "frak" => "frak(",
        "mathbb" | "Bbb" => "bb(",
        "displaystyle" => "display(",
        "textstyle" => "inline(",
        "scriptstyle" => "script(",
        "scriptscriptstyle" => "sscript(",
        _ => return None,
    })
}

fn close_wrap(open: &str) -> String {
    ")".repeat(open.matches('(').count())
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).cloned();
        self.pos += 1;
        token
    }

    /// Runs `f` one level deeper.
    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.depth >= MAX_DEPTH {
            return Err("nested too deeply".into());
        }
        self.depth += 1;
        let result = f(self);
        self.depth -= 1;
        result
    }

    fn skip_spaces(&mut self) {
        while self.peek() == Some(&Token::Space) {
            self.pos += 1;
        }
    }

    fn peek_command(&self, name: &str) -> bool {
        matches!(self.peek(), Some(Token::Command(n)) if n == name)
    }

    fn expect_close(&mut self) -> Result<()> {
        match self.next() {
            Some(Token::Close) => Ok(()),
            Some(token) => Err(format!("expected `}}`, found {}", describe(&token))),
            None => Err("missing `}`".into()),
        }
    }

    /// Rows of cells up to a `}`, `\right`, `\middle`, `\end` or the end.
    fn rows(&mut self) -> Result<Cells> {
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
    fn list(&mut self) -> Result<Vec<Piece>> {
        self.nested(Self::list_inner)
    }

    fn list_inner(&mut self) -> Result<Vec<Piece>> {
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
    fn scripts(&mut self, base: Option<Piece>) -> Result<Piece> {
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
    fn arg(&mut self) -> Result<String> {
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
    fn raw_arg(&mut self) -> Result<String> {
        self.skip_spaces();
        match self.next() {
            Some(Token::Open) => {
                let mut out = String::new();
                let mut depth = 0;
                loop {
                    match self.next() {
                        Some(Token::Open) => {
                            depth += 1;
                            out.push('{');
                        }
                        Some(Token::Close) if depth == 0 => break,
                        Some(Token::Close) => {
                            depth -= 1;
                            out.push('}');
                        }
                        Some(Token::Char(c)) => out.push(c),
                        Some(Token::Space) => out.push(' '),
                        Some(Token::Command(name)) => {
                            out.push('\\');
                            out.push_str(&name);
                        }
                        Some(Token::Sup) => out.push('^'),
                        Some(Token::Sub) => out.push('_'),
                        Some(Token::Amp) => out.push('&'),
                        Some(Token::Prime) => out.push('\''),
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
    fn optional_arg(&mut self) -> Result<Option<String>> {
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
                    out.push('{');
                }
                Some(Token::Close) => {
                    depth -= 1;
                    out.push('}');
                }
                Some(Token::Char(c)) => out.push(c),
                Some(Token::Space) => out.push(' '),
                Some(Token::Command(name)) => {
                    out.push('\\');
                    out.push_str(&name);
                }
                Some(Token::Sup) => out.push('^'),
                Some(Token::Sub) => out.push('_'),
                Some(Token::Amp) => out.push('&'),
                Some(Token::Prime) => out.push('\''),
                None => return Err("missing `]`".into()),
            }
        }
        Ok(Some(out))
    }

    /// The `[…]` argument parsed as math.
    fn optional_math_arg(&mut self) -> Result<Option<String>> {
        let Some(raw) = self.optional_arg()? else {
            return Ok(None);
        };
        translate(&raw, self.depth).map(Some)
    }

    /// One atom, or nothing for what draws nothing.
    fn atom(&mut self) -> Result<Option<Piece>> {
        self.nested(Self::atom_inner)
    }

    fn atom_inner(&mut self) -> Result<Option<Piece>> {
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

    fn next_is_digit(&self) -> bool {
        self.peek_digit_at(self.pos)
    }

    fn peek_digit_at(&self, index: usize) -> bool {
        matches!(self.tokens.get(index), Some(Token::Char(c)) if c.is_ascii_digit())
    }

    fn command(&mut self, name: &str) -> Result<Option<Piece>> {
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

    /// A length written without braces, as `\kern 3mu`.
    fn raw_length(&mut self) -> Result<String> {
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
    fn text_arg(&mut self) -> Result<String> {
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

    /// A delimiter after `\left`, `\right`, `\middle` or `\big`; `None` for `.`.
    fn delimiter(&mut self) -> Result<Option<String>> {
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
    fn left_right(&mut self) -> Result<Option<Piece>> {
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

    fn environment(&mut self) -> Result<Option<Piece>> {
        let name = self.raw_arg()?;
        let name = name.trim();
        let columns = if name == "array" || name == "subarray" {
            Some(self.raw_arg()?)
        } else {
            None
        };
        let align_arg = if name.ends_with("matrix*") {
            self.optional_arg()?
        } else {
            None
        };
        if matches!(name, "alignat" | "alignat*" | "alignedat") {
            self.raw_arg()?;
        }
        let rows = self.env_rows()?;
        // `\end{name}`.
        match self.next() {
            Some(Token::Command(end)) if end == "end" || end == "end*" => {
                let end_name = self.raw_arg()?;
                if end_name.trim() != name {
                    return Err(format!("\\begin{{{name}}} ended by \\end{{{}}}", end_name.trim()));
                }
            }
            _ => return Err(format!("missing \\end{{{name}}}")),
        }
        let (rows, hlines) = rows;

        let atom = |s: String| Ok(Some(Piece::Atom(s)));
        let matrix = |delim: &str, align: Option<&str>, augment: Option<String>| {
            let mut out = format!("mat(delim: {delim}");
            if let Some(align) = align {
                out.push_str(&format!(", align: #{align}"));
            }
            if let Some(augment) = augment {
                out.push_str(&format!(", augment: {augment}"));
            }
            for (r, row) in rows.iter().enumerate() {
                for (c, cell) in row.iter().enumerate() {
                    out.push_str(if c == 0 && r > 0 { "; " } else { ", " });
                    out.push_str(&content(cell));
                }
            }
            out.push(')');
            out
        };
        let align_of = |spec: Option<&str>| {
            spec.and_then(|s| s.chars().find(|c| matches!(c, 'l' | 'c' | 'r')))
                .map(|c| match c {
                    'l' => "left",
                    'r' => "right",
                    _ => "center",
                })
        };
        match name {
            "matrix" | "matrix*" | "smallmatrix" => atom(matrix("#none", align_of(align_arg.as_deref()), None)),
            "pmatrix" | "pmatrix*" => atom(matrix("\"(\"", align_of(align_arg.as_deref()), None)),
            "bmatrix" | "bmatrix*" => atom(matrix("\"[\"", align_of(align_arg.as_deref()), None)),
            "Bmatrix" | "Bmatrix*" => atom(matrix("\"{\"", align_of(align_arg.as_deref()), None)),
            "vmatrix" | "vmatrix*" => atom(matrix("\"|\"", align_of(align_arg.as_deref()), None)),
            "Vmatrix" | "Vmatrix*" => atom(matrix("\"||\"", align_of(align_arg.as_deref()), None)),
            "array" | "subarray" => {
                let spec = columns.unwrap_or_default();
                let mut vlines = vec![];
                let mut column = 0;
                for c in spec.chars() {
                    match c {
                        '|' => vlines.push(column),
                        'l' | 'c' | 'r' => column += 1,
                        _ => {}
                    }
                }
                let lines: Vec<String> = hlines
                    .iter()
                    .map(|h| format!("hline: {h}"))
                    .chain(vlines.iter().map(|v| format!("vline: {v}")))
                    .collect();
                let augment = (!lines.is_empty()).then(|| format!("#({})", lines.join(", ")));
                atom(matrix("#none", align_of(Some(&spec)), augment))
            }
            "cases" | "dcases" | "rcases" => {
                let mut out = String::from("cases(");
                if name == "rcases" {
                    out.push_str("reverse: #true, ");
                }
                let cells: Vec<String> = rows
                    .iter()
                    .map(|row| {
                        let cells: Vec<String> = row.iter().map(|cell| join(cell)).collect();
                        let row = cells.join(" & quad ");
                        if name == "dcases" {
                            format!("display({row})")
                        } else {
                            content_or_empty(row)
                        }
                    })
                    .collect();
                out.push_str(&cells.join(", "));
                out.push(')');
                atom(out)
            }
            "aligned" | "align" | "align*" | "split" | "alignat" | "alignat*" | "alignedat" | "eqnarray"
            | "eqnarray*" | "gathered" | "gather" | "gather*" | "equation" | "equation*" | "multline" | "multline*" => {
                if rows.len() == 1 && rows[0].len() == 1 {
                    return Ok(Some(Piece::Atom(content(&rows[0][0]))));
                }
                atom(stacked(&rows))
            }
            _ => Err(format!("unsupported environment `{name}`")),
        }
    }

    /// An environment's rows, with the rows `\hline`s sit above.
    fn env_rows(&mut self) -> Result<(Cells, Vec<usize>)> {
        let mut hlines = vec![];
        let mut rows: Cells = vec![vec![]];
        loop {
            self.skip_spaces();
            while self.peek_command("hline") || self.peek_command("hdashline") {
                self.pos += 1;
                self.skip_spaces();
                hlines.push(rows.len() - 1);
            }
            let cell = self.list()?;
            rows.last_mut().unwrap().push(cell);
            match self.peek() {
                Some(Token::Amp) => self.pos += 1,
                Some(Token::Command(name)) if name == "\\" || name == "cr" => {
                    self.pos += 1;
                    self.optional_arg()?;
                    rows.push(vec![]);
                }
                _ => break,
            }
        }
        if rows.len() > 1 && rows.last().is_some_and(|row| row.len() == 1 && row[0].is_empty()) {
            rows.pop();
        }
        Ok((rows, hlines))
    }
}

/// Rows stacked and centered on the axis, as `aligned` is: an `lr` without
/// delimiters, its ends kept from being taken for delimiters.
fn stacked(rows: &Cells) -> String {
    format!("lr(#h(0em) {} #h(0em))", join_rows(rows))
}

fn content_or_empty(row: String) -> String {
    if row.is_empty() { r"\u{200B}".into() } else { row }
}

fn is_switch(name: &str) -> bool {
    matches!(
        name,
        "displaystyle" | "textstyle" | "scriptstyle" | "scriptscriptstyle" | "bf" | "it" | "rm" | "sf" | "tt" | "cal"
    )
}

fn round(value: f64) -> String {
    let s = format!("{value:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

/// A TeX length in em, a point being a tenth of an em as in 10pt TeX.
fn length_em(raw: &str) -> Option<f64> {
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

fn spacing(name: &str) -> Option<&'static str> {
    Some(match name {
        "," | "thinspace" => "thin",
        ":" | ">" | "medspace" => "med",
        ";" | "thickspace" => "thick",
        "quad" => "quad",
        "qquad" => "wide",
        "enspace" => "#h(0.5em)",
        " " | "space" | "nobreakspace" => "#h(0.25em)",
        "!" | "negthinspace" => "#h(-0.1667em)",
        "negmedspace" => "#h(-0.2222em)",
        "negthickspace" => "#h(-0.2778em)",
        _ => return None,
    })
}

fn accent(name: &str) -> Option<&'static str> {
    Some(match name {
        "hat" | "widehat" => "hat",
        "check" | "widecheck" => "caron",
        "tilde" | "widetilde" => "tilde",
        "acute" => "acute",
        "grave" => "grave",
        "dot" => "dot",
        "ddot" => "dot.double",
        "dddot" => "dot.triple",
        "ddddot" => "dot.quad",
        "breve" => "breve",
        "bar" => "macron",
        "vec" | "overrightarrow" => "arrow",
        "overleftarrow" => "arrow.l",
        "overleftrightarrow" => "arrow.l.r",
        "overrightharpoon" => "harpoon",
        "overleftharpoon" => "harpoon.lt",
        "mathring" => "circle",
        _ => return None,
    })
}

/// The negated form of a relation, for `\not`.
fn negate(relation: &str) -> Option<char> {
    Some(match relation {
        "=" => '≠',
        "<" => '≮',
        ">" => '≯',
        "∈" => '∉',
        "∋" => '∌',
        "≡" => '≢',
        "≤" => '≰',
        "≥" => '≱',
        "∼" => '≁',
        "≃" => '≄',
        "≅" => '≇',
        "≈" => '≉',
        "⊂" => '⊄',
        "⊃" => '⊅',
        "⊆" => '⊈',
        "⊇" => '⊉',
        "∣" => '∤',
        "∥" => '∦',
        "∃" => '∄',
        "≺" => '⊀',
        "≻" => '⊁',
        "⊢" => '⊬',
        "⊨" => '⊭',
        "↔" => '↮',
        "→" => '↛',
        "←" => '↚',
        "⇔" => '⇎',
        "⇒" => '⇏',
        "⇐" => '⇍',
        _ => return None,
    })
}

/// LaTeX operator names and their Typst operators.
const OPERATORS: &[(&str, &str)] = &[
    ("arccos", "arccos"),
    ("arcsin", "arcsin"),
    ("arctan", "arctan"),
    ("arg", "arg"),
    ("cos", "cos"),
    ("cosh", "cosh"),
    ("cot", "cot"),
    ("coth", "coth"),
    ("csc", "csc"),
    ("csch", "csch"),
    ("deg", "deg"),
    ("det", "det"),
    ("dim", "dim"),
    ("exp", "exp"),
    ("gcd", "gcd"),
    ("lcm", "lcm"),
    ("hom", "hom"),
    ("inf", "inf"),
    ("ker", "ker"),
    ("lg", "lg"),
    ("lim", "lim"),
    ("liminf", "liminf"),
    ("limsup", "limsup"),
    ("ln", "ln"),
    ("log", "log"),
    ("max", "max"),
    ("min", "min"),
    ("Pr", "Pr"),
    ("sec", "sec"),
    ("sech", "sech"),
    ("sin", "sin"),
    ("sinh", "sinh"),
    ("sup", "sup"),
    ("tan", "tan"),
    ("tanh", "tanh"),
    ("tg", "tg"),
    ("ctg", "ctg"),
    ("sh", "op(\"sh\")"),
    ("ch", "op(\"ch\")"),
    ("th", "op(\"th\")"),
    ("cotg", "op(\"cotg\")"),
    ("argmax", "op(\"arg max\", limits: #true)"),
    ("argmin", "op(\"arg min\", limits: #true)"),
    ("injlim", "op(\"inj lim\", limits: #true)"),
    ("projlim", "op(\"proj lim\", limits: #true)"),
    ("varliminf", "op(\"lim inf\", limits: #true)"),
    ("varlimsup", "op(\"lim sup\", limits: #true)"),
];

/// A LaTeX symbol command as the characters it draws.
fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        // Escaped characters.
        "{" | "lbrace" => "{",
        "}" | "rbrace" => "}",
        "%" => "%",
        "$" => "$",
        "#" => "#",
        "&" => "&",
        "_" => "_",
        "|" | "Vert" | "lVert" | "rVert" => "‖",
        "vert" | "lvert" | "rvert" => "|",
        "lbrack" => "[",
        "rbrack" => "]",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "llbracket" => "⟦",
        "rrbracket" => "⟧",
        "backslash" => "\\",
        // Lowercase Greek.
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ϵ",
        "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "varkappa" => "ϰ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "omicron" => "ο",
        "pi" => "π",
        "varpi" => "ϖ",
        "rho" => "ρ",
        "varrho" => "ϱ",
        "sigma" => "σ",
        "varsigma" => "ς",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "ϕ",
        "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "digamma" => "ϝ",
        // Uppercase Greek, upright as in LaTeX.
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "varGamma" => "𝛤",
        "varDelta" => "𝛥",
        "varTheta" => "𝛩",
        "varLambda" => "𝛬",
        "varXi" => "𝛯",
        "varPi" => "𝛱",
        "varSigma" => "𝛴",
        "varUpsilon" => "𝛶",
        "varPhi" => "𝛷",
        "varPsi" => "𝛹",
        "varOmega" => "𝛺",
        // Hebrew and letter-like.
        "aleph" => "ℵ",
        "beth" => "ℶ",
        "gimel" => "ℷ",
        "daleth" => "ℸ",
        "hbar" | "hslash" => "ℏ",
        "ell" => "ℓ",
        "wp" => "℘",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "partial" => "∂",
        "infty" => "∞",
        "nabla" => "∇",
        "imath" => "ı",
        "jmath" => "ȷ",
        "eth" => "ð",
        "mho" => "℧",
        "Finv" => "Ⅎ",
        "Game" => "⅁",
        "complement" => "∁",
        "R" | "Reals" | "reals" => "ℝ",
        "N" | "natnums" => "ℕ",
        "Z" => "ℤ",
        "Q" => "ℚ",
        "C" | "cnums" | "Complex" => "ℂ",
        // Binary operators.
        "pm" => "±",
        "mp" => "∓",
        "times" => "×",
        "div" => "÷",
        "cdot" | "cdotp" | "centerdot" => "⋅",
        "ast" => "∗",
        "star" => "⋆",
        "circ" => "∘",
        "bullet" => "∙",
        "oplus" => "⊕",
        "ominus" => "⊖",
        "otimes" => "⊗",
        "oslash" => "⊘",
        "odot" => "⊙",
        "circledast" => "⊛",
        "circledcirc" => "⊚",
        "circleddash" => "⊝",
        "boxplus" => "⊞",
        "boxminus" => "⊟",
        "boxtimes" => "⊠",
        "boxdot" => "⊡",
        "cap" => "∩",
        "cup" => "∪",
        "Cap" => "⋒",
        "Cup" => "⋓",
        "sqcap" => "⊓",
        "sqcup" => "⊔",
        "uplus" => "⊎",
        "wedge" | "land" => "∧",
        "vee" | "lor" => "∨",
        "setminus" | "smallsetminus" => "∖",
        "wr" => "≀",
        "diamond" => "⋄",
        "bigtriangleup" => "△",
        "bigtriangledown" => "▽",
        "triangleleft" => "◃",
        "triangleright" => "▹",
        "lhd" => "⊲",
        "rhd" => "⊳",
        "unlhd" => "⊴",
        "unrhd" => "⊵",
        "amalg" => "⨿",
        "dagger" => "†",
        "ddagger" => "‡",
        "dotplus" => "∔",
        "intercal" => "⊺",
        "barwedge" => "⊼",
        "veebar" => "⊻",
        "ltimes" => "⋉",
        "rtimes" => "⋊",
        "leftthreetimes" => "⋋",
        "rightthreetimes" => "⋌",
        "curlywedge" => "⋏",
        "curlyvee" => "⋎",
        "divideontimes" => "⋇",
        // Relations.
        "lt" => "<",
        "gt" => ">",
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "leqq" => "≦",
        "geqq" => "≧",
        "leqslant" => "⩽",
        "geqslant" => "⩾",
        "ne" | "neq" => "≠",
        "ll" => "≪",
        "gg" => "≫",
        "lll" => "⋘",
        "ggg" => "⋙",
        "lesssim" => "≲",
        "gtrsim" => "≳",
        "lessgtr" => "≶",
        "gtrless" => "≷",
        "equiv" => "≡",
        "sim" => "∼",
        "simeq" => "≃",
        "approx" => "≈",
        "approxeq" => "≊",
        "cong" => "≅",
        "asymp" => "≍",
        "propto" | "varpropto" => "∝",
        "doteq" => "≐",
        "doteqdot" | "Doteq" => "≑",
        "triangleq" => "≜",
        "coloneqq" | "coloneq" => "≔",
        "eqqcolon" | "eqcolon" => "≕",
        "backsim" => "∽",
        "backsimeq" => "⋍",
        "in" | "isin" => "∈",
        "notin" => "∉",
        "ni" | "owns" => "∋",
        "subset" => "⊂",
        "supset" => "⊃",
        "subseteq" => "⊆",
        "supseteq" => "⊇",
        "subsetneq" => "⊊",
        "supsetneq" => "⊋",
        "subseteqq" => "⫅",
        "supseteqq" => "⫆",
        "nsubseteq" => "⊈",
        "nsupseteq" => "⊉",
        "sqsubset" => "⊏",
        "sqsupset" => "⊐",
        "sqsubseteq" => "⊑",
        "sqsupseteq" => "⊒",
        "Subset" => "⋐",
        "Supset" => "⋑",
        "perp" => "⊥",
        "parallel" => "∥",
        "nparallel" => "∦",
        "mid" => "∣",
        "nmid" => "∤",
        "vdash" => "⊢",
        "dashv" => "⊣",
        "vDash" | "models" => "⊨",
        "Vdash" => "⊩",
        "nvdash" => "⊬",
        "nvDash" => "⊭",
        "prec" => "≺",
        "succ" => "≻",
        "preceq" => "⪯",
        "succeq" => "⪰",
        "precsim" => "≾",
        "succsim" => "≿",
        "nless" => "≮",
        "ngtr" => "≯",
        "nleq" => "≰",
        "ngeq" => "≱",
        "nsim" => "≁",
        "ncong" => "≇",
        "lneq" => "⪇",
        "gneq" => "⪈",
        "lneqq" => "≨",
        "gneqq" => "≩",
        "bowtie" | "Join" => "⋈",
        "smile" => "⌣",
        "frown" => "⌢",
        "therefore" => "∴",
        "because" => "∵",
        "between" => "≬",
        "pitchfork" => "⋔",
        "vartriangleleft" => "⊲",
        "vartriangleright" => "⊳",
        "trianglelefteq" => "⊴",
        "trianglerighteq" => "⊵",
        "colon" => ":",
        // Arrows.
        "to" | "rightarrow" => "→",
        "gets" | "leftarrow" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" => "⇒",
        "Leftarrow" => "⇐",
        "Leftrightarrow" => "⇔",
        "longrightarrow" => "⟶",
        "longleftarrow" => "⟵",
        "longleftrightarrow" => "⟷",
        "Longrightarrow" => "⟹",
        "Longleftarrow" => "⟸",
        "Longleftrightarrow" | "iff" => "⟺",
        "implies" => "⟹",
        "impliedby" => "⟸",
        "mapsto" => "↦",
        "longmapsto" => "⟼",
        "hookrightarrow" => "↪",
        "hookleftarrow" => "↩",
        "uparrow" => "↑",
        "downarrow" => "↓",
        "updownarrow" => "↕",
        "Uparrow" => "⇑",
        "Downarrow" => "⇓",
        "Updownarrow" => "⇕",
        "nearrow" => "↗",
        "searrow" => "↘",
        "swarrow" => "↙",
        "nwarrow" => "↖",
        "leadsto" | "rightsquigarrow" => "⇝",
        "leftrightsquigarrow" => "↭",
        "rightharpoonup" => "⇀",
        "rightharpoondown" => "⇁",
        "leftharpoonup" => "↼",
        "leftharpoondown" => "↽",
        "rightleftharpoons" => "⇌",
        "leftrightharpoons" => "⇋",
        "upharpoonleft" => "↿",
        "upharpoonright" | "restriction" => "↾",
        "downharpoonleft" => "⇃",
        "downharpoonright" => "⇂",
        "twoheadrightarrow" => "↠",
        "twoheadleftarrow" => "↞",
        "rightarrowtail" => "↣",
        "leftarrowtail" => "↢",
        "looparrowright" => "↬",
        "looparrowleft" => "↫",
        "curvearrowright" => "↷",
        "curvearrowleft" => "↶",
        "circlearrowright" | "circlearrowleft" => "↻",
        "Rrightarrow" => "⇛",
        "Lleftarrow" => "⇚",
        "rightrightarrows" => "⇉",
        "leftleftarrows" => "⇇",
        "rightleftarrows" => "⇄",
        "leftrightarrows" => "⇆",
        "nrightarrow" => "↛",
        "nleftarrow" => "↚",
        "nRightarrow" => "⇏",
        "nLeftarrow" => "⇍",
        "nleftrightarrow" => "↮",
        "nLeftrightarrow" => "⇎",
        "Lsh" => "↰",
        "Rsh" => "↱",
        // Big operators.
        "sum" => "∑",
        "prod" => "∏",
        "coprod" => "∐",
        "int" | "intop" => "∫",
        "iint" => "∬",
        "iiint" => "∭",
        "iiiint" => "⨌",
        "oint" => "∮",
        "oiint" => "∯",
        "oiiint" => "∰",
        "bigcup" => "⋃",
        "bigcap" => "⋂",
        "bigsqcup" => "⨆",
        "bigvee" => "⋁",
        "bigwedge" => "⋀",
        "bigoplus" => "⨁",
        "bigotimes" => "⨂",
        "bigodot" => "⨀",
        "biguplus" => "⨄",
        // Miscellaneous.
        "forall" => "∀",
        "exists" => "∃",
        "nexists" => "∄",
        "emptyset" => "∅",
        "varnothing" => "⌀",
        "neg" | "lnot" => "¬",
        "top" => "⊤",
        "bot" => "⊥",
        "angle" => "∠",
        "measuredangle" => "∡",
        "sphericalangle" => "∢",
        "triangle" => "△",
        "vartriangle" => "△",
        "triangledown" => "▽",
        "blacktriangle" => "▴",
        "blacktriangledown" => "▾",
        "blacktriangleleft" => "◂",
        "blacktriangleright" => "▸",
        "square" | "Box" => "□",
        "blacksquare" => "■",
        "lozenge" => "◊",
        "blacklozenge" => "⧫",
        "Diamond" => "◊",
        "bigstar" => "★",
        "prime" => "′",
        "backprime" => "‵",
        "degree" => "°",
        "flat" => "♭",
        "natural" => "♮",
        "sharp" => "♯",
        "clubsuit" => "♣",
        "diamondsuit" => "♢",
        "heartsuit" => "♡",
        "spadesuit" => "♠",
        "checkmark" => "✓",
        "maltese" => "✠",
        "dag" => "†",
        "ddag" => "‡",
        "S" | "sect" => "§",
        "P" => "¶",
        "copyright" => "©",
        "pounds" => "£",
        "yen" => "¥",
        "surd" => "√",
        "ldots" | "dots" | "dotsc" | "dotso" | "mathellipsis" | "textellipsis" => "…",
        "cdots" | "dotsb" | "dotsm" | "dotsi" | "cdotsb" => "⋯",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "iddots" | "adots" => "⋰",
        "minuscolon" => "−:",
        "lq" => "‘",
        "rq" => "’",
        _ => return None,
    })
}
