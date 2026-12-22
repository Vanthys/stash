//! Scripts, limits and primes, ported from Typst's `scripts.rs`
//! (Apache-2.0, see LICENSE-typst).

use super::{Ctx, Fragment, Frame, FrameFragment, GlyphFragment, Point, Result};
use crate::font::{Axis, Corner, FONT};
use crate::ir::{Props, Scripts, Style};

pub fn layout_scripts(item: &Scripts, ctx: &mut Ctx, style: Style, props: &Props) -> Result<()> {
    let layout = |ctx: &mut Ctx, script: &Option<crate::ir::Item>| -> Result<Option<Fragment>> {
        script.as_ref().map(|s| ctx.layout_into_fragment(s, style)).transpose()
    };

    // Limits first: a stretchy base grows to the wider of them.
    let t = layout(ctx, &item.top)?;
    let b = layout(ctx, &item.bottom)?;
    let relative_to = width(&t).max(width(&b));
    item.base.set_stretch_relative_to(relative_to, Axis::X);

    let base = ctx.layout_into_fragment(&item.base, style)?;
    let tl = layout(ctx, &item.top_left)?;
    let tr = layout(ctx, &item.top_right)?;
    let bl = layout(ctx, &item.bottom_left)?;
    let br = layout(ctx, &item.bottom_right)?;

    let base_style = item.base.style().unwrap_or(style);
    layout_attachments(ctx, props, base_style, base, [tl, t, tr, bl, b, br]);
    Ok(())
}

pub fn layout_primes(count: usize, ctx: &mut Ctx, style: Style, props: &Props) {
    let Some(prime) = GlyphFragment::synthetic('′', style) else {
        return;
    };
    let prime = Fragment::from(prime).into_frame();
    let width = prime.width * (count + 1) as f64 / 2.0;
    let mut frame = Frame::soft(width, prime.height);
    frame.set_baseline(prime.ascent());
    for i in 0..count {
        frame.push_frame(Point::new(prime.width * (i as f64 / 2.0), 0.0), prime.clone());
    }
    ctx.push(FrameFragment::new(props, style, frame).with_text_like(true));
}

fn width(f: &Option<Fragment>) -> f64 {
    f.as_ref().map_or(0.0, Fragment::width)
}

fn ascent(f: &Option<Fragment>) -> f64 {
    f.as_ref().map_or(0.0, Fragment::ascent)
}

fn descent(f: &Option<Fragment>) -> f64 {
    f.as_ref().map_or(0.0, Fragment::descent)
}

fn layout_attachments(
    ctx: &mut Ctx,
    props: &Props,
    style: Style,
    base: Fragment,
    [tl, t, tr, bl, b, br]: [Option<Fragment>; 6],
) {
    let size = base.font_size().unwrap_or(style.font_size());
    let cramped = style.cramped;

    let (tx_shift, bx_shift) = if [&tl, &tr, &bl, &br].iter().all(|e| e.is_none()) {
        (0.0, 0.0)
    } else {
        script_shifts(size, cramped, &base, [&tl, &tr, &bl, &br])
    };
    let (t_shift, b_shift) = limit_shifts(size, &base, [&t, &b]);

    let ascent_ = base
        .ascent()
        .max(tx_shift + ascent(&tr))
        .max(tx_shift + ascent(&tl))
        .max(t_shift + ascent(&t));
    let descent_ = base
        .descent()
        .max(bx_shift + descent(&br))
        .max(bx_shift + descent(&bl))
        .max(b_shift + descent(&b));
    let height = ascent_ + descent_;

    let base_y = ascent_ - base.ascent();
    let tx_y = |f: &Fragment| ascent_ - tx_shift - f.ascent();
    let bx_y = |f: &Fragment| ascent_ + bx_shift - f.ascent();
    let t_y = |f: &Fragment| ascent_ - t_shift - f.ascent();
    let b_y = |f: &Fragment| ascent_ + b_shift - f.ascent();

    let ((t_pre, t_post), (b_pre, b_post)) = limit_widths(&base, [&t, &b]);
    let space_after_script = FONT.constants.space_after_script * size;
    let (tl_pre, bl_pre) = pre_script_widths(&base, [&tl, &bl], (tx_shift, bx_shift), space_after_script);
    let ((tr_post, tr_kern), (br_post, br_kern)) =
        post_script_widths(&base, [&tr, &br], (tx_shift, bx_shift), space_after_script);

    let pre = t_pre.max(b_pre).max(tl_pre).max(bl_pre);
    let base_width = base.width();
    let post = t_post.max(b_post).max(tr_post).max(br_post);
    let width = pre + base_width + post;

    let tl_x = pre - tl_pre + space_after_script;
    let bl_x = pre - bl_pre + space_after_script;
    let tr_x = pre + base_width + tr_kern;
    let br_x = pre + base_width + br_kern;
    let t_x = pre - t_pre;
    let b_x = pre - b_pre;

    let mut frame = Frame::soft(width, height);
    frame.set_baseline(ascent_);
    frame.push_frame(Point::new(pre, base_y), base.into_frame());
    let mut place = |f: Option<Fragment>, x: f64, y: &dyn Fn(&Fragment) -> f64| {
        if let Some(f) = f {
            let y = y(&f);
            frame.push_frame(Point::new(x, y), f.into_frame());
        }
    };
    place(tl, tl_x, &tx_y);
    place(bl, bl_x, &bx_y);
    place(tr, tr_x, &tx_y);
    place(br, br_x, &bx_y);
    place(t, t_x, &t_y);
    place(b, b_x, &b_y);

    ctx.push(FrameFragment::new(props, style, frame));
}

fn post_script_widths(
    base: &Fragment,
    [tr, br]: [&Option<Fragment>; 2],
    (tr_shift, br_shift): (f64, f64),
    space_after: f64,
) -> ((f64, f64), (f64, f64)) {
    let tr_values = tr.as_ref().map_or((0.0, 0.0), |tr| {
        let kern = math_kern(base, tr, tr_shift, Corner::TopRight);
        (space_after + tr.width() + kern, kern)
    });
    // The base's width includes its italic correction, which a subscript
    // tucks under.
    let br_values = br.as_ref().map_or((0.0, 0.0), |br| {
        let kern = math_kern(base, br, br_shift, Corner::BottomRight) - base.italics_correction();
        (space_after + br.width() + kern, kern)
    });
    (tr_values, br_values)
}

fn pre_script_widths(
    base: &Fragment,
    [tl, bl]: [&Option<Fragment>; 2],
    (tl_shift, bl_shift): (f64, f64),
    space_before: f64,
) -> (f64, f64) {
    let tl_pre = tl.as_ref().map_or(0.0, |tl| {
        space_before + tl.width() + math_kern(base, tl, tl_shift, Corner::TopLeft)
    });
    let bl_pre = bl.as_ref().map_or(0.0, |bl| {
        space_before + bl.width() + math_kern(base, bl, bl_shift, Corner::BottomLeft)
    });
    (tl_pre, bl_pre)
}

/// How far each limit reaches past the base on the left and the right. The
/// top limit sits half the italic correction right of center, the bottom one
/// as far left.
fn limit_widths(base: &Fragment, [t, b]: [&Option<Fragment>; 2]) -> ((f64, f64), (f64, f64)) {
    let delta = base.italics_correction() / 2.0;
    let t_widths = t.as_ref().map_or((0.0, 0.0), |t| {
        let half = (t.width() - base.width()) / 2.0;
        (half - delta, half + delta)
    });
    let b_widths = b.as_ref().map_or((0.0, 0.0), |b| {
        let half = (b.width() - base.width()) / 2.0;
        (half + delta, half - delta)
    });
    (t_widths, b_widths)
}

fn limit_shifts(size: f64, base: &Fragment, [t, b]: [&Option<Fragment>; 2]) -> (f64, f64) {
    let c = &FONT.constants;
    let t_shift = t.as_ref().map_or(0.0, |t| {
        base.ascent() + (c.upper_limit_baseline_rise_min * size).max(c.upper_limit_gap_min * size + t.descent())
    });
    let b_shift = b.as_ref().map_or(0.0, |b| {
        base.descent() + (c.lower_limit_baseline_drop_min * size).max(c.lower_limit_gap_min * size + b.ascent())
    });
    (t_shift, b_shift)
}

fn script_shifts(size: f64, cramped: bool, base: &Fragment, [tl, tr, bl, br]: [&Option<Fragment>; 4]) -> (f64, f64) {
    let c = &FONT.constants;
    let sup_shift_up = if cramped {
        c.superscript_shift_up_cramped
    } else {
        c.superscript_shift_up
    } * size;
    let sup_bottom_min = c.superscript_bottom_min * size;
    let sup_bottom_max_with_sub = c.superscript_bottom_max_with_subscript * size;
    let sup_drop_max = c.superscript_baseline_drop_max * size;
    let gap_min = c.sub_superscript_gap_min * size;
    let sub_shift_down = c.subscript_shift_down * size;
    let sub_top_max = c.subscript_top_max * size;
    let sub_drop_min = c.subscript_baseline_drop_min * size;

    let mut shift_up = 0.0f64;
    let mut shift_down = 0.0f64;
    let text_like = base.is_text_like();

    if tl.is_some() || tr.is_some() {
        shift_up = shift_up
            .max(sup_shift_up)
            .max(if text_like {
                0.0
            } else {
                base.base_ascent() - sup_drop_max
            })
            .max(sup_bottom_min + descent(tl))
            .max(sup_bottom_min + descent(tr));
    }
    if bl.is_some() || br.is_some() {
        shift_down = shift_down
            .max(sub_shift_down)
            .max(if text_like {
                0.0
            } else {
                base.base_descent() + sub_drop_min
            })
            .max(ascent(bl) - sub_top_max)
            .max(ascent(br) - sub_top_max);
    }

    for (sup, sub) in [(tl, bl), (tr, br)] {
        if let (Some(sup), Some(sub)) = (sup, sub) {
            let sup_bottom = shift_up - sup.descent();
            let sub_top = sub.ascent() - shift_down;
            let gap = sup_bottom - sub_top;
            if gap >= gap_min {
                continue;
            }
            let increase = gap_min - gap;
            let sup_only = (sup_bottom_max_with_sub - sup_bottom).clamp(0.0, increase);
            let rest = (increase - sup_only) / 2.0;
            shift_up += sup_only + rest;
            shift_down += rest;
        }
    }
    (shift_up, shift_down)
}

/// The kern between a base and a script at a corner, from both glyphs' math
/// kern tables: positive moves the script away.
fn math_kern(base: &Fragment, script: &Fragment, shift: f64, corner: Corner) -> f64 {
    let (top, bottom) = match corner {
        Corner::TopLeft | Corner::TopRight => (base.ascent() - shift, shift - script.descent()),
        Corner::BottomLeft | Corner::BottomRight => (script.ascent() - shift, shift - base.descent()),
    };
    let summed = |height| base.kern_at_height(corner, height) + script.kern_at_height(corner.inv(), height);
    summed(top).max(summed(bottom))
}
