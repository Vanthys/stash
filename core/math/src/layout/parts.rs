//! Fractions, radicals, fences, accents, lines and cancel, ported from
//! Typst's `fraction.rs`, `radical.rs`, `fenced.rs`, `accent.rs`, `line.rs`
//! and `cancel.rs` (Apache-2.0, see LICENSE-typst).

use super::{Ctx, Fragment, Frame, FrameFragment, FrameItem, Point, Result};
use crate::font::{Axis, FONT};
use crate::ir::{FRAC_PADDING, Item, MathSize, Position, Props, Style};

/// Typst's default cancel stroke, 0.5pt, and the 3pt it adds to the line's
/// length, at 11pt text.
const CANCEL_THICKNESS: f64 = 0.5 / 11.0;
const CANCEL_EXTRA: f64 = 3.0 / 11.0;

/// KaTeX's `\boxed`, in em.
const BOX_PADDING: f64 = 0.3;
const BOX_RULE: f64 = 0.04;

pub fn layout_fraction(
    numerator: &Item,
    denominator: &Item,
    line: bool,
    ctx: &mut Ctx,
    style: Style,
    props: &Props,
) -> Result<()> {
    let num = ctx.layout_into_fragment(numerator, style)?.into_frame();
    let denom = ctx.layout_into_fragment(denominator, style)?.into_frame();
    let c = &FONT.constants;
    let size = style.font_size();
    let display = style.size == MathSize::Display;
    let padding = FRAC_PADDING * size;

    let frame = if line {
        let axis = c.axis_height * size;
        let thickness = c.fraction_rule_thickness * size;
        let pick = |display_value: f64, value: f64| if display { display_value } else { value } * size;
        let shift_up = pick(
            c.fraction_numerator_display_style_shift_up,
            c.fraction_numerator_shift_up,
        );
        let shift_down = pick(
            c.fraction_denominator_display_style_shift_down,
            c.fraction_denominator_shift_down,
        );
        let num_min = pick(c.fraction_num_display_style_gap_min, c.fraction_numerator_gap_min);
        let denom_min = pick(c.fraction_denom_display_style_gap_min, c.fraction_denominator_gap_min);

        let num_gap = (shift_up - (axis + thickness / 2.0) - num.descent()).max(num_min);
        let denom_gap = (shift_down + (axis - thickness / 2.0) - denom.ascent()).max(denom_min);

        let line_width = num.width.max(denom.width);
        let width = line_width + 2.0 * padding;
        let height = num.height + num_gap + thickness + denom_gap + denom.height;
        let num_pos = Point::with_x((width - num.width) / 2.0);
        let line_top = Point::new((width - line_width) / 2.0, num.height + num_gap);
        let denom_pos = Point::new((width - denom.width) / 2.0, height - denom.height);
        let baseline = line_top.y + thickness / 2.0 + axis;

        let mut frame = Frame::soft(width, height);
        frame.set_baseline(baseline);
        frame.push_frame(num_pos, num);
        frame.push_frame(denom_pos, denom);
        frame.push(
            line_top,
            FrameItem::Rect {
                width: line_width,
                height: thickness,
            },
        );
        frame
    } else {
        let pick = |display_value: f64, value: f64| if display { display_value } else { value } * size;
        let shift_up = pick(c.stack_top_display_style_shift_up, c.stack_top_shift_up);
        let shift_down = pick(c.stack_bottom_display_style_shift_down, c.stack_bottom_shift_down);
        let gap_min = pick(c.stack_display_style_gap_min, c.stack_gap_min);

        let gap = (shift_up - num.descent()) + (shift_down - denom.ascent());
        let width = num.width.max(denom.width) + 2.0 * padding;
        let height = num.height + gap.max(gap_min) + denom.height;
        let num_pos = Point::with_x((width - num.width) / 2.0);
        let denom_pos = Point::new((width - denom.width) / 2.0, height - denom.height);
        let baseline = num.ascent() + shift_up + (gap_min - gap).max(0.0) / 2.0;

        let mut frame = Frame::soft(width, height);
        frame.set_baseline(baseline);
        frame.push_frame(num_pos, num);
        frame.push_frame(denom_pos, denom);
        frame
    };

    ctx.push(FrameFragment::new(props, style, frame));
    Ok(())
}

/// TeXbook pages 443 and 360; MathML Core's radicals.
pub fn layout_radical(
    radicand: &Item,
    index: Option<&Item>,
    sqrt: &Item,
    ctx: &mut Ctx,
    style: Style,
    props: &Props,
) -> Result<()> {
    let radicand = ctx.layout_into_fragment(radicand, style)?.into_frame();
    let sqrt_style = sqrt.style().unwrap_or(style);
    let c = &FONT.constants;
    let size = sqrt_style.font_size();
    let thickness = c.radical_rule_thickness * size;
    let gap = if sqrt_style.size == MathSize::Display {
        c.radical_display_style_vertical_gap
    } else {
        c.radical_vertical_gap
    } * size;

    sqrt.set_stretch_relative_to(radicand.height + thickness + gap, Axis::Y);
    let sqrt = ctx.layout_into_fragment(sqrt, style)?.into_frame();

    let extra_ascender = c.radical_extra_ascender * size;
    let kern_before = c.radical_kern_before_degree * size;
    let kern_after = c.radical_kern_after_degree * size;
    let raise_factor = c.radical_degree_bottom_raise;
    let line_width = radicand.width;

    let index = index
        .map(|index| ctx.layout_into_fragment(index, style))
        .transpose()?
        .map(Fragment::into_frame);

    // Keep the gap, and share any room left over above and below.
    let gap = gap.max((sqrt.height - thickness - radicand.height + gap) / 2.0);
    let sqrt_ascent = radicand.ascent() + gap + thickness;
    let descent = sqrt.height - sqrt_ascent;
    let inner_ascent = sqrt_ascent + extra_ascender;

    let mut sqrt_offset = 0.0;
    let mut shift_up = 0.0;
    let mut ascent = inner_ascent;
    if let Some(index) = &index {
        sqrt_offset = kern_before + index.width + kern_after;
        shift_up = raise_factor * (inner_ascent - descent) + index.descent();
        ascent = ascent.max(shift_up + index.ascent());
    }

    let sqrt_x = sqrt_offset.max(0.0);
    let radicand_x = sqrt_x + sqrt.width;
    let radicand_y = ascent - radicand.ascent();
    let mut frame = Frame::soft(radicand_x + line_width, ascent + descent);
    frame.set_baseline(ascent);

    if let Some(index) = index {
        let index_x = -sqrt_offset.min(0.0) + kern_before;
        let index_y = ascent - index.ascent() - shift_up;
        frame.push_frame(Point::new(index_x, index_y), index);
    }
    frame.push_frame(Point::new(sqrt_x, radicand_y - gap - thickness), sqrt);
    frame.push(
        Point::new(radicand_x, radicand_y - gap - thickness),
        FrameItem::Rect {
            width: line_width,
            height: thickness,
        },
    );
    frame.push_frame(Point::new(radicand_x, radicand_y), radicand);

    ctx.push(FrameFragment::new(props, style, frame));
    Ok(())
}

pub fn layout_fenced(
    open: Option<&Item>,
    close: Option<&Item>,
    body: &Item,
    balanced: bool,
    ctx: &mut Ctx,
    style: Style,
) -> Result<()> {
    let fragments = ctx.layout_into_fragments(body, style)?;
    let relative_to = fragments
        .iter()
        .map(|f| {
            if balanced {
                let axis = FONT.constants.axis_height * f.font_size().unwrap_or(style.font_size());
                2.0 * (f.ascent() - axis).max(f.descent() + axis)
            } else {
                f.height()
            }
        })
        .fold(0.0, f64::max);

    let mut mid_stretched = false;
    for item in body.as_slice() {
        if item.mid_stretched() == Some(true) {
            mid_stretched = true;
            item.set_stretch_relative_to(relative_to, Axis::Y);
        }
    }

    if let Some(open) = open {
        open.set_stretch_relative_to(relative_to, Axis::Y);
        let open = ctx.layout_into_fragment(open, style)?;
        ctx.push(open);
    }
    let body = if mid_stretched {
        ctx.layout_into_fragments(body, style)?
    } else {
        fragments
    };
    ctx.extend(body);
    if let Some(close) = close {
        close.set_stretch_relative_to(relative_to, Axis::Y);
        let close = ctx.layout_into_fragment(close, style)?;
        ctx.push(close);
    }
    Ok(())
}

pub fn layout_accent(
    base: &Item,
    accent: &Item,
    position: Position,
    exact_frame_width: bool,
    ctx: &mut Ctx,
    style: Style,
    props: &Props,
) -> Result<()> {
    let top = position == Position::Above;
    let base = ctx.layout_into_fragment(base, style)?;
    let size = base.font_size().unwrap_or(style.font_size());
    let base_attach = base.accent_attach();
    let c = &FONT.constants;

    if top && base.ascent() > c.flattened_accent_base_height * size {
        accent.set_flac();
    }
    accent.set_stretch_relative_to(base.width(), Axis::X);
    accent.set_stretch_font_size(size, Axis::X);

    let accent = ctx.layout_into_fragment(accent, style)?;
    let accent_attach = accent.accent_attach().0;
    let accent = accent.into_frame();

    let (width, base_x, accent_x) = {
        let base_attach = if top { base_attach.0 } else { base_attach.1 };
        if !exact_frame_width {
            (base.width(), 0.0, base_attach - accent_attach)
        } else {
            let pre = accent_attach - base_attach;
            let post = (accent.width - accent_attach) - (base.width() - base_attach);
            let width = pre.max(0.0) + base.width() + post.max(0.0);
            if pre < 0.0 {
                (width, 0.0, -pre)
            } else {
                (width, pre, 0.0)
            }
        }
    };

    let (gap, accent_pos, base_pos) = if top {
        // The accent's ink sits above its baseline, so its descent is
        // negative; a very small base would pull it down too far.
        let gap = -accent.descent() - base.ascent().min(c.accent_base_height * size);
        (gap, Point::with_x(accent_x), Point::new(base_x, accent.height + gap))
    } else {
        let gap = -accent.ascent();
        (gap, Point::new(accent_x, base.height() + gap), Point::with_x(base_x))
    };

    let height = accent.height + gap + base.height();
    let baseline = base_pos.y + base.ascent();
    let text_like = !exact_frame_width && base.is_text_like();
    let italics = base.italics_correction();
    let base_ascent = base.base_ascent();
    let base_descent = base.base_descent();

    let mut frame = Frame::soft(width, height);
    frame.set_baseline(baseline);
    frame.push_frame(base_pos, base.into_frame());
    frame.push_frame(accent_pos, accent);

    ctx.push(
        FrameFragment::new(props, style, frame)
            .with_base_ascent(base_ascent)
            .with_base_descent(base_descent)
            .with_italics_correction(italics)
            .with_text_like(text_like)
            .with_accent_attach(base_attach),
    );
    Ok(())
}

pub fn layout_line(base: &Item, position: Position, ctx: &mut Ctx, style: Style, props: &Props) -> Result<()> {
    let content = ctx.layout_into_fragment(base, style)?;
    let size = content.font_size().unwrap_or(style.font_size());
    let c = &FONT.constants;
    let (extra_height, line_top, content_pos, baseline, thickness, line_adjust) = match position {
        Position::Below => {
            let sep = c.underbar_extra_descender * size;
            let thickness = c.underbar_rule_thickness * size;
            let gap = c.underbar_vertical_gap * size;
            (
                sep + thickness + gap,
                content.height() + gap,
                Point::default(),
                content.ascent(),
                thickness,
                -content.italics_correction(),
            )
        }
        Position::Above => {
            let sep = c.overbar_extra_ascender * size;
            let thickness = c.overbar_rule_thickness * size;
            let gap = c.overbar_vertical_gap * size;
            let extra = sep + thickness + gap;
            (
                extra,
                sep,
                Point::with_y(extra),
                content.ascent() + extra,
                thickness,
                0.0,
            )
        }
    };

    let width = content.width();
    let text_like = content.is_text_like();
    let italics = content.italics_correction();
    let mut frame = Frame::soft(width, content.height() + extra_height);
    frame.set_baseline(baseline);
    frame.push_frame(content_pos, content.into_frame());
    frame.push(
        Point::with_y(line_top),
        FrameItem::Rect {
            width: width + line_adjust,
            height: thickness,
        },
    );

    ctx.push(
        FrameFragment::new(props, style, frame)
            .with_italics_correction(italics)
            .with_text_like(text_like),
    );
    Ok(())
}

pub fn layout_cancel(
    base: &Item,
    cross: bool,
    inverted: bool,
    ctx: &mut Ctx,
    style: Style,
    props: &Props,
) -> Result<()> {
    let body = ctx.layout_into_fragment(base, style)?;
    let text_like = body.is_text_like();
    let italics = body.italics_correction();
    let attach = body.accent_attach();
    let mut frame = body.into_frame();

    let (width, height) = (frame.width, frame.height);
    let length = width.hypot(height) + CANCEL_EXTRA * style.font_size();
    let thickness = CANCEL_THICKNESS * style.font_size();
    // A line through the middle along the diagonal, rising to the right
    // unless inverted; a cross draws both.
    let line = |rising: bool| {
        let angle = width.atan2(height);
        let (dx, dy) = (length * angle.sin(), length * angle.cos());
        let dy = if rising { -dy } else { dy };
        let start = Point::new(width / 2.0 - dx / 2.0, height / 2.0 - dy / 2.0);
        (
            start,
            FrameItem::Line {
                delta: Point::new(dx, dy),
                thickness,
            },
        )
    };
    let (start, first) = line(!inverted || cross);
    frame.push(start, first);
    if cross {
        let (start, second) = line(false);
        frame.push(start, second);
    }

    ctx.push(
        FrameFragment::new(props, style, frame)
            .with_italics_correction(italics)
            .with_text_like(text_like)
            .with_accent_attach(attach),
    );
    Ok(())
}

pub fn layout_boxed(base: &Item, ctx: &mut Ctx, style: Style, props: &Props) -> Result<()> {
    let body = ctx.layout_into_fragment(base, style)?;
    let rule = BOX_RULE * style.font_size();
    let inset = BOX_PADDING * style.font_size() + rule;
    let (width, height) = (body.width() + 2.0 * inset, body.height() + 2.0 * inset);

    let mut frame = Frame::soft(width, height);
    frame.set_baseline(body.ascent() + inset);
    frame.push_frame(Point::new(inset, inset), body.into_frame());
    for (x, y, width, height) in [
        (0.0, 0.0, width, rule),
        (0.0, height - rule, width, rule),
        (0.0, 0.0, rule, height),
        (width - rule, 0.0, rule, height),
    ] {
        frame.push(Point::new(x, y), FrameItem::Rect { width, height });
    }
    ctx.push(FrameFragment::new(props, style, frame));
    Ok(())
}

pub fn layout_phantom(
    base: &Item,
    width: bool,
    height: bool,
    ctx: &mut Ctx,
    style: Style,
    props: &Props,
) -> Result<()> {
    let body = ctx.layout_into_fragment(base, style)?;
    let (ascent, descent) = if height {
        (body.ascent(), body.descent())
    } else {
        (0.0, 0.0)
    };
    let mut frame = Frame::soft(if width { body.width() } else { 0.0 }, ascent + descent);
    frame.set_baseline(ascent);
    ctx.push(FrameFragment::new(props, style, frame).with_text_like(body.is_text_like()));
    Ok(())
}
