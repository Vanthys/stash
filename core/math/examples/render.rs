//! Renders formulas to PNG to check the layout by eye:
//! `cargo run -p stash-math --example render -- out.png 'x^2' 'frac(a, b)'`.
//! A formula starting with `latex:` is read as LaTeX.

use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

const SIZE: f32 = 48.0;
const PAD: f32 = 16.0;

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().expect("output path");
    let formulas: Vec<String> = args.collect();
    let layouts: Vec<_> = formulas
        .iter()
        .map(|f| {
            let typst = match f.strip_prefix("latex:") {
                Some(latex) => stash_math::latex_to_typst(latex).unwrap_or_else(|e| panic!("{f}: {e}")),
                None => f.clone(),
            };
            stash_math::layout(&typst, true).unwrap_or_else(|e| panic!("{f}: {e}"))
        })
        .collect();
    let width = layouts.iter().map(|l| l.width).fold(0.0, f32::max) * SIZE + 2.0 * PAD;
    let height: f32 = layouts.iter().map(|l| l.height * SIZE + PAD).sum::<f32>() + PAD;
    let mut pixmap = Pixmap::new(width.ceil() as u32, height.ceil() as u32).unwrap();
    pixmap.fill(tiny_skia::Color::WHITE);

    let mut ink = Paint::default();
    ink.set_color_rgba8(0, 0, 0, 255);
    ink.anti_alias = true;
    let mut guide = Paint::default();
    guide.set_color_rgba8(255, 120, 120, 255);

    let mut top = PAD;
    for layout in &layouts {
        let t = |x: f32, y: f32| (PAD + x * SIZE, top + y * SIZE);
        // The box and baseline, faint.
        let mut pb = PathBuilder::new();
        let (x0, y0) = t(0.0, 0.0);
        let (x1, y1) = t(layout.width, layout.height);
        pb.push_rect(tiny_skia::Rect::from_ltrb(x0, y0, x1, y1).unwrap());
        let (_, yb) = t(0.0, layout.baseline);
        pb.move_to(x0, yb);
        pb.line_to(x1, yb);
        pixmap.stroke_path(
            &pb.finish().unwrap(),
            &guide,
            &Stroke {
                width: 0.5,
                ..Stroke::default()
            },
            Transform::identity(),
            None,
        );

        for glyph in &layout.glyphs {
            let outline = stash_math::glyph_outline(glyph.id);
            let mut pb = PathBuilder::new();
            let mut points = outline.points.chunks(2).map(|p| (p[0], p[1]));
            let mut next = || {
                let (x, y) = points.next().unwrap();
                t(glyph.x + x * glyph.size, glyph.y - y * glyph.size)
            };
            for verb in &outline.verbs {
                match verb {
                    0 => {
                        let (x, y) = next();
                        pb.move_to(x, y)
                    }
                    1 => {
                        let (x, y) = next();
                        pb.line_to(x, y)
                    }
                    2 => {
                        let (a, b) = next();
                        let (x, y) = next();
                        pb.quad_to(a, b, x, y)
                    }
                    3 => {
                        let (a, b) = next();
                        let (c, d) = next();
                        let (x, y) = next();
                        pb.cubic_to(a, b, c, d, x, y)
                    }
                    _ => pb.close(),
                }
            }
            if let Some(path) = pb.finish() {
                pixmap.fill_path(&path, &ink, FillRule::Winding, Transform::identity(), None);
            }
        }
        for rect in &layout.rects {
            let (x, y) = t(rect.x, rect.y);
            if let Some(r) = tiny_skia::Rect::from_xywh(x, y, rect.width * SIZE, rect.height * SIZE) {
                pixmap.fill_rect(r, &ink, Transform::identity(), None);
            }
        }
        for line in &layout.lines {
            let mut pb = PathBuilder::new();
            let (x, y) = t(line.x1, line.y1);
            pb.move_to(x, y);
            let (x, y) = t(line.x2, line.y2);
            pb.line_to(x, y);
            let stroke = Stroke {
                width: line.thickness * SIZE,
                ..Stroke::default()
            };
            pixmap.stroke_path(&pb.finish().unwrap(), &ink, &stroke, Transform::identity(), None);
        }
        top += layout.height * SIZE + PAD;
    }
    pixmap.save_png(out).unwrap();
}
