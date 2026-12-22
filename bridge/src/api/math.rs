//! Note math laid out on IBM Plex Math, for the note renderer to paint.

use flutter_rust_bridge::frb;

/// A laid out formula in em of the text size, y down from its top left.
/// Glyphs are `(x, y, size)` triples with their ids alongside, `x, y` on the
/// glyph's baseline; rects are `(x, y, width, height)`; lines are
/// `(x1, y1, x2, y2, thickness)`.
pub struct MathLayout {
    pub width: f32,
    pub height: f32,
    pub baseline: f32,
    pub glyph_ids: Vec<u16>,
    pub glyphs: Vec<f32>,
    pub rects: Vec<f32>,
    pub lines: Vec<f32>,
}

/// A glyph's outline in em, y up: verbs (0 move, 1 line, 2 quad, 3 cubic,
/// 4 close) and their points' coordinates.
pub struct MathOutline {
    pub verbs: Vec<u8>,
    pub points: Vec<f32>,
}

/// Lays out a formula written in Typst math, or in LaTeX when `latex`.
/// `None` if it doesn't parse or uses what can't be drawn, so the note shows
/// its source.
#[frb(sync)]
pub fn layout_math(source: String, latex: bool, display: bool) -> Option<MathLayout> {
    let typst = if latex {
        stash_math::latex_to_typst(&source).ok()?
    } else {
        source
    };
    let layout = stash_math::layout(&typst, display).ok()?;
    Some(MathLayout {
        width: layout.width,
        height: layout.height,
        baseline: layout.baseline,
        glyph_ids: layout.glyphs.iter().map(|g| g.id).collect(),
        glyphs: layout.glyphs.iter().flat_map(|g| [g.x, g.y, g.size]).collect(),
        rects: layout
            .rects
            .iter()
            .flat_map(|r| [r.x, r.y, r.width, r.height])
            .collect(),
        lines: layout
            .lines
            .iter()
            .flat_map(|l| [l.x1, l.y1, l.x2, l.y2, l.thickness])
            .collect(),
    })
}

#[frb(sync)]
pub fn math_glyph_outline(id: u16) -> MathOutline {
    let outline = stash_math::glyph_outline(id);
    MathOutline {
        verbs: outline.verbs,
        points: outline.points,
    }
}

/// LaTeX for a formula written in Typst math, to copy it as LaTeX. `None`
/// if it doesn't parse or uses code.
#[frb(sync)]
pub fn typst_math_to_latex(typst: String) -> Option<String> {
    stash_math::to_latex(&typst).ok()
}
