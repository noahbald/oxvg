use oxvg_ast::{
    get_computed_style,
    style::{ComputedStyles, Mode},
};
use oxvg_collections::attribute::inheritable::Inheritable;
use oxvg_path::optimize;

use lightningcss::{
    properties::svg::{Marker, SVGPaint, StrokeLinecap, StrokeLinejoin},
    values::shape,
};

#[allow(clippy::too_many_lines)]
pub fn gather_optimize_options(
    computed_styles: &ComputedStyles,
) -> (shape::FillRule, optimize::Options) {
    let mut options = optimize::Options::all();

    let stroke = get_computed_style!(computed_styles, Stroke);
    let linecap = get_computed_style!(computed_styles, StrokeLinecap);
    let linejoin = get_computed_style!(computed_styles, StrokeLinejoin);
    let maybe_has_stroke = stroke.entry().is_some_and(|stroke| {
        stroke.is_none_or(|(stroke, mode)| {
            mode == Mode::Dynamic || !matches!(stroke.option(), Some(SVGPaint::None))
        })
    });
    let maybe_has_linecap = linecap.as_ref().entry().is_some_and(|linecap| {
        linecap.is_none_or(|(linecap, mode)| {
            mode == Mode::Dynamic || !matches!(linecap, Inheritable::Defined(StrokeLinecap::Butt))
        })
    });
    let safe_to_close = !maybe_has_stroke
        || (linecap.option().is_some_and(|(linecap, mode)| {
            mode == Mode::Static && matches!(linecap, Inheritable::Defined(StrokeLinecap::Round))
        }) && linejoin.option().is_some_and(|(linejoin, mode)| {
            mode == Mode::Static && matches!(linejoin, Inheritable::Defined(StrokeLinejoin::Round))
        }));

    let fill_rule = get_computed_style!(computed_styles, FillRule);
    let overlay_fill_rule = fill_rule
        .as_ref()
        .option()
        .and_then(|(fill_rule, _)| match fill_rule {
            Inheritable::Defined(fill_rule) => Some(fill_rule),
            Inheritable::Inherited => None,
        })
        .copied()
        .unwrap_or(shape::FillRule::Nonzero);
    let maybe_has_nonzero = fill_rule.as_ref().entry().is_none_or(|fill_rule| {
        fill_rule.is_none_or(|(fill_rule, mode)| {
            mode == Mode::Dynamic
                || matches!(
                    fill_rule,
                    Inheritable::Defined(shape::FillRule::Nonzero) | Inheritable::Inherited
                )
        })
    });
    let maybe_has_evenodd = fill_rule.as_ref().entry().is_some_and(|fill_rule| {
        fill_rule.is_none_or(|(fill_rule, mode)| {
            mode == Mode::Dynamic
                || matches!(
                    fill_rule,
                    Inheritable::Defined(shape::FillRule::Evenodd) | Inheritable::Inherited
                )
        })
    });

    let maybe_has_marker = get_computed_style!(computed_styles, Marker)
        .entry()
        .is_some_and(|marker| {
            marker.is_none_or(|(marker, mode)| {
                mode == Mode::Dynamic
                    || matches!(
                        marker,
                        Inheritable::Inherited | Inheritable::Defined(Marker::Url(_))
                    )
            })
        });
    let maybe_has_marker_start = maybe_has_marker
        || get_computed_style!(computed_styles, MarkerStart)
            .entry()
            .is_some_and(|marker| {
                marker.is_none_or(|(marker, mode)| {
                    mode == Mode::Dynamic
                        || matches!(
                            marker,
                            Inheritable::Inherited | Inheritable::Defined(Marker::Url(_))
                        )
                })
            });
    let maybe_has_marker_mid = maybe_has_marker
        || get_computed_style!(computed_styles, MarkerMid)
            .entry()
            .is_some_and(|marker| {
                marker.is_none_or(|(marker, mode)| {
                    mode == Mode::Dynamic
                        || matches!(
                            marker,
                            Inheritable::Inherited | Inheritable::Defined(Marker::Url(_))
                        )
                })
            });
    let maybe_has_marker_end = maybe_has_marker
        || get_computed_style!(computed_styles, MarkerEnd)
            .entry()
            .is_some_and(|marker| {
                marker.is_none_or(|(marker, mode)| {
                    mode == Mode::Dynamic
                        || matches!(
                            marker,
                            Inheritable::Inherited | Inheritable::Defined(Marker::Url(_))
                        )
                })
            });
    let maybe_has_any_marker =
        maybe_has_marker_start || maybe_has_marker_mid || maybe_has_marker_end;

    // PERF: Branchless
    options &= !optimize::Options::UnsafeStroke
        | optimize::Options::from_bits_retain((!maybe_has_stroke as u16) * u16::MAX);
    options.set(
        optimize::Options::CloseSegments | optimize::Options::CloseReturningSegments,
        safe_to_close,
    );
    options &= !optimize::Options::UnsafeStrokeLinecap
        | optimize::Options::from_bits_retain(
            (!(maybe_has_stroke && maybe_has_linecap) as u16) * u16::MAX,
        );
    options &= !optimize::Options::UnsafeMarker
        | optimize::Options::from_bits_retain((!maybe_has_any_marker as u16) * u16::MAX);
    options &= !optimize::Options::UnsafeMarkerStart
        | optimize::Options::from_bits_retain((!maybe_has_marker_start as u16) * u16::MAX);
    options &= !optimize::Options::UnsafeMarkerMid
        | optimize::Options::from_bits_retain((!maybe_has_marker_mid as u16) * u16::MAX);
    options &= !optimize::Options::UnsafeMarkerEnd
        | optimize::Options::from_bits_retain((!maybe_has_marker_end as u16) * u16::MAX);
    options &= !optimize::Options::UniteSegments
        | optimize::Options::from_bits_retain(
            ((fill_rule.entry().is_none() || (maybe_has_evenodd ^ maybe_has_nonzero)) as u16)
                * u16::MAX,
        );
    options.set(
        optimize::Options::RemoveCloseLine,
        !maybe_has_stroke && !maybe_has_marker_mid && !maybe_has_marker_end,
    );

    (overlay_fill_rule, options)
}
