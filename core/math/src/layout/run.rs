//! Runs of fragments, aligned rows, multiline formulas and tables, ported
//! from Typst's `run.rs` and `table.rs` (Apache-2.0, see LICENSE-typst).

use super::{Ctx, Fragment, Frame, FrameFragment, FrameItem, GlyphFragment, Point, Result, Run};
use crate::font::FONT;
use crate::ir::{Align, Alternator, Augment, Item, MathSize, Props, Rel, Style};

/// Leading between rows, as Typst's default paragraph leading at 11pt, and
/// in script sizes.
const LEADING: f64 = 0.65;
const TIGHT_LEADING: f64 = 0.25;
/// Augment lines, relative to the font size.
const STROKE_THICKNESS: f64 = 0.05;

/// The fragments side by side on one baseline.
pub fn into_frame(fragments: Run) -> Frame {
    row_into_line_frame(vec![fragments], &[], Alternator::Right, None)
}

#[derive(Default)]
pub struct RowsBuilder {
    pub width: f64,
    pub height: f64,
    pub frames: Vec<(Frame, Point)>,
}

impl RowsBuilder {
    /// The rows in one frame, with the first row's baseline if `aligned`.
    pub fn build(self, aligned: bool) -> Frame {
        let mut frame = Frame::soft(self.width, self.height);
        let mut set_baseline = aligned;
        for (sub, pos) in self.frames {
            if set_baseline && sub.has_baseline() {
                frame.set_baseline(pos.y + sub.baseline());
            }
            set_baseline = false;
            frame.push_frame(pos, sub);
        }
        frame
    }
}

pub fn layout_multiline(rows: &[Vec<Item>], ctx: &mut Ctx, style: Style) -> Result<RowsBuilder> {
    let columns = rows.first().map_or(0, Vec::len);
    if rows.is_empty() || columns == 0 {
        return Ok(RowsBuilder::default());
    }
    let mut widths = vec![0.0f64; columns];
    let mut laid_out = Vec::with_capacity(rows.len());
    for row in rows {
        let cells = layout_aligned_row(row, ctx, style)?;
        for (c, cell) in cells.iter().enumerate() {
            widths[c] = widths[c].max(cell.iter().map(Fragment::width).sum());
        }
        laid_out.push(cells);
    }
    let leading = if style.size >= MathSize::Text {
        LEADING
    } else {
        TIGHT_LEADING
    } * style.font_size();
    let rows = laid_out.into_iter().map(|cells| {
        let height = measure_row(&cells);
        RowLayout {
            cells,
            frame_height: height,
            row_height: None,
        }
    });
    Ok(stack_rows(
        rows,
        &widths,
        Alternator::Right,
        Align::Center,
        leading,
        0.0,
    ))
}

pub fn layout_aligned_row(row: &[Item], ctx: &mut Ctx, style: Style) -> Result<Vec<Run>> {
    let mut cells = Vec::with_capacity(row.len());
    for (c, item) in row.iter().enumerate() {
        let mut fragments = ctx.layout_into_fragments(item, style)?;
        // A (right, left) pair: the left cell's leading space moves right.
        if c % 2 == 0
            && let Some(next) = row.get(c + 1)
            && let Some(spacing) = alignment_lspace(next)
        {
            fragments.push(Fragment::Space(spacing));
        }
        cells.push(fragments);
    }
    Ok(cells)
}

type CellLayout = (Vec<Run>, (f64, f64));

pub struct RowLayout {
    pub cells: Vec<Run>,
    pub frame_height: (f64, f64),
    pub row_height: Option<(f64, f64)>,
}

pub fn stack_rows(
    rows: impl IntoIterator<Item = RowLayout>,
    widths: &[f64],
    alternator: Alternator,
    align: Align,
    leading: f64,
    start_y: f64,
) -> RowsBuilder {
    let (points, total_width) = cumulative_points(widths);
    let has_alignment = !points.is_empty();
    let mut builder = RowsBuilder {
        width: 0.0,
        height: start_y,
        frames: vec![],
    };
    for (i, row) in rows.into_iter().enumerate() {
        let (ascent, descent) = row.row_height.unwrap_or(row.frame_height);
        let sub = row_into_line_frame(row.cells, &points, alternator, Some(row.frame_height));
        if i > 0 {
            builder.height += leading;
        }
        let mut pos = Point::with_y(builder.height + ascent - sub.ascent());
        if !has_alignment {
            pos.x = match align {
                Align::Start => 0.0,
                Align::Center => (total_width - sub.width) / 2.0,
                Align::End => total_width - sub.width,
            };
        }
        builder.width = builder.width.max(sub.width);
        builder.height += ascent + descent;
        builder.frames.push((sub, pos));
    }
    builder
}

pub fn measure_row(cells: &[Run]) -> (f64, f64) {
    cells
        .iter()
        .flatten()
        .map(|f| (f.ascent(), f.descent()))
        .reduce(|(a1, d1), (a2, d2)| (a1.max(a2), d1.max(d2)))
        .unwrap_or_default()
}

fn row_into_line_frame(
    cells: Vec<Run>,
    points: &[f64],
    mut alternator: Alternator,
    height: Option<(f64, f64)>,
) -> Frame {
    let (ascent, descent) = height.unwrap_or_else(|| measure_row(&cells));
    let mut frame = Frame::soft(0.0, ascent + descent);
    frame.set_baseline(ascent);
    let mut previous = 0.0;
    let mut points = points.iter().copied();
    let mut x_end = 0.0;
    for cell in cells {
        let width: f64 = cell.iter().map(Fragment::width).sum();
        let cell_x = if let Some(point) = points.next()
            && let Some(alt) = alternator.next()
        {
            let x = match alt {
                Alternator::Right => point - width,
                _ => previous,
            };
            previous = point;
            x
        } else {
            previous
        };
        let mut x = cell_x;
        for fragment in cell {
            let y = ascent - fragment.ascent();
            let w = fragment.width();
            frame.push_frame(Point::new(x, y), fragment.into_frame());
            x += w;
        }
        x_end = x;
    }
    frame.width = x_end;
    frame
}

fn cumulative_points(widths: &[f64]) -> (Vec<f64>, f64) {
    if widths.len() <= 1 {
        return (vec![], widths.first().copied().unwrap_or_default());
    }
    let mut points = Vec::with_capacity(widths.len());
    let mut sum = 0.0;
    for &w in widths {
        sum += w;
        points.push(sum);
    }
    (points, sum)
}

/// The leading space of an infix operator starting a left-aligned column.
fn alignment_lspace(cell: &Item) -> Option<f64> {
    cell.as_slice().first().and_then(|item| match item {
        Item::Component(comp) if comp.props.align_form_infix => comp.props.lspace.map(|l| l * comp.style.font_size()),
        _ => None,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn layout_table(
    cells: &[Vec<Vec<Item>>],
    gap: (Rel, Rel),
    augment: Option<&Augment>,
    align: Align,
    alternator: Alternator,
    ctx: &mut Ctx,
    style: Style,
    props: &Props,
) -> Result<()> {
    let nrows = cells.len();
    let ncols = cells.first().map_or(0, Vec::len);
    if nrows == 0 || ncols == 0 {
        ctx.push(FrameFragment::new(props, style, Frame::soft(0.0, 0.0)));
        return Ok(());
    }
    let size = style.font_size();
    let (gap_x, gap_y) = (gap.0.abs * size, gap.1.abs * size);
    let thickness = STROKE_THICKNESS * size;
    let hlines: Vec<usize> = augment.map(|a| a.hlines.clone()).unwrap_or_default();
    let vlines: Vec<usize> = augment.map(|a| a.vlines.clone()).unwrap_or_default();

    // Rows are at least as tall as a parenthesis, so matrices line up.
    let (paren_ascent, paren_descent) =
        GlyphFragment::synthetic('(', style.denominator()).map_or((0.0, 0.0), |g| (g.ascent(), g.descent()));

    // Each column's cells: their sub-columns and their height.
    let mut columns: Vec<Vec<CellLayout>> = (0..ncols).map(|_| Vec::with_capacity(nrows)).collect();
    let mut heights = vec![(0.0f64, 0.0f64); nrows];
    for (r, row) in cells.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let sub_columns = layout_aligned_row(cell, ctx, style)?;
            let height = measure_row(&sub_columns);
            heights[r].0 = heights[r].0.max(height.0.max(paren_ascent));
            heights[r].1 = heights[r].1.max(height.1.max(paren_descent));
            columns[c].push((sub_columns, height));
        }
    }

    let mut total_height = heights.iter().map(|(a, d)| a + d).sum::<f64>() + gap_y * (nrows - 1) as f64;
    if hlines.contains(&0) {
        total_height += gap_y;
    }
    if hlines.contains(&nrows) {
        total_height += gap_y;
    }

    let mut frame = Frame::soft(0.0, total_height);
    let vline = |frame: &mut Frame, x: f64| {
        frame.push(
            Point::new(x - thickness / 2.0, 0.0),
            FrameItem::Rect {
                width: thickness,
                height: total_height,
            },
        );
    };
    let mut x = 0.0;
    if vlines.contains(&0) {
        vline(&mut frame, x + gap_x / 2.0);
        x += gap_x;
    }
    for (index, column) in columns.into_iter().enumerate() {
        let sub_count = column.iter().map(|(sub, _)| sub.len()).max().unwrap_or(1);
        let mut sub_widths = vec![0.0f64; sub_count];
        for (sub, _) in &column {
            for (i, run) in sub.iter().enumerate() {
                sub_widths[i] = sub_widths[i].max(run.iter().map(Fragment::width).sum());
            }
        }
        let rows = column.into_iter().enumerate().map(|(r, (cells, height))| RowLayout {
            cells,
            frame_height: height,
            row_height: Some(heights[r]),
        });
        let start_y = if hlines.contains(&0) { gap_y } else { 0.0 };
        let builder = stack_rows(rows, &sub_widths, alternator, align, gap_y, start_y);
        for (cell, pos) in builder.frames {
            frame.push_frame(Point::new(pos.x + x, pos.y), cell);
        }
        x += builder.width;
        if vlines.contains(&(index + 1)) {
            vline(&mut frame, x + gap_x / 2.0);
        }
        x += gap_x;
    }
    let total_width = if vlines.contains(&ncols) { x } else { x - gap_x };

    for line in hlines {
        let y = if line == 0 {
            gap_y / 2.0
        } else {
            heights[..line].iter().map(|(a, d)| a + d).sum::<f64>()
                + gap_y * (line - 1) as f64
                + gap_y / 2.0
                + if hlines_has_top(augment) { gap_y } else { 0.0 }
        };
        frame.push(
            Point::new(0.0, y - thickness / 2.0),
            FrameItem::Rect {
                width: total_width,
                height: thickness,
            },
        );
    }

    frame.width = total_width;
    let axis = FONT.constants.axis_height * size;
    let height = frame.height;
    frame.set_baseline(height / 2.0 + axis);
    ctx.push(FrameFragment::new(props, style, frame));
    Ok(())
}

fn hlines_has_top(augment: Option<&Augment>) -> bool {
    augment.is_some_and(|a| a.hlines.contains(&0))
}
