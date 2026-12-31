//! LaTeX tokens.

use super::Result;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Token {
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

impl Token {
    /// Appends the token as LaTeX.
    pub(super) fn write_source(&self, out: &mut String) {
        match self {
            Token::Command(name) => {
                out.push('\\');
                out.push_str(name);
            }
            Token::Char(c) => out.push(*c),
            Token::Open => out.push('{'),
            Token::Close => out.push('}'),
            Token::Sup => out.push('^'),
            Token::Sub => out.push('_'),
            Token::Amp => out.push('&'),
            Token::Prime => out.push('\''),
            Token::Space => out.push(' '),
        }
    }
}

pub(super) fn describe(token: &Token) -> String {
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

pub(super) fn tokenize(latex: &str) -> Result<Vec<Token>> {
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
