//! Typst's accents and operators.

/// Typst's accent functions.
pub(super) const ACCENTS: &[(&str, char)] = &[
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
pub(super) fn accent_char(text: &str) -> Option<char> {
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
pub(super) const OPERATORS: &[(&str, &str, bool)] = &[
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

pub(super) fn is_default_ignorable(c: char) -> bool {
    matches!(c, '\u{00AD}' | '\u{034F}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}')
}

pub(super) fn is_bottom_accent(c: char) -> bool {
    matches!(c, '\u{0316}'..='\u{0319}' | '\u{031C}'..='\u{0333}' | '\u{0339}'..='\u{033C}' | '\u{0347}'..='\u{0349}'
        | '\u{034D}' | '\u{034E}' | '\u{0353}'..='\u{0356}' | '\u{0359}' | '\u{035A}' | '\u{20E8}' | '\u{20EC}'..='\u{20EF}')
}
