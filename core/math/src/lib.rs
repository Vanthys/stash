//! Note math. Formulas are Typst math, laid out on IBM Plex Math by a port of
//! Typst's math layout; LaTeX is translated to Typst first, and Typst back to
//! LaTeX for copying.
//!
//! The layout code is ported from Typst (<https://github.com/typst/typst>),
//! Apache-2.0: see LICENSE-typst. The font is under the SIL Open Font
//! License: see fonts/IBMPlexMath-OFL.txt.

mod font;
mod ir;
mod latex;
mod layout;
mod process;
mod resolve;
mod to_latex;

use layout::{Frame, FrameItem, Point};
use typst_syntax::{SyntaxNode, parse_math};

pub use latex::latex_to_typst;
pub use to_latex::to_latex;

/// A laid out formula, in em of the text size, y down from its top left.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    /// From the top to the baseline.
    pub baseline: f32,
    pub glyphs: Vec<Glyph>,
    pub rects: Vec<Rect>,
    pub lines: Vec<Line>,
}

/// A glyph of IBM Plex Math, its origin on its baseline, scaled by `size`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    pub id: u16,
    pub x: f32,
    pub y: f32,
    pub size: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub thickness: f32,
}

/// A glyph's outline in em, y up: verbs (move, line, quad, cubic, close)
/// and their points' coordinates.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outline {
    pub verbs: Vec<u8>,
    pub points: Vec<f32>,
}

/// Lays out a Typst formula, without its `$` delimiters, in display style or
/// as inline math. Fails on what Typst would reject or this can't draw.
pub fn layout(typst: &str, display: bool) -> Result<Layout, String> {
    let item = resolve::resolve(typst, display)?;
    let frame = layout::layout(&item, display)?;
    Ok(flatten(frame))
}

pub fn glyph_outline(id: u16) -> Outline {
    let (verbs, points) = font::FONT.outline(ttf_parser::GlyphId(id));
    Outline { verbs, points }
}

/// The deepest syntax tree to accept, about 25 nested roots. Everything after
/// the parser recurses on it, and overflowing the stack kills the app.
const MAX_TREE_DEPTH: usize = 80;

/// The longest formula to accept, in bytes. `a/b/c/…` nests once per `/`
/// without a limit in the parser, and even dropping the tree recurses.
const MAX_LEN: usize = 10_000;

/// Parses a Typst formula, rejecting syntax errors and deep nesting.
fn parse(typst: &str) -> Result<SyntaxNode, String> {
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

/// The frame's items, placed, in a box around the frame and any ink that
/// leaves it.
fn flatten(frame: Frame) -> Layout {
    let mut out = Layout {
        width: 0.0,
        height: 0.0,
        baseline: 0.0,
        glyphs: vec![],
        rects: vec![],
        lines: vec![],
    };
    let (width, height, baseline) = (frame.width, frame.height, frame.baseline());
    let mut bounds = Bounds {
        left: 0.0,
        top: 0.0,
        right: width,
        bottom: height,
    };
    walk(&frame, Point::default(), &mut out, &mut bounds);

    let (dx, dy) = (-bounds.left, -bounds.top);
    for glyph in &mut out.glyphs {
        glyph.x += dx as f32;
        glyph.y += dy as f32;
    }
    for rect in &mut out.rects {
        rect.x += dx as f32;
        rect.y += dy as f32;
    }
    for line in &mut out.lines {
        line.x1 += dx as f32;
        line.x2 += dx as f32;
        line.y1 += dy as f32;
        line.y2 += dy as f32;
    }
    out.width = (bounds.right - bounds.left) as f32;
    out.height = (bounds.bottom - bounds.top) as f32;
    out.baseline = (baseline + dy) as f32;
    out
}

struct Bounds {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Bounds {
    fn include(&mut self, x: f64, y: f64) {
        self.left = self.left.min(x);
        self.top = self.top.min(y);
        self.right = self.right.max(x);
        self.bottom = self.bottom.max(y);
    }
}

fn walk(frame: &Frame, offset: Point, out: &mut Layout, bounds: &mut Bounds) {
    for (pos, item) in &frame.items {
        let at = offset + *pos;
        match item {
            FrameItem::Frame(sub) => walk(sub, at, out, bounds),
            FrameItem::Glyphs { size, glyphs } => {
                let (mut x, mut y) = (0.0, 0.0);
                for glyph in glyphs {
                    let gx = at.x + (x + glyph.x_offset) * size;
                    let gy = at.y - (y + glyph.y_offset) * size;
                    if let Some(bbox) = font::FONT.ink(glyph.id) {
                        bounds.include(gx + bbox.0 * size, gy - bbox.3 * size);
                        bounds.include(gx + bbox.2 * size, gy - bbox.1 * size);
                    }
                    out.glyphs.push(Glyph {
                        id: glyph.id.0,
                        x: gx as f32,
                        y: gy as f32,
                        size: *size as f32,
                    });
                    x += glyph.x_advance;
                    y += glyph.y_advance;
                }
            }
            FrameItem::Rect { width, height } => {
                bounds.include(at.x, at.y);
                bounds.include(at.x + width, at.y + height);
                out.rects.push(Rect {
                    x: at.x as f32,
                    y: at.y as f32,
                    width: *width as f32,
                    height: *height as f32,
                });
            }
            FrameItem::Line { delta, thickness } => {
                let end = at + *delta;
                for p in [at, end] {
                    bounds.include(p.x - thickness / 2.0, p.y - thickness / 2.0);
                    bounds.include(p.x + thickness / 2.0, p.y + thickness / 2.0);
                }
                out.lines.push(Line {
                    x1: at.x as f32,
                    y1: at.y as f32,
                    x2: end.x as f32,
                    y2: end.y as f32,
                    thickness: *thickness as f32,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests;
