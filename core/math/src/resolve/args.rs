//! Argument values: lengths, alignments, delimiters and augments.

use super::Result;
use crate::ir::{Align, Augment, Rel};
use crate::typst::Args;

impl Args<'_> {
    pub(super) fn bool(&self, name: &str) -> Result<Option<bool>> {
        self.named_text(name)
            .map(|text| match text.as_str() {
                "true" => Ok(true),
                "false" => Ok(false),
                other => Err(format!("expected a boolean for `{name}`, found `{other}`")),
            })
            .transpose()
    }

    pub(super) fn rel(&self, name: &str) -> Result<Option<Rel>> {
        self.named_text(name)
            .map(|text| rel(&text).ok_or_else(|| format!("unsupported `{name}`: `{text}`")))
            .transpose()
    }

    pub(super) fn align(&self) -> Result<Option<Align>> {
        self.named_text("align")
            .map(|text| match text.as_str() {
                "left" | "start" => Ok(Align::Start),
                "center" => Ok(Align::Center),
                "right" | "end" => Ok(Align::End),
                other => Err(format!("unsupported alignment `{other}`")),
            })
            .transpose()
    }

    /// A `delim` argument as an opening and closing delimiter.
    pub(super) fn delims(&self, default: &str) -> Result<(Option<char>, Option<char>)> {
        let text = self.named_text("delim").unwrap_or_else(|| default.to_string());
        Ok(match text.as_str() {
            "none" => (None, None),
            "(" => (Some('('), Some(')')),
            "[" => (Some('['), Some(']')),
            "{" => (Some('{'), Some('}')),
            "|" => (Some('|'), Some('|')),
            "||" | "‖" => (Some('‖'), Some('‖')),
            "⟨" | "angle.l" | "chevron.l" => (Some('⟨'), Some('⟩')),
            "[|" | "⟦" => (Some('⟦'), Some('⟧')),
            other => return Err(format!("unsupported delimiter `{other}`")),
        })
    }

    /// `augment: 2` or `augment: (hline: 1, vline: 2)`, as lines.
    pub(super) fn augment(&self) -> Result<Option<Augment>> {
        let Some(text) = self.named_text("augment") else {
            return Ok(None);
        };
        let unsupported = || format!("unsupported augment `{text}`");
        let mut augment = Augment::default();
        if let Ok(column) = text.trim().parse::<usize>() {
            augment.vlines.push(column);
            return Ok(Some(augment));
        }
        let inner = text
            .trim()
            .strip_prefix('(')
            .and_then(|t| t.strip_suffix(')'))
            .ok_or_else(unsupported)?;
        for pair in inner.split(',').filter(|p| !p.trim().is_empty()) {
            let (key, value) = pair.split_once(':').ok_or_else(unsupported)?;
            let value = value.trim().parse().map_err(|_| unsupported())?;
            match key.trim() {
                "hline" => augment.hlines.push(value),
                "vline" => augment.vlines.push(value),
                _ => return Err(unsupported()),
            }
        }
        Ok(Some(augment))
    }
}

/// A length like `1em`, `-0.5em` or `3pt` in em, a point being an eleventh
/// of an em as in Typst's default 11pt text.
pub(super) fn length(text: &str) -> Option<f64> {
    let text = text.trim();
    let (number, unit) = text.split_at(text.find(|c: char| c.is_ascii_alphabetic() || c == '%')?);
    let value: f64 = number.trim().parse().ok()?;
    match unit {
        "em" => Some(value),
        "pt" => Some(value / 11.0),
        "mm" => Some(value * 72.0 / 25.4 / 11.0),
        "cm" => Some(value * 72.0 / 2.54 / 11.0),
        "in" => Some(value * 72.0 / 11.0),
        _ => None,
    }
}

/// A relative length like `150%`, `1em` or `(150% + 1em)`.
fn rel(text: &str) -> Option<Rel> {
    let text = text.trim();
    let text = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')).unwrap_or(text);
    let mut result = Rel { ratio: 0.0, abs: 0.0 };
    for term in text.split('+') {
        let term = term.trim();
        if let Some(percent) = term.strip_suffix('%') {
            result.ratio += percent.trim().parse::<f64>().ok()? / 100.0;
        } else {
            result.abs += length(term)?;
        }
    }
    Some(result)
}
