//! Writing Typst math.

/// A piece of Typst output.
#[derive(Debug, Clone)]
pub(super) enum Piece {
    /// One Typst atom.
    Atom(String),
    /// A string literal, which Typst spaces when spaces touch it.
    Text(String),
}

impl Piece {
    pub(super) fn text(&self) -> &str {
        match self {
            Piece::Atom(s) | Piece::Text(s) => s,
        }
    }
}

/// The pieces separated by spaces, except around text: a space beside text
/// is drawn, so text only gets an empty escape where it would merge.
pub(super) fn join(pieces: &[Piece]) -> String {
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
pub(super) fn content(pieces: &[Piece]) -> String {
    if pieces.is_empty() {
        r"\u{200B}".into()
    } else {
        join(pieces)
    }
}

pub(super) type Cells = Vec<Vec<Vec<Piece>>>;

pub(super) fn join_rows(rows: &Cells) -> String {
    rows.iter()
        .map(|row| row.iter().map(|cell| join(cell)).collect::<Vec<_>>().join(" & "))
        .collect::<Vec<_>>()
        .join(r" \ ")
}

pub(super) fn rows_content(rows: &Cells) -> String {
    if rows.len() == 1 && rows[0].len() == 1 {
        content(&rows[0][0])
    } else {
        join_rows(rows)
    }
}

/// Rows stacked and centered on the axis, as `aligned` is: an `lr` without
/// delimiters, its ends kept from being taken for delimiters.
pub(super) fn stacked(rows: &Cells) -> String {
    format!("lr(#h(0em) {} #h(0em))", join_rows(rows))
}

pub(super) fn content_or_empty(row: String) -> String {
    if row.is_empty() { r"\u{200B}".into() } else { row }
}

/// A character as a Typst atom.
pub(super) fn char_atom(c: char) -> String {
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

pub(super) fn is_invisible(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}' | '\u{20D0}'..='\u{20FF}' | '\u{200B}'..='\u{200F}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}')
}

pub(super) fn string_literal(text: &str) -> String {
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

pub(super) fn round(value: f64) -> String {
    let s = format!("{value:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}
