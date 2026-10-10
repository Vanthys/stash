//! Turning text into index terms. Deliberately basic: lowercase, split on
//! anything that isn't a letter or digit, fold common Latin diacritics. That
//! also strips markdown punctuation and splits URLs into host/path words for
//! free, so notes and links need no special casing.

/// Terms longer than this are almost always noise (base64, hashes, long
/// URL query strings) — dropping them keeps the index small.
const MAX_TERM_CHARS: usize = 64;

/// Splits `text` into lowercase, diacritic-folded terms, in order, with
/// duplicates kept (callers that need a set dedupe themselves).
pub fn tokenize(text: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut current = String::new();
    let mut current_chars = 0;
    for c in text.chars() {
        if c.is_alphanumeric() {
            for lower in c.to_lowercase() {
                current.push(fold(lower));
            }
            current_chars += 1;
        } else if !current.is_empty() {
            push_term(&mut terms, &mut current, current_chars);
            current_chars = 0;
        }
    }
    if !current.is_empty() {
        push_term(&mut terms, &mut current, current_chars);
    }
    terms
}

fn push_term(terms: &mut Vec<String>, current: &mut String, chars: usize) {
    let term = std::mem::take(current);
    if chars <= MAX_TERM_CHARS {
        terms.push(term);
    }
}

/// Maps an accented Latin letter (already lowercase) to its base letter, so
/// "café" matches "cafe". Covers Latin-1 and the common Latin Extended-A
/// letters; anything else passes through unchanged.
fn fold(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ğ' => 'g',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => 'i',
        'ł' | 'ľ' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ś' | 'š' | 'ş' => 's',
        'ť' | 'ţ' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowercases_and_splits_on_punctuation() {
        assert_eq!(tokenize("Hello, **World**! #notes"), ["hello", "world", "notes"]);
    }

    #[test]
    fn splits_urls_into_host_and_path_words() {
        assert_eq!(
            tokenize("https://docs.rs/tokio/latest"),
            ["https", "docs", "rs", "tokio", "latest"]
        );
    }

    #[test]
    fn folds_diacritics() {
        assert_eq!(tokenize("Café Ångström naïve"), ["cafe", "angstrom", "naive"]);
    }

    #[test]
    fn keeps_non_latin_scripts() {
        assert_eq!(tokenize("日本 привет"), ["日本", "привет"]);
    }

    #[test]
    fn drops_overlong_terms() {
        let long = "a".repeat(MAX_TERM_CHARS + 1);
        assert_eq!(tokenize(&format!("keep {long} this")), ["keep", "this"]);
    }

    #[test]
    fn empty_and_punctuation_only_yield_nothing() {
        assert!(tokenize("").is_empty());
        assert!(tokenize(" -- ** // ").is_empty());
    }
}
