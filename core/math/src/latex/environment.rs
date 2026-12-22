//! `\begin{…} … \end{…}`.

use super::Result;
use super::output::*;
use super::parser::Parser;
use super::token::Token;

impl Parser {
    pub(super) fn environment(&mut self) -> Result<Option<Piece>> {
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
    pub(super) fn env_rows(&mut self) -> Result<(Cells, Vec<usize>)> {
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
