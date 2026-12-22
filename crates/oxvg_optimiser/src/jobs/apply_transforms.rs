use core::ops::Mul;
use std::f64;

use lightningcss::properties::{
    svg::{SVGPaint, StrokeDasharray},
    transform::{Matrix, TransformList},
};
use oxvg_ast::{
    element::Element,
    get_attribute, get_attribute_mut, get_computed_style, get_computed_style_css, has_attribute,
    has_computed_style, is_attribute,
    style::{ComputedStyle, ComputedStyles, Mode},
    visitor::{Context, ContextFlags, PrepareOutcome, Visitor},
};
use oxvg_collections::attribute::{
    Attr, AttrId,
    core_attrs::SVGTransformList,
    inheritable::Inheritable,
    presentation::{LengthPercentage, VectorEffect},
};
use oxvg_path::{Path, command::Data};
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[cfg(feature = "wasm")]
use tsify::Tsify;

use crate::{error::JobsError, utils::used_ids::UsedIds};

use super::remove_deprecated_attrs::AttrStylesheet;

#[cfg_attr(feature = "wasm", derive(Tsify))]
#[cfg_attr(feature = "napi", napi(object))]
#[cfg_attr(feature = "serde", derive(Deserialize, Serialize))]
#[cfg_attr(feature = "jsonschema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
/// Apply transformations of a `transform` attribute to the path data, removing the `transform`
/// in the process.
///
/// # Differences to SVGO
///
/// In SVGO this job cannot be enabled individually; it always runs with `convertPathData`.
///
/// # Correctness
///
/// By default this job should never visually change the document.
///
/// When specifying a precision there may be rounding errors affecting the accuracy of documents.
///
/// # Errors
///
/// Never.
///
/// If this job produces an error or panic, please raise an [issue](https://github.com/noahbald/oxvg/issues)
pub struct ApplyTransforms {
    /// The level of precising at which to round transforms applied to the path data.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub transform_precision: Option<f64>,
    /// Whether or not to apply transforms to paths with a stroke. Defaults to `true`, as in SVGO.
    ///
    /// Transforms are only applied to a stroked path when they neither skew it nor scale it
    /// unevenly, and the stroke width is scaled with them.
    #[cfg_attr(feature = "serde", serde(default = "default_apply_transforms_stroked"))]
    pub apply_transforms_stroked: bool,
}

impl Default for ApplyTransforms {
    fn default() -> Self {
        Self {
            transform_precision: None,
            apply_transforms_stroked: default_apply_transforms_stroked(),
        }
    }
}

pub(crate) const fn default_apply_transforms_stroked() -> bool {
    true
}

impl<'input, 'arena> Visitor<'input, 'arena> for ApplyTransforms {
    type Error = JobsError<'input>;

    fn prepare(
        &self,
        document: Element<'input, 'arena>,
        context: &mut Context<'input, 'arena, '_>,
    ) -> Result<PrepareOutcome, Self::Error> {
        context.query_has_stylesheet(document);
        context.query_has_script(document);
        State {
            options: self,
            attributes_in_stylesheet: AttrStylesheet::extract(
                &context.query_has_stylesheet_result,
            )?,
            used_ids: UsedIds::new(
                document,
                context
                    .flags
                    .contains(ContextFlags::query_has_stylesheet_result),
            ),
        }
        .start_with_context(document, context)?;
        Ok(PrepareOutcome::skip) // work done with `State`
    }
}

struct State<'o, 'input> {
    options: &'o ApplyTransforms,
    used_ids: UsedIds,
    attributes_in_stylesheet: AttrStylesheet<'input>,
}

impl<'input, 'arena> Visitor<'input, 'arena> for State<'_, 'input> {
    type Error = JobsError<'input>;

    fn element(
        &self,
        element: Element<'input, 'arena>,
        context: &mut Context<'input, 'arena, '_>,
    ) -> Result<(), Self::Error> {
        if !has_attribute!(element, D) {
            log::debug!("run: path has no d");
            return Ok(());
        }
        for mut attr in element.attributes().into_iter_mut() {
            if is_attribute!(attr, Id | Style) {
                log::debug!("run: element has id");
                return Ok(());
            }

            let mut references_props = false;
            let mut value = attr.value_mut();
            value.visit_id(|_| references_props = true);
            if references_props {
                log::debug!("run: element id reference");
                return Ok(());
            }

            let mut references_url = false;
            value.visit_url(|url| references_url = references_url || url.starts_with('#'));
            if references_url {
                log::debug!("run: element url reference");
                return Ok(());
            }
        }

        let computed_styles = ComputedStyles::default()
            .with_all(element, &context.query_has_stylesheet_result)
            .map_err(JobsError::ComputedStylesError)?;
        let Some(transform_attr) = get_attribute!(element, Transform) else {
            log::debug!("run: element has no transform");
            return Ok(());
        };
        let Some(transform) = transform_attr.option_ref().filter(|t| !t.0.is_empty()) else {
            log::debug!("run: cannot handle inherit or empty transform");
            return Ok(());
        };
        if let Some((css_transform, Mode::Static)) =
            get_computed_style_css!(computed_styles, Transform(None))
            && (&css_transform)
                .try_into()
                .ok()
                .is_none_or(|css_transform: SVGTransformList| {
                    transform.to_matrix_2d() != css_transform.to_matrix_2d()
                })
        {
            log::debug!("run: another transform is applied to this element");
            return Ok(());
        }
        if self
            .attributes_in_stylesheet
            .contains_qual(&AttrId::Transform)
            || self.used_ids.may_inherit(element)
            || has_reference(&computed_styles)
        {
            log::debug!("run: a selector, a use or a reference depends on the transform");
            return Ok(());
        }
        let stroke = get_computed_style!(computed_styles, Stroke);
        if matches!(
            stroke,
            ComputedStyle::Some((_, Mode::Dynamic)) | ComputedStyle::Unparsed
        ) {
            log::debug!("run: cannot handle dynamic stroke");
            return Ok(());
        }

        let stroke_width = get_computed_style!(computed_styles, StrokeWidth);
        if matches!(
            stroke_width,
            ComputedStyle::Some((_, Mode::Dynamic)) | ComputedStyle::Unparsed
        ) {
            log::debug!("run: cannot handle dynamic stroke_width");
            return Ok(());
        }
        let stroke_width = stroke_width.option().map(|(stroke_width, _)| stroke_width);

        let Some(matrix) = transform_to_slice(transform) else {
            log::debug!("run: cannot handle matrix");
            return Ok(());
        };

        drop(transform_attr);
        if let Some((Inheritable::Defined(stroke), Mode::Static)) = stroke.option()
            && self.options.apply_stroked(
                &matrix,
                &stroke,
                stroke_width,
                element,
                &computed_styles,
                context,
            )
        {
            return Ok(());
        }

        let Some(mut d) = get_attribute_mut!(element, D) else {
            unreachable!();
        };
        apply_matrix_to_path_data(&mut d.0, &matrix);
        log::debug!("new d <- {}", d.0);
        drop(d);
        element.remove_attribute(&AttrId::Transform);
        Ok(())
    }
}

/// Whether a paint, clip or the like applies that may be positioned in the coordinates of the
/// path, also when a rule or an ancestor sets it, or a paint is `inherit`.
fn has_reference(computed_styles: &ComputedStyles) -> bool {
    has_computed_style!(
        computed_styles,
        ClipPath
            | Filter
            | Marker
            | MarkerEnd
            | MarkerMid
            | MarkerStart
            | Mask
            | TransformOrigin
    ) || [
        get_computed_style!(computed_styles, Fill),
        get_computed_style!(computed_styles, Stroke),
    ]
    .iter()
    .any(|paint| {
        matches!(
            paint,
            ComputedStyle::Some((
                Inheritable::Inherited | Inheritable::Defined(SVGPaint::Url { .. }),
                _
            ))
        )
    })
}

impl ApplyTransforms {
    #[allow(clippy::float_cmp, clippy::cast_possible_truncation)]
    fn apply_stroked<'input, 'arena>(
        &self,
        matrix: &[f64; 6],
        stroke: &SVGPaint,
        stroke_width: Option<Inheritable<LengthPercentage>>,
        element: Element<'input, 'arena>,
        computed_styles: &ComputedStyles<'input>,
        context: &Context<'input, 'arena, '_>,
    ) -> bool {
        if matches!(stroke, SVGPaint::None) {
            return false;
        }
        if !self.apply_transforms_stroked {
            log::debug!("apply_stroked: not applying transformed stroke");
            return true;
        }
        if (matrix[0] != matrix[3] || matrix[1] != -matrix[2])
            && (matrix[0] != -matrix[3] || matrix[1] != matrix[2])
        {
            log::debug!("apply_stroked: stroke cannot be applied with disproportional scale/skew");
            return true;
        }

        if let Some(vector_effect) = get_attribute!(element, VectorEffect)
            && matches!(&*vector_effect, VectorEffect::NonScalingStroke)
        {
            return false;
        }

        let mut scale = f64::sqrt((matrix[0] * matrix[0]) + (matrix[1] * matrix[1])); // hypot
        if let Some(transform_precision) = self.transform_precision {
            scale = f64::round(scale * transform_precision) / transform_precision;
        }
        // A rotation, whose sine and cosine are rounded
        if (scale - 1.0).abs() < 1e-6 {
            return false;
        }
        let scale = scale as f32;

        if ComputedStyles::default()
            .with_style(element, &context.query_has_stylesheet_result)
            .map_or(true, |rules| {
                has_computed_style!(rules, StrokeWidth | StrokeDashoffset | StrokeDasharray)
            })
        {
            log::debug!("apply_stroked: a stylesheet would override the scaled attributes");
            return true;
        }
        let dashoffset = get_computed_style!(computed_styles, StrokeDashoffset);
        let dasharray = get_computed_style!(computed_styles, StrokeDasharray);
        if matches!(
            stroke_width,
            Some(Inheritable::Inherited)
        ) || matches!(
            dashoffset,
            ComputedStyle::Some((Inheritable::Inherited, _) | (_, Mode::Dynamic))
                | ComputedStyle::Unparsed
        ) || matches!(
            dasharray,
            ComputedStyle::Some((Inheritable::Inherited, _) | (_, Mode::Dynamic))
                | ComputedStyle::Unparsed
        ) {
            log::debug!("apply_stroked: cannot handle inherit or dynamic dashes");
            return true;
        }

        let stroke_width = match stroke_width {
            Some(Inheritable::Defined(value)) => LengthPercentage(value.0.mul(scale)),
            // NOTE: Default stroke-width value is 1
            _ => LengthPercentage::px(scale),
        };
        element.set_attribute(Attr::StrokeWidth(Inheritable::Defined(stroke_width)));

        // The dashes may be inherited as well; with `pathLength` they don't depend on the scale
        if !has_attribute!(element, PathLength)
            && let Some((Inheritable::Defined(StrokeDasharray::Values(mut dasharray)), _)) =
                dasharray.option()
        {
            for dash in &mut dasharray {
                *dash = dash.clone().mul(scale);
            }
            element.set_attribute(Attr::StrokeDasharray(Inheritable::Defined(
                StrokeDasharray::Values(dasharray),
            )));
            if let Some((Inheritable::Defined(LengthPercentage(dashoffset)), _)) =
                dashoffset.option()
            {
                element.set_attribute(Attr::StrokeDashoffset(Inheritable::Defined(
                    LengthPercentage(dashoffset.mul(scale)),
                )));
            }
        }

        false
    }
}

fn transform_to_slice(transform: &SVGTransformList) -> Option<[f64; 6]> {
    let css_transform: TransformList = transform.clone().into();
    let matrix = css_transform.to_matrix()?.to_matrix2d()?;
    Some(matrix32_to_slice(&matrix))
}

fn matrix32_to_slice(matrix: &Matrix<f32>) -> [f64; 6] {
    [
        f64::from(matrix.a),
        f64::from(matrix.b),
        f64::from(matrix.c),
        f64::from(matrix.d),
        f64::from(matrix.e),
        f64::from(matrix.f),
    ]
}

#[allow(clippy::too_many_lines)]
fn apply_matrix_to_path_data(path_data: &mut Path, matrix: &[f64; 6]) {
    log::debug!("applying matrix: {matrix:?}");
    let mut start = [0.0; 2];
    let mut cursor = [0.0; 2];
    if let Some(data) = path_data.0.get_mut(0)
        && let Data::MoveBy(args) = data
    {
        *data = Data::MoveTo(*args);
    }

    path_data.0.iter_mut().for_each(|data| {
        if let Data::Implicit(_) = data {
            *data = data.as_explicit().clone();
        }
        match data {
            Data::HorizontalLineTo(args) => *data = Data::LineTo([args[0], cursor[1]]),
            Data::HorizontalLineBy(args) => *data = Data::LineBy([args[0], 0.0]),
            Data::VerticalLineTo(args) => *data = Data::LineTo([cursor[0], args[0]]),
            Data::VerticalLineBy(args) => *data = Data::LineBy([0.0, args[0]]),
            _ => {}
        }
        match data {
            Data::MoveTo(args) => {
                cursor[0] = args[0];
                cursor[1] = args[1];
                start[0] = cursor[0];
                start[1] = cursor[1];
                *args = transform_absolute_point(matrix, args[0], args[1]);
            }
            Data::MoveBy(args) => {
                cursor[0] += args[0];
                cursor[1] += args[1];
                start[0] = cursor[0];
                start[1] = cursor[1];
                *args = transform_relative_point(matrix, args[0], args[1]);
            }
            Data::LineTo(args) | Data::SmoothQuadraticBezierTo(args) => {
                cursor[0] = args[0];
                cursor[1] = args[1];
                *args = transform_absolute_point(matrix, args[0], args[1]);
            }
            Data::LineBy(args) | Data::SmoothQuadraticBezierBy(args) => {
                cursor[0] += args[0];
                cursor[1] += args[1];
                *args = transform_relative_point(matrix, args[0], args[1]);
            }
            Data::CubicBezierTo(args) => {
                cursor[0] = args[4];
                cursor[1] = args[5];
                let p1 = transform_absolute_point(matrix, args[0], args[1]);
                let p2 = transform_absolute_point(matrix, args[2], args[3]);
                let p = transform_absolute_point(matrix, args[4], args[5]);
                *args = [p1[0], p1[1], p2[0], p2[1], p[0], p[1]];
            }
            Data::CubicBezierBy(args) => {
                cursor[0] += args[4];
                cursor[1] += args[5];
                let p1 = transform_relative_point(matrix, args[0], args[1]);
                let p2 = transform_relative_point(matrix, args[2], args[3]);
                let p = transform_relative_point(matrix, args[4], args[5]);
                *args = [p1[0], p1[1], p2[0], p2[1], p[0], p[1]];
            }
            Data::SmoothBezierTo(args) | Data::QuadraticBezierTo(args) => {
                cursor[0] = args[2];
                cursor[1] = args[3];
                let p1 = transform_absolute_point(matrix, args[0], args[1]);
                let p = transform_absolute_point(matrix, args[2], args[3]);
                *args = [p1[0], p1[1], p[0], p[1]];
            }
            Data::SmoothBezierBy(args) | Data::QuadraticBezierBy(args) => {
                cursor[0] += args[2];
                cursor[1] += args[3];
                let p1 = transform_relative_point(matrix, args[0], args[1]);
                let p = transform_relative_point(matrix, args[2], args[3]);
                *args = [p1[0], p1[1], p[0], p[1]];
            }
            Data::ArcTo(args) => {
                transform_arc(cursor, args, matrix);
                cursor[0] = args[5];
                cursor[1] = args[6];
                if f64::abs(args[2]) > 80.0 {
                    args.swap(0, 1);
                    args[2] += if args[2] > 0.0 { -90.0 } else { 90.0 };
                }
                let p = transform_absolute_point(matrix, args[5], args[6]);
                args[5] = p[0];
                args[6] = p[1];
            }
            Data::ArcBy(args) => {
                transform_arc([0.0; 2], args, matrix);
                cursor[0] += args[5];
                cursor[1] += args[6];
                if f64::abs(args[2]) > 80.0 {
                    args.swap(0, 1);
                    args[2] += if args[2] > 0.0 { -90.0 } else { 90.0 };
                }
                let p = transform_relative_point(matrix, args[5], args[6]);
                args[5] = p[0];
                args[6] = p[1];
            }
            Data::ClosePath => {
                cursor[0] = start[0];
                cursor[1] = start[1];
            }
            Data::HorizontalLineBy(_)
            | Data::HorizontalLineTo(_)
            | Data::VerticalLineBy(_)
            | Data::VerticalLineTo(_)
            | Data::Implicit(_) => {
                unreachable!("Reached destroyed command type")
            }
        }
    });
}

fn transform_absolute_point(matrix: &[f64; 6], x: f64, y: f64) -> [f64; 2] {
    [
        matrix[0] * x + matrix[2] * y + matrix[4],
        matrix[1] * x + matrix[3] * y + matrix[5],
    ]
}

fn transform_relative_point(matrix: &[f64; 6], x: f64, y: f64) -> [f64; 2] {
    [matrix[0] * x + matrix[2] * y, matrix[1] * x + matrix[3] * y]
}

fn transform_arc(cursor: [f64; 2], args: &mut [f64; 7], matrix: &[f64; 6]) {
    let x = args[5] - cursor[0];
    let y = args[6] - cursor[1];
    let [a, b, cos, sin] = rotated_ellipse(args, [x, y]);
    if a == 0.0 || b == 0.0 {
        // It's drawn as a line
        args[..3].fill(0.0);
        return;
    }

    let ellipse = [a * cos, a * sin, -b * sin, b * cos, 0.0, 0.0];
    let new_matrix = multiply_transform_matrices(matrix, ellipse);
    let last_col = new_matrix[2] * new_matrix[2] + new_matrix[3] * new_matrix[3];
    let square_sum = new_matrix[0] * new_matrix[0] + new_matrix[1] * new_matrix[1] + last_col;
    let root = f64::hypot(new_matrix[0] - new_matrix[3], new_matrix[1] + new_matrix[2])
        * f64::hypot(new_matrix[0] + new_matrix[3], new_matrix[1] - new_matrix[2]);

    if root == 0.0 {
        args[0] = f64::sqrt(square_sum / 2.0);
        args[1] = args[0];
        args[2] = 0.0;
    } else {
        let major_axis_square = f64::midpoint(square_sum, root);
        let minor_axis_square = (square_sum - root) / 2.0;
        let major = f64::abs(major_axis_square - last_col) > 1e-6;
        let sub = if major {
            major_axis_square
        } else {
            minor_axis_square
        } - last_col;
        let rows_sum = new_matrix[0] * new_matrix[2] + new_matrix[1] * new_matrix[3];
        let term_1 = new_matrix[0] * sub + new_matrix[2] * rows_sum;
        let term_2 = new_matrix[1] * sub + new_matrix[3] * rows_sum;
        let term = if major { term_1 } else { term_2 };
        args[0] = major_axis_square.sqrt();
        args[1] = minor_axis_square.sqrt();
        let term_sign = if (major && term_2 < 0.0) || (!major && term_1 > 0.0) {
            -1.0
        } else {
            1.0
        };
        args[2] = (term_sign * f64::acos(term / f64::hypot(term_1, term_2)) * 180.0)
            / std::f64::consts::PI;
    }

    // A reflection turns the direction of the arc
    if matrix[0] * matrix[3] < matrix[1] * matrix[2] {
        args[4] = 1.0 - args[4];
    }
}

fn rotated_ellipse(args: &mut [f64; 7], point: [f64; 2]) -> [f64; 4] {
    let rotation = (args[2] * std::f64::consts::PI) / 180.0;
    let cos = f64::cos(rotation);
    let sin = f64::sin(rotation);

    let mut a = args[0];
    let mut b = args[1];
    if a > 0.0 && b > 0.0 {
        let h = (point[0] * cos + point[1] * sin).powi(2) / (4.0 * a * a)
            + (point[1] * cos - point[0] * sin).powi(2) / (4.0 * b * b);
        if h > 1.0 {
            let h = h.sqrt();
            a *= h;
            b *= h;
        }
    }
    [a, b, cos, sin]
}

fn multiply_transform_matrices(matrix: &[f64; 6], ellipse: [f64; 6]) -> [f64; 6] {
    [
        matrix[0] * ellipse[0] + matrix[2] * ellipse[1],
        matrix[1] * ellipse[0] + matrix[3] * ellipse[1],
        matrix[0] * ellipse[2] + matrix[2] * ellipse[3],
        matrix[1] * ellipse[2] + matrix[3] * ellipse[3],
        matrix[0] * ellipse[4] + matrix[2] * ellipse[5] + matrix[4],
        matrix[1] * ellipse[4] + matrix[3] * ellipse[5] + matrix[5],
    ]
}

#[test]
#[allow(clippy::too_many_lines)]
fn apply_transforms() -> anyhow::Result<()> {
    use crate::test_config;

    insta::assert_snapshot!(test_config(
        r#"{ "applyTransforms": {}, "convertPathData": {} }"#,
        Some(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
    <path transform="translate(100,0)" d="M0,0 V100 L 70,50 z M70,50 L140,0 V100 z"/>
    <path transform="" d="M0,0 V100 L 70,50 z M70,50 L140,0 V100 z"/>
    <path fill="red" transform="rotate(15) scale(.5) skewX(5) translate(200,100)" d="M100,200 300,400 H100 V300 C100,100 250,100 250,200 S400,300 400,200 Q400,50 600,300 T1000,300 z"/>
    <path fill="red" stroke="red" transform="rotate(15) scale(.5) skewX(5) translate(200,100)" d="M100,200 300,400 H100 V300 C100,100 250,100 250,200 S400,300 400,200 Q400,50 600,300 T1000,300 z"/>
    <path fill="red" stroke="red" transform="rotate(15) scale(.5) skewX(5) translate(200,100)" d="M100,200 300,400 H100 V300 C100,100 250,100 250,200 S400,300 400,200 Q400,50 600,300 T1000,300 a150,150 0 1,0 150,-150 z"/>
    <path fill="red" stroke="red" transform="rotate(15) scale(.5) translate(200,100)" d="M100,200 300,400 H100 V300 C100,100 250,100 250,200 S400,300 400,200 Q400,50 600,300 T1000,300 z"/>
    <path fill="red" stroke="red" transform="rotate(15) scale(1.5) translate(200,100)" d="M100,200 300,400 H100 V300 C100,100 250,100 250,200 S400,300 400,200 Q400,50 600,300 T1000,300 z"/>
    <path fill="red" stroke="red" transform="rotate(15) scale(0.33) translate(200,100)" d="M100,200 300,400 H100 V300 C100,100 250,100 250,200 S400,300 400,200 Q400,50 600,300 T1000,300 z"/>
    <g stroke="red">
        <path fill="red" transform="rotate(15) scale(.5) translate(200,100)" d="M100,200 300,400 H100 V300 C100,100 250,100 250,200 S400,300 400,200 Q400,50 600,300 T1000,300 z"/>
    </g>
    <g stroke="red" stroke-width="2">
        <path fill="red" transform="rotate(15) scale(.5) translate(200,100)" d="M100,200 300,400 H100 V300 C100,100 250,100 250,200 S400,300 400,200 Q400,50 600,300 T1000,300 z"/>
    </g>
    <path transform="scale(10)" id="a" d="M0,0 V100 L 70,50 z M70,50 L140,0 V100 z"/>
    <path transform="scale(10)" id="a" d="M0,0 V100 L 70,50 z M70,50 L140,0 V100 z" stroke="#000"/>
    <path transform="scale(10)" id="a" d="M0,0 V100 L 70,50 z M70,50 L140,0 V100 z" stroke="#000" stroke-width=".5"/>
    <g stroke="#000" stroke-width="5">
        <path transform="scale(10)" id="a" d="M0,0 V100 L 70,50 z M70,50 L140,0 V100 z"/>
    </g>
    <path fill="url(#gradient)" transform="rotate(15) scale(0.33) translate(200,100)" d="M100,200 300,400 H100 V300 C100,100 250,100 250,200 S400,300 400,200 Q400,50 600,300 T1000,300 z"/>
    <path clip-path="url(#a)" transform="rotate(15) scale(0.33) translate(200,100)" d="M100,200 300,400 H100 V300 C100,100 250,100 250,200 S400,300 400,200 Q400,50 600,300 T1000,300 z"/>
    <path d="M5 0a10 10 0 1 0 20 0" transform="matrix(1 0 0 1 5 0)"/>
    <path d="M5 0a10 10 0 1 0 20 0" transform="rotate(15) scale(.8,1.2) "/>
    <path d="M5 0a10 10 0 1 0 20 0" transform="rotate(45)"/>
    <path d="M5 0a10 10 0 1 0 20 0" transform="skewX(45)"/>
    <path d="M0 300a1 2 0 1 0 200 0a1 2 0 1 0 -200 0" transform="rotate(15 100 300) scale(.8 1.2)"/>
    <path d="M0 300a1 2 0 1 0 200 0a1 2 0 1 0 -200 0" transform="rotate(15 100 300)"/>
    <path d="M700 300a1 2 0 1 0 200 0a1 2 0 1 0 -200 0" transform="rotate(-75 700 300) scale(.8 1.2)"/>
    <path d="M12.6 8.6l-3.1-3.2-3.1 3.2-.8-.7 3.9-3.9 3.9 3.9zM9 5h1v10h-1z" transform="rotate(-90 9.5 9.5)"/>
    <path d="M637.43 482.753a43.516 94.083 0 1 1-87.033 0 43.516 94.083 0 1 1 87.032 0z" transform="matrix(1.081 .234 -.187 .993 -37.573 -235.766)"/>
    <path d="m-1.26-1.4a6.53 1.8-15.2 1 1 12.55-3.44" transform="translate(0, 0)"/>
    <path d="M0 0c.07 1.33.14 2.66.21 3.99.07 1.33.14 2.66.21 3.99"/>
</svg>"##
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "applyTransforms": {}, "convertPathData": {} }"#,
        Some(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36">
    <path d="M32 4a4 4 0 0 0-4-4H8a4 4 0 0 1-4 4v28a4 4 0 0 1 4 4h20a4 4 0 0 0 4-4V4z" fill="#888" transform="matrix(1 0 0 -1 0 36)"/>
</svg>"##
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "applyTransforms": {}, "convertPathData": {} }"#,
        Some(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 500 500">
    <path transform="translate(250, 250) scale(1.5, 1.5) translate(-250, -250)" fill="#7ED321" stroke="#000" stroke-width="15" vector-effect="non-scaling-stroke" d="M125 125h250v250h-250v-250z"/>
</svg>"##
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "applyTransforms": {}, "convertPathData": {} }"#,
        Some(
            r#"<svg width="480" height="360" xmlns="http://www.w3.org/2000/svg">
  <path transform="scale(1.8)" stroke="black" stroke-width="10" fill="none" stroke-dasharray="none" d="   M  20 20   L  200 20"/>
  <path transform="scale(1.8)" stroke="black" stroke-width="10" fill="none" stroke-dasharray="0" d="   M  20 40   L  200 40"/>
  <path transform="scale(1.8)" stroke="black" stroke-width="20" fill="none" stroke-dasharray="5,2,5,5,2,5" d="   M  20 60   L  200 60"/>
  <path transform="scale(1.8)" stroke="blue" stroke-width="10" fill="none" stroke-dasharray="5,2,5" d="   M  20 60   L  200 60"/>
  <path transform="scale(1.8)" stroke="black" stroke-width="10" fill="none" stroke-dasharray="2" d="   M  20 80   L  200 80"/>
  <path transform="scale(1.8)" stroke="blue" stroke-width="10" fill="none" stroke-dasharray="2" stroke-dashoffset="2" d="         M  20 90   L  200 90"/>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "applyTransforms": {}, "convertPathData": {} }"#,
        Some(
            r#"<svg width="200" height="100">
  <path transform="scale(2)" style="stroke:black;stroke-width:10;" d="M 20 20 H 80" />
  <path transform="scale(2)" stroke="black" stroke-width="10" d="M 20 20 H 80" />
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "applyTransforms": {}, "convertPathData": {} }"#,
        Some(
            r#"<svg width="1200" height="1200">
  <path transform="translate(100) scale(2)" d="m200 200 h-100 a100 100 0 1 0 100 -100 z"/>
  <path transform="translate(100) scale(2)" d="M400 200 H300 A100 100 0 1 0 400 100 z"/>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "applyTransforms": {}, "convertPathData": {} }"#,
        Some(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 400" fill="#E7DACB">
  <path
    d="
      M 152 65
      V 158
      H 49
      V 65
      z
      m -14 75
      V 83
      H 67
      V 141
      z
    "
    transform="translate(-24, -41)"
  />
</svg>"##
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "applyTransforms": {}, "convertPathData": {} }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 31.6 31.6">
  <path d="m5.25,2.2H25.13a0,0,0,0,1-.05-.05V14.18Z" transform="translate(0 0)"/>
</svg>"#
        )
    )?);

    Ok(())
}

#[test]
fn apply_transforms_stroked() -> anyhow::Result<()> {
    use crate::test_config;

    insta::assert_snapshot!(test_config(
        r#"{ "applyTransforms": { "applyTransformsStroked": false }, "convertPathData": {} }"#,
        Some(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
    <path transform="scale(2)" d="M10 10h20v20h-20z" fill="none" stroke="#000" stroke-width="1"/>
</svg>"##
        ),
    )?);
    insta::assert_snapshot!(test_config(
        r#"{ "applyTransforms": { "applyTransformsStroked": true }, "convertPathData": {} }"#,
        Some(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
    <path transform="scale(2)" d="M10 10h20v20h-20z" fill="none" stroke="#000" stroke-width="1"/>
</svg>"##
        ),
    )?);

    Ok(())
}

#[test]
fn apply_transforms_inherited() -> anyhow::Result<()> {
    use crate::test_config;

    insta::assert_snapshot!(test_config(
        r#"{ "applyTransforms": {}, "convertPathData": {} }"#,
        Some(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
    <!-- inherited dashes are scaled as well -->
    <g stroke="black" stroke-dasharray="4 2" stroke-dashoffset="1">
        <path transform="scale(2)" d="M2 2h40"/>
    </g>
    <!-- but not with `pathLength`, which they're relative to -->
    <g stroke="black" stroke-dasharray="4 2">
        <path pathLength="9" transform="scale(2)" d="M2 2h40"/>
    </g>
    <!-- a gradient or marker may be positioned in the path's own coordinates -->
    <g fill="url(#a)">
        <path transform="scale(2)" d="M2 2h40v9z"/>
    </g>
    <g marker-end="url(#a)">
        <path transform="scale(2)" d="M2 2h40v9z"/>
    </g>
    <g fill="url(#a)">
        <path fill="inherit" transform="scale(2)" d="M2 2h40v9z"/>
    </g>
    <!-- a path may inherit from a `use` -->
    <defs>
        <g id="b">
            <path transform="scale(2)" d="M2 2h40"/>
        </g>
    </defs>
    <use href="#b" stroke="black" stroke-width="5"/>
    <!-- a rule would override the scaled width, but a rotation doesn't change it -->
    <style>.c{stroke-width:5}.d{clip-path:url(#a)}</style>
    <path class="c" stroke="black" transform="scale(2)" d="M2 2h40"/>
    <path class="c" stroke="black" transform="rotate(90)" d="M2 2h40"/>
    <path class="d" transform="scale(2)" d="M2 2h40v9z"/>
    <!-- a rule wins over an attribute where they're inherited from, too -->
    <g class="c" stroke="black" stroke-width="1">
        <path transform="scale(2)" d="M2 2h40"/>
    </g>
</svg>"##
        ),
    )?);
    insta::assert_snapshot!(test_config(
        r#"{ "applyTransforms": {}, "convertPathData": {} }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
    <!-- reflections turn arcs around, whichever way they're written -->
    <path transform="matrix(0 1 1 0 0 0)" d="M10 20a9 5 0 0 1 14 3"/>
    <path transform="rotate(90)scale(1 -1)" d="M10 20a9 5 0 0 1 14 3"/>
    <path transform="scale(-1 1)" d="M-20 10a9 5 0 0 1 14 3"/>
    <path transform="rotate(180)" d="M-20-10a9 5 0 0 1 14 3"/>
    <!-- an arc without a radius is a line -->
    <path transform="scale(2)" d="M1 1a0 5 30 1 0 14 3"/>
</svg>"#
        ),
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "applyTransforms": {}, "convertPathData": {} }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
    <!-- a transform stays that a selector or an origin depends on, or that css sets -->
    <path transform-origin="5 5" transform="rotate(45)" d="M2 2h40"/>
    <path class="a" transform="scale(2)" d="M2 2h40"/>
    <path class="b" transform="scale(2)" d="M2 2h40"/>
    <style>.a{transform:rotate3d(1,0,0,45deg)}.b{stroke:red}</style>
    <!-- the rule with more classes wins -->
    <style>.d.d{stroke-width:5}.d{stroke-width:1}</style>
    <g class="d" stroke="black"><path transform="scale(2)" d="M2 2h40"/></g>
</svg>"#
        ),
    )?);
    insta::assert_snapshot!(test_config(
        r#"{ "applyTransforms": {}, "convertPathData": {}, "removeUnknownsAndDefaults": {} }"#,
        Some(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
    <!-- without a stylesheet, a `use` that passes on nothing is no reason to keep anything -->
    <symbol id="c"><path transform="scale(2)" fill-opacity="1" d="M2 2h40"/></symbol>
    <use href="#c"/>
</svg>"##
        ),
    )?);

    Ok(())
}
