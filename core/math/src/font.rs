//! IBM Plex Math, embedded, with the parts of its MATH and GSUB tables the
//! layout reads. Lengths are in em.

use std::sync::LazyLock;

use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
use ttf_parser::gsub::SubstitutionSubtable;
use ttf_parser::math::{GlyphConstruction, Kern};
use ttf_parser::{Face, GlyphId, Tag};

static DATA: &[u8] = include_bytes!("../fonts/IBMPlexMath-Regular.otf");

pub static FONT: LazyLock<MathFont> = LazyLock::new(MathFont::load);

pub const SSTY: Tag = Tag::from_bytes(b"ssty");
pub const DTLS: Tag = Tag::from_bytes(b"dtls");
pub const FLAC: Tag = Tag::from_bytes(b"flac");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomRight,
    BottomLeft,
}

impl Corner {
    pub fn inv(self) -> Self {
        match self {
            Self::TopLeft => Self::BottomRight,
            Self::TopRight => Self::BottomLeft,
            Self::BottomRight => Self::TopLeft,
            Self::BottomLeft => Self::TopRight,
        }
    }
}

pub struct MathFont {
    face: Face<'static>,
    upem: f64,
    pub constants: Constants,
    pub space_width: f64,
}

/// The MATH table's constants, in em. Percentages stay ratios.
pub struct Constants {
    pub script_scale: f64,
    pub script_script_scale: f64,
    pub display_operator_min_height: f64,
    pub axis_height: f64,
    pub accent_base_height: f64,
    pub flattened_accent_base_height: f64,
    pub subscript_shift_down: f64,
    pub subscript_top_max: f64,
    pub subscript_baseline_drop_min: f64,
    pub superscript_shift_up: f64,
    pub superscript_shift_up_cramped: f64,
    pub superscript_bottom_min: f64,
    pub superscript_baseline_drop_max: f64,
    pub sub_superscript_gap_min: f64,
    pub superscript_bottom_max_with_subscript: f64,
    pub space_after_script: f64,
    pub upper_limit_gap_min: f64,
    pub upper_limit_baseline_rise_min: f64,
    pub lower_limit_gap_min: f64,
    pub lower_limit_baseline_drop_min: f64,
    pub stack_top_shift_up: f64,
    pub stack_top_display_style_shift_up: f64,
    pub stack_bottom_shift_down: f64,
    pub stack_bottom_display_style_shift_down: f64,
    pub stack_gap_min: f64,
    pub stack_display_style_gap_min: f64,
    pub fraction_numerator_shift_up: f64,
    pub fraction_numerator_display_style_shift_up: f64,
    pub fraction_denominator_shift_down: f64,
    pub fraction_denominator_display_style_shift_down: f64,
    pub fraction_numerator_gap_min: f64,
    pub fraction_num_display_style_gap_min: f64,
    pub fraction_rule_thickness: f64,
    pub fraction_denominator_gap_min: f64,
    pub fraction_denom_display_style_gap_min: f64,
    pub overbar_vertical_gap: f64,
    pub overbar_rule_thickness: f64,
    pub overbar_extra_ascender: f64,
    pub underbar_vertical_gap: f64,
    pub underbar_rule_thickness: f64,
    pub underbar_extra_descender: f64,
    pub radical_vertical_gap: f64,
    pub radical_display_style_vertical_gap: f64,
    pub radical_rule_thickness: f64,
    pub radical_extra_ascender: f64,
    pub radical_kern_before_degree: f64,
    pub radical_kern_after_degree: f64,
    pub radical_degree_bottom_raise: f64,
    pub min_connector_overlap: f64,
}

impl MathFont {
    fn load() -> Self {
        let face = Face::parse(DATA, 0).expect("the bundled math font parses");
        let upem = f64::from(face.units_per_em());
        let em = |v: i16| f64::from(v) / upem;
        let math = face.tables().math.expect("the bundled math font has a MATH table");
        let c = math.constants.expect("the MATH table has constants");
        let variants = math.variants.expect("the MATH table has variants");
        let constants = Constants {
            script_scale: f64::from(c.script_percent_scale_down()) / 100.0,
            script_script_scale: f64::from(c.script_script_percent_scale_down()) / 100.0,
            display_operator_min_height: f64::from(c.display_operator_min_height()) / upem,
            axis_height: em(c.axis_height().value),
            accent_base_height: em(c.accent_base_height().value),
            flattened_accent_base_height: em(c.flattened_accent_base_height().value),
            subscript_shift_down: em(c.subscript_shift_down().value),
            subscript_top_max: em(c.subscript_top_max().value),
            subscript_baseline_drop_min: em(c.subscript_baseline_drop_min().value),
            superscript_shift_up: em(c.superscript_shift_up().value),
            superscript_shift_up_cramped: em(c.superscript_shift_up_cramped().value),
            superscript_bottom_min: em(c.superscript_bottom_min().value),
            superscript_baseline_drop_max: em(c.superscript_baseline_drop_max().value),
            sub_superscript_gap_min: em(c.sub_superscript_gap_min().value),
            superscript_bottom_max_with_subscript: em(c.superscript_bottom_max_with_subscript().value),
            space_after_script: em(c.space_after_script().value),
            upper_limit_gap_min: em(c.upper_limit_gap_min().value),
            upper_limit_baseline_rise_min: em(c.upper_limit_baseline_rise_min().value),
            lower_limit_gap_min: em(c.lower_limit_gap_min().value),
            lower_limit_baseline_drop_min: em(c.lower_limit_baseline_drop_min().value),
            stack_top_shift_up: em(c.stack_top_shift_up().value),
            stack_top_display_style_shift_up: em(c.stack_top_display_style_shift_up().value),
            stack_bottom_shift_down: em(c.stack_bottom_shift_down().value),
            stack_bottom_display_style_shift_down: em(c.stack_bottom_display_style_shift_down().value),
            stack_gap_min: em(c.stack_gap_min().value),
            stack_display_style_gap_min: em(c.stack_display_style_gap_min().value),
            fraction_numerator_shift_up: em(c.fraction_numerator_shift_up().value),
            fraction_numerator_display_style_shift_up: em(c.fraction_numerator_display_style_shift_up().value),
            fraction_denominator_shift_down: em(c.fraction_denominator_shift_down().value),
            fraction_denominator_display_style_shift_down: em(c.fraction_denominator_display_style_shift_down().value),
            fraction_numerator_gap_min: em(c.fraction_numerator_gap_min().value),
            fraction_num_display_style_gap_min: em(c.fraction_num_display_style_gap_min().value),
            fraction_rule_thickness: em(c.fraction_rule_thickness().value),
            fraction_denominator_gap_min: em(c.fraction_denominator_gap_min().value),
            fraction_denom_display_style_gap_min: em(c.fraction_denom_display_style_gap_min().value),
            overbar_vertical_gap: em(c.overbar_vertical_gap().value),
            overbar_rule_thickness: em(c.overbar_rule_thickness().value),
            overbar_extra_ascender: em(c.overbar_extra_ascender().value),
            underbar_vertical_gap: em(c.underbar_vertical_gap().value),
            underbar_rule_thickness: em(c.underbar_rule_thickness().value),
            underbar_extra_descender: em(c.underbar_extra_descender().value),
            radical_vertical_gap: em(c.radical_vertical_gap().value),
            radical_display_style_vertical_gap: em(c.radical_display_style_vertical_gap().value),
            radical_rule_thickness: em(c.radical_rule_thickness().value),
            radical_extra_ascender: em(c.radical_extra_ascender().value),
            radical_kern_before_degree: em(c.radical_kern_before_degree().value),
            radical_kern_after_degree: em(c.radical_kern_after_degree().value),
            radical_degree_bottom_raise: f64::from(c.radical_degree_bottom_raise_percent()) / 100.0,
            min_connector_overlap: f64::from(variants.min_connector_overlap) / upem,
        };
        let space_width = face
            .glyph_index(' ')
            .and_then(|id| face.glyph_hor_advance(id))
            .map_or(0.25, |advance| f64::from(advance) / upem);
        Self {
            face,
            upem,
            constants,
            space_width,
        }
    }

    pub fn to_em(&self, units: impl Into<f64>) -> f64 {
        units.into() / self.upem
    }

    pub fn glyph(&self, c: char) -> Option<GlyphId> {
        self.face.glyph_index(c)
    }

    pub fn advance(&self, id: GlyphId) -> f64 {
        self.face.glyph_hor_advance(id).map_or(0.0, |a| self.to_em(a))
    }

    /// Ascent and descent of the glyph's ink, descent positive below the
    /// baseline.
    pub fn ascent_descent(&self, id: GlyphId) -> Option<(f64, f64)> {
        let bbox = self.face.glyph_bounding_box(id)?;
        Some((self.to_em(bbox.y_max), -self.to_em(bbox.y_min)))
    }

    /// The glyph a variation selector picks for `c`, if the font has one.
    pub fn glyph_variant(&self, c: char, selector: char) -> Option<GlyphId> {
        self.face.glyph_variation_index(c, selector)
    }

    /// The ink's bounding box: left, bottom, right and top, y up.
    pub fn ink(&self, id: GlyphId) -> Option<(f64, f64, f64, f64)> {
        let bbox = self.face.glyph_bounding_box(id)?;
        Some((
            self.to_em(bbox.x_min),
            self.to_em(bbox.y_min),
            self.to_em(bbox.x_max),
            self.to_em(bbox.y_max),
        ))
    }

    /// The ink's width and height.
    pub fn extents(&self, id: GlyphId) -> Option<(f64, f64)> {
        let bbox = self.face.glyph_bounding_box(id)?;
        Some((self.to_em(bbox.x_max - bbox.x_min), self.to_em(bbox.y_max - bbox.y_min)))
    }

    fn glyph_info(&self) -> Option<ttf_parser::math::GlyphInfo<'static>> {
        self.face.tables().math?.glyph_info
    }

    pub fn italics_correction(&self, id: GlyphId) -> f64 {
        self.glyph_info()
            .and_then(|info| info.italic_corrections)
            .and_then(|values| values.get(id))
            .map_or(0.0, |value| self.to_em(value.value))
    }

    pub fn top_accent_attachment(&self, id: GlyphId) -> Option<f64> {
        self.glyph_info()?
            .top_accent_attachments?
            .get(id)
            .map(|value| self.to_em(value.value))
    }

    pub fn is_extended_shape(&self, id: GlyphId) -> bool {
        self.glyph_info()
            .and_then(|info| info.extended_shapes)
            .is_some_and(|coverage| coverage.get(id).is_some())
    }

    /// The math kern at `height` on the glyph's `corner`, zero without one.
    pub fn kern_at_height(&self, id: GlyphId, corner: Corner, height: f64) -> f64 {
        let Some(kerns) = self
            .glyph_info()
            .and_then(|info| info.kern_infos)
            .and_then(|infos| infos.get(id))
        else {
            return 0.0;
        };
        let kern: Option<Kern> = match corner {
            Corner::TopLeft => kerns.top_left,
            Corner::TopRight => kerns.top_right,
            Corner::BottomRight => kerns.bottom_right,
            Corner::BottomLeft => kerns.bottom_left,
        };
        let Some(kern) = kern else { return 0.0 };
        let mut i = 0;
        while i < kern.count() && kern.height(i).is_some_and(|h| height > self.to_em(h.value)) {
            i += 1;
        }
        kern.kern(i).map_or(0.0, |k| self.to_em(k.value))
    }

    pub fn construction(&self, id: GlyphId, axis: Axis) -> Option<GlyphConstruction<'static>> {
        let variants = self.face.tables().math?.variants?;
        match axis {
            Axis::X => variants.horizontal_constructions,
            Axis::Y => variants.vertical_constructions,
        }
        .get(id)
    }

    pub fn has_feature(&self, tag: Tag) -> bool {
        self.face
            .tables()
            .gsub
            .is_some_and(|gsub| gsub.features.find(tag).is_some())
    }

    /// Applies a feature's single and alternate substitutions to one glyph.
    /// `value` picks the alternate, as `ssty=2` does.
    pub fn substitute(&self, id: GlyphId, tag: Tag, value: u16) -> GlyphId {
        let Some(gsub) = self.face.tables().gsub else { return id };
        let Some(feature) = gsub.features.find(tag) else {
            return id;
        };
        let mut id = id;
        for index in feature.lookup_indices {
            let Some(lookup) = gsub.lookups.get(index) else {
                continue;
            };
            for subtable in lookup.subtables.into_iter::<SubstitutionSubtable>() {
                match subtable {
                    SubstitutionSubtable::Single(single) => {
                        if let Some(new) = single_substitute(&single, id) {
                            id = new;
                            break;
                        }
                    }
                    SubstitutionSubtable::Alternate(alternate) => {
                        if let Some(set) = alternate.coverage.get(id).and_then(|i| alternate.alternate_sets.get(i)) {
                            let pick = value.saturating_sub(1).min(set.alternates.len().saturating_sub(1));
                            if let Some(new) = set.alternates.get(pick) {
                                id = new;
                            }
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
        id
    }

    /// The `kern` feature's adjustment between two glyphs of text, in em.
    pub fn kern(&self, left: GlyphId, right: GlyphId) -> f64 {
        let Some(gpos) = self.face.tables().gpos else {
            return 0.0;
        };
        let Some(feature) = gpos.features.find(Tag::from_bytes(b"kern")) else {
            return 0.0;
        };
        for index in feature.lookup_indices {
            let Some(lookup) = gpos.lookups.get(index) else {
                continue;
            };
            for subtable in lookup.subtables.into_iter::<PositioningSubtable>() {
                let PositioningSubtable::Pair(pair) = subtable else {
                    continue;
                };
                let Some(first) = pair.coverage().get(left) else {
                    continue;
                };
                let records = match pair {
                    PairAdjustment::Format1 { sets, .. } => sets.get(first).and_then(|set| set.get(right)),
                    PairAdjustment::Format2 { classes, matrix, .. } => {
                        matrix.get((classes.0.get(left), classes.1.get(right)))
                    }
                };
                if let Some((record, _)) = records {
                    return self.to_em(record.x_advance);
                }
            }
        }
        0.0
    }

    /// The glyph's outline in em, y up, as path verbs and their points.
    pub fn outline(&self, id: GlyphId) -> (Vec<u8>, Vec<f32>) {
        let mut builder = OutlineBuilder {
            scale: (1.0 / self.upem) as f32,
            verbs: vec![],
            points: vec![],
        };
        self.face.outline_glyph(id, &mut builder);
        (builder.verbs, builder.points)
    }
}

fn single_substitute(single: &ttf_parser::gsub::SingleSubstitution, id: GlyphId) -> Option<GlyphId> {
    use ttf_parser::gsub::SingleSubstitution;
    match single {
        SingleSubstitution::Format1 { coverage, delta } => {
            coverage.get(id)?;
            Some(GlyphId((i32::from(id.0) + i32::from(*delta)) as u16))
        }
        SingleSubstitution::Format2 { coverage, substitutes } => substitutes.get(coverage.get(id)?),
    }
}

/// Path verbs for [`MathFont::outline`].
pub const MOVE: u8 = 0;
pub const LINE: u8 = 1;
pub const QUAD: u8 = 2;
pub const CUBIC: u8 = 3;
pub const CLOSE: u8 = 4;

struct OutlineBuilder {
    scale: f32,
    verbs: Vec<u8>,
    points: Vec<f32>,
}

impl OutlineBuilder {
    fn push(&mut self, verb: u8, points: &[f32]) {
        self.verbs.push(verb);
        self.points.extend(points.iter().map(|p| p * self.scale));
    }
}

impl ttf_parser::OutlineBuilder for OutlineBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.push(MOVE, &[x, y]);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push(LINE, &[x, y]);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.push(QUAD, &[x1, y1, x, y]);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.push(CUBIC, &[x1, y1, x2, y2, x, y]);
    }

    fn close(&mut self) {
        self.push(CLOSE, &[]);
    }
}
