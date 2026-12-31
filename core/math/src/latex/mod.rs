//! LaTeX math to Typst math, for the KaTeX subset notes use. Each LaTeX atom
//! becomes one Typst atom; pieces are separated by spaces so letters don't
//! merge into identifiers, and ASCII punctuation is escaped so it keeps its
//! LaTeX meaning (no auto-sized parentheses, no `/` fractions).

use self::output::join_rows;
use self::parser::Parser;
use self::token::{describe, tokenize};

mod command;
mod environment;
mod output;
mod parser;
mod tables;
mod token;

type Result<T> = std::result::Result<T, String>;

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
