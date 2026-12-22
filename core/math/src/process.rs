//! Spacing between items, alignment points and line breaks, ported from
//! Typst's `typst-library/src/math/ir/process.rs` and `multiline.rs`
//! (Apache-2.0, see LICENSE-typst).

use unicode_math_class::MathClass;

use crate::ir::{Item, MEDIUM, MathSize, Style, THICK, THIN};

/// An item while resolving, with the line breaks and alignment points that
/// only exist until grouping.
#[derive(Debug)]
// Short-lived while a group is processed, so not boxed.
#[allow(clippy::large_enum_variant)]
pub enum RawItem {
    Item(Item),
    Linebreak,
    Align,
}

impl RawItem {
    fn into_item(self) -> Option<Item> {
        match self {
            Self::Item(item) => Some(item),
            _ => None,
        }
    }
}

pub enum Grouped {
    /// No line breaks: the items, alignment points dropped.
    Flat(Vec<Item>),
    /// Rows split at alignment points.
    Multiline(Vec<Vec<Item>>),
}

/// Spaces `items` and splits them into rows if they hold line breaks, or
/// into columns at alignment points if `split`. `closing` says a closing
/// delimiter follows, `pad` evens out the rows' column counts.
pub fn process_group(items: Vec<RawItem>, style: Style, closing: bool, pad: bool, split: bool) -> Grouped {
    let pre = preprocess(items, closing, false);
    if pre.linebreaks > 0 || (split && pre.has_align) {
        let mut rows = vec![];
        let mut row = vec![];
        for item in pre.items.into_iter().chain([RawItem::Linebreak]) {
            match item {
                RawItem::Linebreak => rows.push(split_at_align(std::mem::take(&mut row), style)),
                other => row.push(other),
            }
        }
        if pad {
            let columns = rows.iter().map(Vec::len).max().unwrap_or_default();
            for row in &mut rows {
                pad_to(row, columns, style);
            }
        }
        Grouped::Multiline(rows)
    } else {
        Grouped::Flat(pre.items.into_iter().filter_map(RawItem::into_item).collect())
    }
}

pub struct TableCell {
    pub sub_columns: Vec<Item>,
}

/// Spaces the items of a matrix cell and splits them at alignment points.
/// Line breaks are dropped.
pub fn process_table_cell(items: Vec<RawItem>, style: Style) -> TableCell {
    let pre = preprocess(items, false, true);
    let sub_columns = if pre.has_align {
        split_at_align(pre.items, style)
    } else {
        vec![Item::group(
            pre.items.into_iter().filter_map(RawItem::into_item).collect(),
            style,
        )]
    };
    TableCell { sub_columns }
}

pub fn pad_to(row: &mut Vec<Item>, length: usize, style: Style) {
    while row.len() < length {
        row.push(Item::group(vec![], style));
    }
}

struct Preprocessed {
    items: Vec<RawItem>,
    has_align: bool,
    linebreaks: usize,
}

fn preprocess(items: Vec<RawItem>, closing: bool, strip_linebreaks: bool) -> Preprocessed {
    let mut resolved: Vec<RawItem> = Vec::with_capacity(items.len());
    let mut last: Option<usize> = None;
    let mut space: Option<Item> = None;
    let mut has_align = false;
    let mut linebreaks = 0;

    for item in items {
        match item {
            RawItem::Item(Item::Space(width)) => {
                if last.is_some() {
                    space = Some(Item::Space(width));
                }
                continue;
            }
            RawItem::Item(Item::Spacing(width, weak)) => {
                last = None;
                space = None;
                if weak {
                    match resolved.last_mut() {
                        None => continue,
                        Some(RawItem::Item(Item::Spacing(previous, true))) => {
                            if *previous < width {
                                *previous = width;
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
                resolved.push(RawItem::Item(Item::Spacing(width, weak)));
                continue;
            }
            RawItem::Align => {
                has_align = true;
                resolved.push(RawItem::Align);
                continue;
            }
            RawItem::Linebreak => {
                if strip_linebreaks {
                    continue;
                }
                linebreaks += 1;
                resolved.push(RawItem::Linebreak);
                space = None;
                last = None;
                continue;
            }
            RawItem::Item(_) => {}
        }

        let mut item = item.into_item().unwrap();

        // `+` and `-` are binary after something they can operate on.
        if item.class() == MathClass::Vary
            && let Some(RawItem::Item(previous)) = last.map(|i| &resolved[i])
            && matches!(
                previous.class(),
                MathClass::Normal | MathClass::Alphabetic | MathClass::Closing | MathClass::Fence
            )
        {
            item.set_class(MathClass::Binary);
        }

        if let Some(i) = last
            && let RawItem::Item(ref mut previous) = resolved[i]
            && let Some(s) = spacing(previous, space.take(), &mut item)
        {
            resolved.insert(i + 1, RawItem::Item(s));
        }
        last = Some(resolved.len());
        resolved.push(RawItem::Item(item));
    }

    if closing
        && let Some(RawItem::Item(item)) = resolved.last_mut()
        && item.rclass() == MathClass::Punctuation
        && item.size().is_none_or(|s| s > MathSize::Script)
    {
        item.set_rspace(THIN);
    } else if let Some(RawItem::Item(Item::Spacing(_, true))) = resolved.last() {
        resolved.pop();
    }

    if !closing && matches!(resolved.last(), Some(RawItem::Linebreak)) {
        resolved.pop();
        linebreaks -= 1;
    }

    Preprocessed {
        items: resolved,
        has_align,
        linebreaks,
    }
}

fn spacing(l: &mut Item, space: Option<Item>, r: &mut Item) -> Option<Item> {
    use MathClass::*;

    let script = |item: &Item| item.size().is_some_and(|s| s <= MathSize::Script);

    match (l.rclass(), r.lclass()) {
        (_, Punctuation) => {}
        (Punctuation, _) if !script(l) => l.set_rspace(THIN),
        (Opening, _) | (_, Closing) => {}
        (Relation, Relation) => {}
        (Relation, _) if !script(l) => l.set_rspace(THICK),
        (_, Relation) if !script(r) => r.set_lspace(THICK),
        (Binary, _) if !script(l) => l.set_rspace(MEDIUM),
        (_, Binary) if !script(r) => r.set_lspace(MEDIUM),
        (Large, Opening | Fence) => {}
        (Large, _) => l.set_rspace(THIN),
        (_, Large) => r.set_lspace(THIN),
        _ if l.is_spaced() || r.is_spaced() => return space,
        _ => {}
    }
    None
}

/// Splits a row into columns at its alignment points. A relation or binary
/// operator that starts an even column is spaced as if the point weren't
/// there.
fn split_at_align(items: Vec<RawItem>, style: Style) -> Vec<Item> {
    let mut columns: Vec<Vec<Item>> = vec![vec![]];
    let mut at_boundary = false;
    for raw in items {
        match raw {
            RawItem::Align => {
                columns.push(vec![]);
                at_boundary = true;
            }
            RawItem::Linebreak => {}
            RawItem::Item(mut item) => {
                if at_boundary {
                    if columns.len().is_multiple_of(2)
                        && matches!(item.class(), MathClass::Relation | MathClass::Binary)
                        && let Item::Component(ref mut comp) = item
                    {
                        comp.props.align_form_infix = true;
                    }
                    at_boundary = false;
                }
                columns.last_mut().unwrap().push(item);
            }
        }
    }
    columns.into_iter().map(|column| Item::group(column, style)).collect()
}
