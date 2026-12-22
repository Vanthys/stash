//! Reading Typst math syntax, for the resolver and the LaTeX writer.

use codex::{Def, ModifierSet, SYM};
use typst_syntax::ast::{self, AstNode, Expr};
use typst_syntax::{SyntaxNode, parse_math};

type Result<T> = std::result::Result<T, String>;

/// The deepest syntax tree to accept, about 25 nested roots. Everything after
/// the parser recurses on it, and overflowing the stack kills the app.
const MAX_TREE_DEPTH: usize = 80;

/// The longest formula to accept, in bytes. `a/b/c/…` nests once per `/`
/// without a limit in the parser, and even dropping the tree recurses.
const MAX_LEN: usize = 10_000;

/// Parses a Typst formula, rejecting syntax errors and deep nesting.
pub(crate) fn parse(typst: &str) -> Result<SyntaxNode> {
    if typst.len() > MAX_LEN {
        return Err("too long".into());
    }
    let root = parse_math(typst);
    let mut stack = vec![(&root, 1)];
    while let Some((node, depth)) = stack.pop() {
        if depth > MAX_TREE_DEPTH {
            return Err("nested too deeply".into());
        }
        stack.extend(node.children().map(|child| (child, depth + 1)));
    }
    let (errors, _) = root.errors_and_warnings();
    if let Some(error) = errors.first() {
        return Err(error.message.to_string());
    }
    Ok(root)
}

/// `arrow.r.long` as (`arrow`, `r.long`).
pub(crate) fn dotted(access: ast::MathFieldAccess) -> (String, String) {
    let mut parts = vec![access.field().as_str().to_string()];
    let mut target = access.target();
    loop {
        match target {
            ast::MathAccess::MathIdent(ident) => {
                parts.push(ident.as_str().to_string());
                break;
            }
            ast::MathAccess::MathFieldAccess(inner) => {
                parts.push(inner.field().as_str().to_string());
                target = inner.target();
            }
        }
    }
    parts.reverse();
    let name = parts.remove(0);
    (name, parts.join("."))
}

pub(crate) fn symbol(name: &str, modifiers: &str) -> Option<&'static str> {
    let Def::Symbol(symbol) = SYM.get(name)?.def else {
        return None;
    };
    symbol.get(ModifierSet::from_raw_dotted(modifiers)).map(|(c, _)| c)
}

/// A call's arguments.
pub(crate) struct Args<'a> {
    items: Vec<ast::MathArg<'a>>,
}

impl<'a> Args<'a> {
    pub(crate) fn of(args: ast::MathArgs<'a>) -> Self {
        Self {
            items: args.arg_items().collect(),
        }
    }

    pub(crate) fn positional(&self) -> Vec<Expr<'a>> {
        self.items
            .iter()
            .filter_map(|item| match item.arg {
                ast::Arg::Pos(expr) => Some(expr),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn pos(&self, i: usize) -> Result<Expr<'a>> {
        self.positional()
            .get(i)
            .copied()
            .ok_or_else(|| format!("missing argument {}", i + 1))
    }

    pub(crate) fn named(&self, name: &str) -> Option<Expr<'a>> {
        self.items.iter().find_map(|item| match item.arg {
            ast::Arg::Named(named) if named.name().as_str() == name => Some(named.expr()),
            _ => None,
        })
    }

    /// A named argument's value as written, without `#` and quotes.
    pub(crate) fn named_text(&self, name: &str) -> Option<String> {
        self.named(name).map(|expr| value_text(expr))
    }

    /// A positional argument as a string, quoted or not.
    pub(crate) fn string(&self, i: usize) -> Result<String> {
        Ok(value_text(self.pos(i)?))
    }

    /// Positional arguments split into rows at `;`.
    pub(crate) fn rows(&self) -> Vec<Vec<Expr<'a>>> {
        let mut rows = vec![vec![]];
        for item in &self.items {
            if let ast::Arg::Pos(expr) = item.arg {
                rows.last_mut().unwrap().push(expr);
            }
            if item.ends_in_semicolon {
                rows.push(vec![]);
            }
        }
        if rows.last().is_some_and(Vec::is_empty) && rows.len() > 1 {
            rows.pop();
        }
        rows
    }
}

pub(crate) fn value_text(expr: Expr) -> String {
    let text = expr.to_untyped().full_text();
    let text = text.trim().trim_start_matches('#');
    text.strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(text)
        .to_string()
}
