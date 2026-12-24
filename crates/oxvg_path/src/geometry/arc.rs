//! Types for representing elliptical arcs.
use std::{
    cell::Cell,
    f64::consts::{FRAC_PI_8, PI},
};

use crate::{
    geometry::{Curve, Point, Tolerance, TolerancePrecision, ToleranceSquared, ellipses::Ellipses},
    math::{self, radius_factor},
};

#[derive(Clone, PartialEq)]
/// An arc curve to some point.
pub struct Arc {
    /// The center of the arc's ellipse
    center: Point,
    /// The radii of the arc's ellipse
    radii: Point,
    /// The start angle of the arc.
    start_angle: f64,
    /// The sweep angle of the arc.
    sweep_angle: f64,
    /// The x-rotation of th arc's ellipse
    x_rotation: f64,
    /// The memoised end point of the arc. Used to prevent floating point errors
    /// during arc conversions and divisions.
    ///
    /// This should never be `pub` and must be invalidated on arc mutation.
    end_point_memo: Cell<Option<Point>>,
}

impl Arc {
    /// Creates an arc
    pub const fn new(
        center: Point,
        radii: Point,
        start_angle: f64,
        sweep_angle: f64,
        x_rotation: f64,
    ) -> Self {
        Arc {
            center,
            radii,
            start_angle,
            sweep_angle,
            x_rotation,
            end_point_memo: Cell::new(None),
        }
    }

    /// The center point of the ellipse
    pub const fn center(&self) -> Point {
        self.center
    }

    /// The radii of the ellipse on each axis
    pub const fn radii(&self) -> Point {
        self.radii
    }

    /// The angle on the ellipse that the arc starts, in radians.
    /// Measured from the positive x-axis of the rotated ellipse
    /// coordinate system.
    pub const fn start_angle(&self) -> f64 {
        self.start_angle
    }

    /// The angular extent of the arc, in radians. Positive values
    /// indicate clockwise sweep, negative values counter-clockwise.
    pub const fn sweep_angle(&self) -> f64 {
        self.sweep_angle
    }

    /// The rotation angle of the ellipse's x-axis relative to the
    /// coordinate system's x-axis, in radians.
    pub const fn x_rotation(&self) -> f64 {
        self.x_rotation
    }

    /// Sets the center point of the arc's ellipse.
    pub fn set_center(&mut self, center: Point) {
        self.end_point_memo.set(None);
        self.center = center;
    }

    /// Sets the center point of the arc's ellipse.
    pub fn set_radii(&mut self, radii: Point) {
        self.end_point_memo.set(None);
        self.radii = radii;
    }

    /// Sets the start angle of the arc.
    pub fn set_start_angle(&mut self, start_angle: f64) {
        self.end_point_memo.set(None);
        self.start_angle = start_angle;
    }

    /// Sets the end angle of the arc.
    pub fn set_sweep_angle(&mut self, sweep_angle: f64) {
        self.end_point_memo.set(None);
        self.sweep_angle = sweep_angle;
    }

    /// Sets the x-rotation of the arc.
    pub fn set_x_rotation(&mut self, x_rotation: f64) {
        self.end_point_memo.set(None);
        self.x_rotation = x_rotation;
    }

    /// Returns the point on the ellipses of the arc's start point.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point};
    ///
    /// let start_point = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::FRAC_PI_2,
    ///   0.0,
    /// ).start_point();
    /// assert!(start_point.distance(Point::Y) < 1e-15);
    /// ```
    pub fn start_point(&self) -> Point {
        self.point_at_angle(self.start_angle())
    }

    /// Returns the point on the ellipses halfway between the arc's start and end point.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point};
    ///
    /// let mid_point = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::FRAC_PI_2,
    ///   0.0,
    /// ).mid_point();
    /// let expected_mid_point = Point::new(-1.0, 1.0) / 2.0_f64.sqrt();
    /// assert!(mid_point.distance(expected_mid_point) < 1e-15);
    /// ```
    pub fn mid_point(&self) -> Point {
        self.point_at(0.5)
    }

    /// Returns the point on the ellipses of the arc's end point.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point};
    ///
    /// let end_point = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::FRAC_PI_2,
    ///   0.0,
    /// ).end_point();
    /// assert!(end_point.distance(Point::NEG_X) < 1e-15);
    /// ```
    pub fn end_point(&self) -> Point {
        if let Some(end_point) = self.end_point_memo.get() {
            end_point
        } else {
            let end_point = self.point_at_angle(self.start_angle + self.sweep_angle);
            self.end_point_memo.set(Some(end_point));
            end_point
        }
    }

    /// Overwrites the memoised end point value of the arc. Useful for overwriting
    /// floating point errors that may have occurred during conversions and divisions.
    ///
    /// # Panics
    ///
    /// Debug builds will panic if the memo is off by the computed end-point by some
    /// tolerance.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point};
    ///
    /// let mut arc = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::FRAC_PI_2,
    ///   0.0,
    /// );
    /// arc.set_end_point_memo(Point::NEG_X);
    /// assert_eq!(arc.end_point(), Point::NEG_X);
    /// ```
    pub fn set_end_point_memo(&mut self, end_point: Point) {
        self.end_point_memo.set(None);
        debug_assert!(
            self.end_point().distance_squared(end_point) < 5e-2,
            // This is usually caused by bad joins of arc in simplify::Path::join_nodes.
            // This is a bug, please raise an issue.
            "Memoised end-point ({end_point:?}) out of range of computed end-point({:?}) by {}",
            self.end_point(),
            self.end_point().distance(end_point)
        );
        self.end_point_memo.set(Some(end_point));
    }

    #[must_use]
    /// Overwrites the memoised end point value of the arc. Useful for overwriting
    /// floating point errors that may have occurred during conversions and divisions.
    ///
    /// # Panics
    ///
    /// Debug builds will panic if the memo is off by the computed end-point by some
    /// tolerance.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point};
    ///
    /// let arc = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::FRAC_PI_2,
    ///   0.0,
    /// ).with_end_point_memo(Point::NEG_X);
    /// assert_eq!(arc.end_point(), Point::NEG_X);
    /// ```
    pub fn with_end_point_memo(mut self, end_point: Point) -> Self {
        self.set_end_point_memo(end_point);
        self
    }

    /// Returns the ellipsess the arc sweeps across.
    pub const fn ellipses(&self) -> Ellipses {
        Ellipses::new(self.center, self.radii, self.x_rotation)
    }

    /// Returns the point on the arc `t` percentage along the arc's sweep angle, where
    /// `t` is a value within `0.0` and `1.0`.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point};
    ///
    /// let mid_point = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::FRAC_PI_2,
    ///   0.0,
    /// ).point_at(0.5);
    /// let expected_mid_point = Point::new(-1.0, 1.0) / 2.0_f64.sqrt();
    /// assert!(mid_point.distance(expected_mid_point) < 1e-15);
    /// ```
    pub fn point_at(&self, t: f64) -> Point {
        self.point_at_angle(self.start_angle + self.sweep_angle * t)
    }

    /// Returns the point on the ellipses at the given angle.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point};
    ///
    /// let point = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::FRAC_PI_2,
    ///   0.0,
    /// ).point_at_angle(0.0);
    /// assert!(point.distance(Point::X) < 1e-15);
    /// ```
    pub fn point_at_angle(&self, angle_radians: f64) -> Point {
        self.ellipses().point_at_angle(angle_radians)
    }

    /// Returns the approximate perimeter of the arc, using Ramanujan's algorithm.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point};
    ///
    /// let arc = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::FRAC_PI_2,
    ///   0.0,
    /// );
    /// // 4 iterations is usually sufficient.
    /// assert_eq!(arc.len(4), 1.5707963267948966);
    /// ```
    #[allow(clippy::cast_precision_loss)]
    pub fn len(&self, iterations: usize) -> f64 {
        if self.radii().x == 0.0 || self.radii().y == 0.0 {
            return self.start_point().distance(self.end_point());
        }
        if self.sweep_angle() == 0.0 {
            return 0.0;
        }

        let iterations = if iterations.is_multiple_of(2) {
            iterations.max(2)
        } else {
            iterations + 1
        };

        let mut sum = 0.0;
        let h = self.sweep_angle() / (iterations as f64);
        for i in 0..iterations {
            let theta = self.start_angle() + (i as f64 * h);
            let integrand = ((self.radii().x.powi(2) * theta.sin().powi(2))
                + (self.radii().y.powi(2) * theta.cos().powi(2)))
            .sqrt();
            if i % 2 == 0 {
                sum += 2.0 * integrand;
            } else {
                sum += 4.0 * integrand;
            }
        }

        ((sum * h) / 3.0).abs()
    }

    /// Converts `a` command parameters to [`Arc`].
    /// Returns `None` if the command can be replaced with [`crate::geometry::Line`].
    ///
    /// Cursor is updated when `Some` is returned.
    pub fn from_arc_by(mut arc_by: [f64; 7], cursor: &mut Point) -> Option<Self> {
        arc_by[5] += cursor.x;
        arc_by[6] += cursor.y;
        Self::from_arc_to(arc_by, cursor)
    }

    /// Converts `A` command parameters to [`Arc`].
    /// Returns `None` if the command can be replaced with [`crate::geometry::Line`].
    ///
    /// Cursor is updated when `Some` is returned.
    #[allow(clippy::similar_names)]
    pub fn from_arc_to(arc_to: [f64; 7], from: &mut Point) -> Option<Self> {
        if is_arc_to_line(&arc_to, from) {
            return None;
        }

        // https://docs.rs/kurbo/0.13.0/src/kurbo/svg.rs.html#202-217
        let radii = Point::new(arc_to[0], arc_to[1]);
        let x_rotation = arc_to[2].to_radians();
        let large_arc = arc_to[3];
        let sweep = arc_to[4];
        let to = Point::new(arc_to[5], arc_to[6]);

        // https://docs.rs/kurbo/latest/src/kurbo/svg.rs.html#423-501
        let mut rx = radii.x.abs();
        let mut ry = radii.y.abs();

        let xr = x_rotation % (2.0 * PI);
        let (sin_phi, cos_phi) = xr.sin_cos();
        let hd_x = (from.x - to.x) * 0.5;
        let hd_y = (from.y - to.y) * 0.5;
        let hs_x = from.x.midpoint(to.x);
        let hs_y = from.y.midpoint(to.y);

        // F6.5.1
        let p = Point::new(
            cos_phi * hd_x + sin_phi * hd_y,
            -sin_phi * hd_x + cos_phi * hd_y,
        );

        // Sanitize the radii.
        // If rf > 1 it means the radii are too small for the arc to
        // possibly connect the end points. In this situation we scale
        // them up according to the formula provided by the SVG spec.

        // F6.6.2
        let rf = p.x * p.x / (rx * rx) + p.y * p.y / (ry * ry);
        if rf > 1.0 {
            let scale = rf.sqrt();
            rx *= scale;
            ry *= scale;
        }

        let rxry = rx * ry;
        let rxpy = rx * p.y;
        let rypx = ry * p.x;
        let sum_of_sq = rxpy * rxpy + rypx * rypx;

        debug_assert!(sum_of_sq != 0.0);

        // F6.5.2
        let sign_coe = if large_arc == sweep { -1.0 } else { 1.0 };
        let coe = sign_coe * ((rxry * rxry - sum_of_sq) / sum_of_sq).abs().sqrt();
        let transformed_cx = coe * rxpy / ry;
        let transformed_cy = -coe * rypx / rx;

        // F6.5.3
        let center = Point::new(
            cos_phi * transformed_cx - sin_phi * transformed_cy + hs_x,
            sin_phi * transformed_cx + cos_phi * transformed_cy + hs_y,
        );

        let start_v = Point::new((p.x - transformed_cx) / rx, (p.y - transformed_cy) / ry);
        let end_v = Point::new((-p.x - transformed_cx) / rx, (-p.y - transformed_cy) / ry);

        let start_angle = start_v.angle_radians();

        let mut sweep_angle = (end_v.angle_radians() - start_angle) % (2.0 * PI);

        if sweep != 0.0 && sweep_angle < 0.0 {
            sweep_angle += 2.0 * PI;
        } else if sweep == 0.0 && sweep_angle > 0.0 {
            sweep_angle -= 2.0 * PI;
        }

        *from = to;
        Some(
            Arc::new(
                center,
                Point::new(rx, ry),
                start_angle,
                sweep_angle,
                x_rotation,
            )
            .with_end_point_memo(to),
        )
    }

    /// Returns whether the arc approximately fits on a circle.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point, Tolerance};
    ///
    /// let arc = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::FRAC_PI_2,
    ///   0.0,
    /// );
    /// assert!(arc.is_circle(&Tolerance::default()));
    /// ```
    pub fn is_circle(&self, tolerance: &Tolerance) -> bool {
        self.ellipses().is_circle(tolerance)
    }

    /// Returns whether the arc winds clockwise or not.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point, Tolerance};
    ///
    /// let arc = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   0.0,
    ///   std::f64::consts::FRAC_PI_2,
    ///   0.0,
    /// );
    /// assert!(arc.is_clockwise());
    /// ```
    pub fn is_clockwise(&self) -> bool {
        self.sweep_angle() >= 0.0
    }

    /// Returns the tangent at the given percentage `t` along the arc.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point, Tolerance};
    ///
    /// let arc = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::FRAC_PI_2,
    ///   0.0,
    /// );
    /// assert!(arc.tangent_t(1.0).distance(Point::NEG_Y) < 1e-12);
    /// ```
    pub fn tangent_t(&self, t: f64) -> Point {
        let angle = self.start_angle() + t * self.sweep_angle();
        let (sin, cos) = angle.sin_cos();
        let unrotated = Point::new(-self.radii().x * sin, self.radii().y * cos);
        let rotated = unrotated.rotate_radian(self.x_rotation());
        let len = rotated.len();
        if len > 1e-12 {
            rotated * (self.sweep_angle().signum() / len)
        } else {
            Point::ZERO
        }
    }

    pub(crate) fn is_connected(
        &self,
        other: &Self,
        tolerance: &Tolerance,
        tolerance_squared: ToleranceSquared,
    ) -> bool {
        // An arc that goes back over the other one doesn't continue it
        if self.sweep_angle().signum() != other.sweep_angle().signum() {
            return false;
        }

        let self_chord_sq = self.start_point().distance_squared(self.end_point());
        let other_chord_sq = other.start_point().distance_squared(other.end_point());

        // Scale the sweep angle proportionally to the ratio of the radii before testing
        // the endpoint invariant, since sweep angle length is relative to the radius.
        let is_invariant_broken = if self_chord_sq >= other_chord_sq {
            let scale =
                (other.radii().x + other.radii().y) / (self.radii().x + self.radii().y).max(1e-9);
            let converted_sweep = other.sweep_angle() * scale;
            self.point_at_angle(self.start_angle() + self.sweep_angle() + converted_sweep)
                .distance_squared(other.end_point())
                > 1e-2
        } else {
            let scale =
                (self.radii().x + self.radii().y) / (other.radii().x + other.radii().y).max(1e-9);
            let converted_sweep = self.sweep_angle() * scale;
            other
                .point_at_angle(other.start_angle() - converted_sweep)
                .distance_squared(self.start_point())
                > 1e-2
        };

        if is_invariant_broken {
            return false;
        }

        // Case 1: The arcs are similar relative to size
        let min_sweep = self.sweep_angle().abs().min(other.sweep_angle().abs());
        let scale = (min_sweep.powi(-1)).max(40.0 * self.radii().len());
        let tolerance_scaled = *tolerance_squared * scale;
        if self.center().distance_squared(other.center()) < tolerance_scaled
            && self.radii().distance_squared(other.radii()) < tolerance_scaled
            && (
                // TODO: Check x_rotation affects start_angle
                (self.radii().x - self.radii().y).abs() < *tolerance_squared
                    || (self.x_rotation() - other.x_rotation()).abs() < tolerance.angular
            )
        {
            return true;
        }

        let lenient_tolerance = tolerance.positional * 30.0;
        let t1 = self.tangent_t(1.0);
        let t2 = other.tangent_t(0.0);

        // Case 2: An arc is tiny and relatively tangential
        let self_is_tiny =
            self.sweep_angle().abs() < FRAC_PI_8 && self_chord_sq < lenient_tolerance;
        let other_is_tiny =
            other.sweep_angle().abs() < FRAC_PI_8 && other_chord_sq < lenient_tolerance;

        if (self_is_tiny || other_is_tiny)
            && (t1.angle_radians() - t2.angle_radians()).abs() < tolerance.angular * 80.0
        {
            return true;
        }

        // Case 3: An arc is similarly sized and relatively tangential
        if self.center().distance_squared(other.center()) < lenient_tolerance
            && self.radii().distance_squared(other.radii()) < lenient_tolerance
            && (t1.angle_radians() - t2.angle_radians()).abs()
                < (tolerance.angular * 8.0).min(100.0)
        {
            return true;
        }
        false
    }

    /// Returns an approximate equivalent of the arc as a bezier curve, if possible.
    pub fn to_curve_to(&self) -> Option<Curve> {
        if self.sweep_angle().abs() < std::f64::consts::FRAC_PI_2 + 1e-6 {
            return None;
        }

        let sweep = self.sweep_angle();
        let k = (4.0 / 3.0) * (sweep / 4.0).tan();

        let (sin_start, cos_start) = self.start_angle().sin_cos();
        let (sin_end, cos_end) = (self.start_angle() + sweep).sin_cos();

        let rx = self.radii().x;
        let ry = self.radii().y;
        let (sin_rot, cos_rot) = self.x_rotation().sin_cos();

        let d_start = Point::new(
            k * (-rx * sin_start * cos_rot - ry * cos_start * sin_rot),
            k * (-rx * sin_start * sin_rot + ry * cos_start * cos_rot),
        );
        let d_end = Point::new(
            k * (-rx * sin_end * cos_rot - ry * cos_end * sin_rot),
            k * (-rx * sin_end * sin_rot + ry * cos_end * cos_rot),
        );

        let start = self.start_point();
        let end = self.end_point();

        Some(Curve::new(start + d_start, end - d_end, end))
    }

    /// Converts the arc to `A` command parameters.
    pub fn to_arc_to(
        &self,
        tolerance: &Tolerance,
        tolerance_squared: ToleranceSquared,
        precision: TolerancePrecision,
    ) -> [f64; 7] {
        let end = self.end_point();
        let mut radii = self.radii();
        // Readers scale radii too short for the chord up to a semicircle, so
        // short ones do for one
        let to_center = radii.len() * (self.sweep_angle() / 2.0).cos();
        if to_center * to_center < *tolerance_squared {
            let mut scale = math::euclid_gcd_lossy(radii.x, radii.y, tolerance, precision).recip();
            while scale >= 1.0 {
                scale /= 2.0;
            }
            radii *= scale;
        }
        [
            radii.x,
            radii.y,
            self.x_rotation().to_degrees(),
            if self.sweep_angle().abs() > PI {
                1.0
            } else {
                0.0
            },
            if self.sweep_angle() > 0.0 { 1.0 } else { 0.0 },
            end.x,
            end.y,
        ]
    }

    /// Rounds the radii and rotation of the arc's `A` command, whose end points are rounded.
    ///
    /// Near a semicircle, rounding the radii moves the center by much more than they change. So
    /// they are fitted to the end points, with the decimals it takes to keep the arc in place:
    /// more than the precision if needed, and on circles fewer when `shorten` is set.
    pub(crate) fn round_radii(
        &self,
        arc_to: &mut [f64; 7],
        start: Point,
        tolerance: &Tolerance,
        shorten: bool,
    ) {
        let precision = tolerance.precision();
        let limit = tolerance.positional.max(precision.descale(2.0));
        arc_to[2] = precision.round(arc_to[2]);

        let radii = self.radii();
        let chord =
            (Point::new(arc_to[5], arc_to[6]) - start).rotate_radian(-arc_to[2].to_radians());
        let half_chord_in = |r: Point| Point::new(chord.x / r.x, chord.y / r.y).len() / 2.0;
        // The radius across the chord, where the center and the middle of the arc lie
        let across = Point::new(-chord.y / radii.y, chord.x / radii.x);
        let across = across / across.len();
        let radius_across = |r: Point| Point::new(across.x * r.x, across.y * r.y).len();
        // How far the arc bulges out from its chord, and how far when read with other radii
        let to_center = (self.sweep_angle() / 2.0).cos();
        let bulge = radius_across(radii) * (1.0 - to_center);
        let fits = |r: Point| {
            let half_chord = half_chord_in(r);
            let bulge_in_radii = if half_chord < 1.0 {
                1.0 - (1.0 - half_chord * half_chord).sqrt().copysign(to_center)
            } else {
                // Readers scale radii too short for the chord up to a semicircle
                half_chord
            };
            (radius_across(r) * bulge_in_radii - bulge).abs() <= limit
        };

        let mut rounded = Point::new(precision.round(arc_to[0]), precision.round(arc_to[1]));
        // Radii of a semicircle may be any that are too short
        if half_chord_in(rounded) < 1.0 || !fits(rounded) {
            let fitted = radii * to_center.hypot(half_chord_in(radii));
            let fewest = if shorten && self.is_circle(tolerance) {
                tolerance.precision.min(0)
            } else {
                tolerance.precision
            };
            for decimals in fewest..=tolerance.precision + 4 {
                let scale = TolerancePrecision(10.0_f64.powi(decimals));
                rounded = fitted.map(|radius| scale.round(radius));
                if fits(rounded) {
                    break;
                }
            }
        }
        arc_to[0] = rounded.x;
        arc_to[1] = rounded.y;
    }

    /// For a curve that fits an arc with some tolerance, returns the equivalent arc.
    pub fn fit_curve(
        curve: &Curve,
        start: Point,
        tolerance: &Tolerance,
        tolerance_squared: ToleranceSquared,
    ) -> Option<Self> {
        let ellipses = Ellipses::fit_curve(curve, start, tolerance)?;
        let tolerance = ellipses.ellipse_tolerance(tolerance_squared);
        let start_angle = ellipses.angle_at_point(start, tolerance)?;
        let end_angle = ellipses.angle_at_point(curve.end_point, tolerance)?;
        let mut sweep_angle = end_angle - start_angle;

        if sweep_angle > PI {
            sweep_angle -= 2.0 * PI;
        } else if sweep_angle < -PI {
            sweep_angle += 2.0 * PI;
        }

        Some(
            ellipses
                .arc(start_angle, sweep_angle)
                .with_end_point_memo(curve.end_point),
        )
    }

    /// Returns two halves of the arc, with the left being the first half and the right being the second half.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point, Tolerance};
    ///
    /// let arc = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::PI,
    ///   0.0,
    /// );
    /// assert!(arc.is_circle(&Tolerance::default()));
    /// ```
    pub fn subdivide(&self) -> (Arc, Arc) {
        self.subdivide_t(0.5)
    }

    /// Returns whether the arc is equivalent to a straight line within some tolerance.
    pub fn is_straight(&self, tolerance: &Tolerance) -> bool {
        self.radii().x < tolerance.positional
            || self.radii().y < tolerance.positional
            || self
                .start_point()
                .cross(self.end_point(), self.mid_point())
                .abs()
                / self.start_point().distance(self.end_point()).max(1.0)
                < tolerance.positional
    }

    /// Returns the percentage as a number between `0.0` and `1.0` that the given point
    /// is between the arc's start and end point, when that point is on the arc within
    /// some tolerance.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point, Tolerance};
    ///
    /// let arc = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::PI,
    ///   0.0,
    /// );
    /// assert_eq!(
    ///   arc.t_at(Point::NEG_X, Tolerance::default().square()),
    ///   Some(0.5),
    /// );
    /// ```
    pub fn t_at(&self, at: Point, tolerance: ToleranceSquared) -> Option<f64> {
        let ellipses = self.ellipses();
        let tolerance = ellipses.ellipse_tolerance(tolerance);
        let angle = self.ellipses().angle_at_point(at, tolerance)?;
        if self.sweep_angle() == 0.0 {
            return if self.start_point().distance_squared(at) <= *tolerance {
                Some(0.0)
            } else {
                None
            };
        }
        let target = self.start_angle + 0.5 * self.sweep_angle;
        let k = ((target - angle) / (2.0 * PI)).round();
        let adjusted_angle = angle + k * (2.0 * PI);
        let delta = adjusted_angle - self.start_angle;
        let t = (delta / self.sweep_angle).clamp(0.0, 1.0);
        if self
            .point_at_angle(self.start_angle() + t * self.sweep_angle())
            .distance_squared(at)
            <= *tolerance
        {
            Some(t)
        } else {
            None
        }
    }

    /// Returns two divisions of the arc by some point between the arc's start and end, with the left
    /// being the first division and the right being the second division.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point, Tolerance};
    ///
    /// let arc = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::PI,
    ///   0.0,
    /// );
    /// assert_eq!(
    ///   arc.subdivide_at(Point::NEG_X, Tolerance::default().square()),
    ///   Some((
    ///     Arc::new(
    ///       Point::ZERO,
    ///       Point::UNIT,
    ///       std::f64::consts::FRAC_PI_2,
    ///       std::f64::consts::FRAC_PI_2,
    ///       0.0,
    ///     ),
    ///     Arc::new(
    ///       Point::ZERO,
    ///       Point::UNIT,
    ///       std::f64::consts::PI,
    ///       std::f64::consts::FRAC_PI_2,
    ///       0.0,
    ///     ),
    ///   )),
    /// );
    /// ```
    pub fn subdivide_at(&self, at: Point, tolerance: ToleranceSquared) -> Option<(Arc, Arc)> {
        Some(self.subdivide_t(self.t_at(at, tolerance)?))
    }

    /// Returns two divisions of the arc by some percentage between the arc's start and end as a number
    /// between `0.0` and `1.0`, with the left being the first division and the right being
    /// the second division.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point, Tolerance};
    ///
    /// let arc = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::PI,
    ///   0.0,
    /// );
    /// assert_eq!(
    ///   arc.subdivide_t(0.5),
    ///   (
    ///     Arc::new(
    ///       Point::ZERO,
    ///       Point::UNIT,
    ///       std::f64::consts::FRAC_PI_2,
    ///       std::f64::consts::FRAC_PI_2,
    ///       0.0,
    ///     ),
    ///     Arc::new(
    ///       Point::ZERO,
    ///       Point::UNIT,
    ///       std::f64::consts::PI,
    ///       std::f64::consts::FRAC_PI_2,
    ///       0.0,
    ///     ),
    ///   ),
    /// );
    /// ```
    pub fn subdivide_t(&self, t: f64) -> (Arc, Arc) {
        let split_angle = self.start_angle + t * self.sweep_angle;

        let mut left = self.clone();
        left.set_sweep_angle(t * self.sweep_angle);

        let mut right = self.clone();
        right.set_start_angle(split_angle);
        right.set_sweep_angle(self.sweep_angle * (1.0 - t));

        (left, right)
    }

    /// Returns the sub-arc of this arc between the two percentages.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point, Tolerance};
    ///
    /// let arc = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::PI,
    ///   0.0,
    /// );
    /// assert_eq!(
    ///   arc.clamp_t(0.5, 1.0),
    ///   Arc::new(
    ///     Point::ZERO,
    ///     Point::UNIT,
    ///     std::f64::consts::PI,
    ///     std::f64::consts::FRAC_PI_2,
    ///     0.0,
    ///   ),
    /// );
    /// ```
    #[must_use]
    pub fn clamp_t(&self, t1: f64, t2: f64) -> Self {
        debug_assert!((0.0..=1.0).contains(&t1));
        debug_assert!((0.0..=1.0).contains(&t2));
        debug_assert!(t1 <= t2);
        let mut middle = self.clone();
        middle.set_start_angle(self.start_angle() + t1 * self.sweep_angle());
        middle.set_sweep_angle((t2 - t1) * self.sweep_angle());
        middle
    }

    /// Returns the sub-arc of this arc between the two points.
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point, Tolerance};
    ///
    /// let arc = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::PI,
    ///   0.0,
    /// );
    /// assert_eq!(
    ///   arc.clamp_at(Point::NEG_X, Point::NEG_Y, Tolerance::default().square()),
    ///   Some(Arc::new(
    ///     Point::ZERO,
    ///     Point::UNIT,
    ///     std::f64::consts::PI,
    ///     std::f64::consts::FRAC_PI_2,
    ///     0.0,
    ///   )),
    /// );
    /// ```
    #[must_use]
    pub fn clamp_at(&self, t1: Point, t2: Point, tolerance: ToleranceSquared) -> Option<Self> {
        Some(self.clamp_t(self.t_at(t1, tolerance)?, self.t_at(t2, tolerance)?))
    }

    /// Returns an arc spanning from the end to start of this arc
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point, Tolerance};
    ///
    /// let arc = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::PI,
    ///   0.0,
    /// );
    /// assert_eq!(
    ///   arc.reverse(),
    ///   Arc::new(
    ///     Point::ZERO,
    ///     Point::UNIT,
    ///     std::f64::consts::PI + std::f64::consts::FRAC_PI_2,
    ///     -std::f64::consts::PI,
    ///     0.0,
    ///   ),
    /// );
    /// ```
    #[must_use]
    pub fn reverse(&self) -> Self {
        Arc::new(
            self.center(),
            self.radii(),
            self.start_angle() + self.sweep_angle(),
            -self.sweep_angle(),
            self.x_rotation(),
        )
    }

    /// Returns the radius factor as defined by the SVG spec (F6.6.2)
    ///
    /// # Example
    ///
    /// ```
    /// use oxvg_path::geometry::{Arc, Point, Tolerance};
    ///
    /// let arc = Arc::new(
    ///   Point::ZERO,
    ///   Point::UNIT,
    ///   std::f64::consts::FRAC_PI_2,
    ///   std::f64::consts::PI,
    ///   0.0,
    /// );
    /// assert_eq!(arc.radius_factor(), 1.0);
    /// ```
    pub fn radius_factor(&self) -> f64 {
        radius_factor(
            self.radii().x,
            self.radii().y,
            self.x_rotation(),
            self.start_point(),
            self.end_point(),
        )
    }
}

impl std::fmt::Debug for Arc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Arc")
            .field("center", &self.center())
            .field("radii", &self.radii())
            .field("start_angle", &self.start_angle())
            .field("sweep_angle", &self.sweep_angle())
            .field("x_rotation", &self.x_rotation())
            .field("start_point (computed)", &self.start_point())
            .field("end_point (computed)", &self.end_point())
            .finish()
    }
}

fn is_arc_to_line(arc_to: &[f64; 7], cursor: &Point) -> bool {
    arc_to[0].abs() < 1e-5 || arc_to[1].abs() < 1e-5 || *cursor == Point::new(arc_to[5], arc_to[6])
}
