//! Methods for optimizing SVG paths

use crate::{Path, geometry::Tolerance, paths::segment};

#[cfg(feature = "algorithm")]
pub use i_overlay::core::fill_rule::FillRule;

bitflags! {
    /// Options for which operations should be applied during optimisation
    #[derive(Copy, Clone, Debug)]
    pub struct Options: u16 {
        /// Convert all segments to closed segments.
        ///
        /// - `fill`: Safe
        /// - `fill-rule: "evenodd"`: Safe
        /// - `fill-rule: "nonezero"`: Safe
        /// - `stroke`: Unsafe
        /// - `stroke`
        ///      + `stroke-linecap: "round"/"square"`
        ///      + `stroke-linejoin: "round"`: Safe
        /// - `marker-start`: Safe
        /// - `marker-mid`: Unsafe
        /// - `marker-end`: Unsafe
        const CloseSegments = 1 << 0;
        /// Unite overlapping closed segments.
        ///
        /// - `fill`: Safe
        /// - `fill-rule: "evenodd"`: Safe
        /// - `fill-rule: "nonzero"`: Unsafe
        /// - `stroke`: Unsafe
        /// - `marker-*`: Unsafe
        const UniteSegments = 1 << 1;
        /// Join commands that fit within the path of the previous and next command.
        ///
        /// - `fill`: Safe
        /// - `fill-rule: "evenodd"`: Safe
        /// - `fill-rule: "nonzero"`: Safe
        /// - `stroke`: Safe
        /// - `marker-start`: Safe
        /// - `marker-mid`: Unsafe
        /// - `marker-end`: Safe
        const JoinNodes = 1 << 2;
        /// Remove move commands immediately followed by another move command.
        ///
        /// - `fill`: Safe
        /// - `fill-rule: "evenodd"`: Safe
        /// - `fill-rule: "nonzero"`: Safe
        /// - `stroke`: Safe
        /// - `marker-*`: Unsafe
        const RemoveEmptySegments = 1 << 3;
        /// Remove commands where all command args are effectively zero, and the `Z` of a
        /// segment that is a single point (`M x y Z`).
        ///
        /// - `fill`: Safe
        /// - `fill-rule: "evenodd"`: Safe
        /// - `fill-rule: "nonzero"`: Safe
        /// - `stroke` + `stroke-linecap`: Unsafe
        /// - `marker-*`: Safe
        const RemoveNoopCommands = 1 << 4;
        /// Replace final line commands of closed segments that return to the start with `Z`.
        /// Remove `Z` when retained final commands of segments return to the start.
        ///
        /// - `fill`: Safe
        /// - `fill-rule: "evenodd"`: Safe
        /// - `fill-rule: "nonzero"`: Safe
        /// - `stroke`: Unsafe
        /// - `marker-start`: Safe
        /// - `marker-mid`: Unsafe
        /// - `marker-end`: Unsafe
        const RemoveCloseLine = 1 << 5;
        /// Convert effectively straight curves and arcs into lines.
        ///
        /// - `*`: Safe
        const StraightCurves = 1 << 6;
        /// Converts effectively arced curves into arcs.
        ///
        /// - `*`: Safe
        const ArcCurves = 1 << 7;
        /// Rounds the radius of the arc weighted by the chord distance.
        ///
        /// - `*`: Safe
        const SmartArcRounding = 1 << 8;
        /// Close segments that end where they start.
        ///
        /// - `fill`: Safe
        /// - `fill-rule: "evenodd"`: Safe
        /// - `fill-rule: "nonzero"`: Safe
        /// - `stroke`: Unsafe
        /// - `stroke`
        ///      + `stroke-linecap: "round"`
        ///      + `stroke-linejoin: "round"`: Safe
        /// - `marker-*`: Unsafe
        const CloseReturningSegments = 1 << 9;

        /// A set of flags that should be excluded when `stroke` is present
        const UnsafeStroke = Self::CloseSegments.union(Self::UniteSegments).union(Self::RemoveCloseLine).union(Self::CloseReturningSegments).bits();
        /// A set of flags that should be excluded when `marker-*` is present
        const UnsafeMarker = Self::UniteSegments.union(Self::RemoveEmptySegments).union(Self::CloseReturningSegments).bits();
        /// A set of flags that should be excluded when `marker-start` is present
        const UnsafeMarkerStart = Self::UnsafeMarker.bits();
        /// A set of flags that should be excluded when `marker-mid` is present
        const UnsafeMarkerMid = Self::UnsafeMarker.union(Self::CloseSegments).union(Self::JoinNodes).union(Self::RemoveCloseLine).bits();
        /// A set of flags that should be excluded when `marker-end` is present
        const UnsafeMarkerEnd = Self::UnsafeMarker.union(Self::CloseSegments).union(Self::RemoveCloseLine).bits();
        /// A set of flags that should be excluded when `stroke` + `stroke-linecap` is present
        const UnsafeStrokeLinecap = Self::RemoveNoopCommands.bits();
    }
}

impl Default for Options {
    fn default() -> Self {
        Options::empty()
    }
}

impl Path {
    /// Returns an optimised version of the input path
    ///
    /// Note that depending on the options and style-info given, the optimisation may be lossy.
    ///
    /// # Examples
    ///
    /// If you don't have any access to attributes or styles for a specific SVG element the path
    /// belongs to, try running this with the conservative approach
    ///
    /// ```
    /// use oxvg_path::Path;
    /// use oxvg_path::optimize::{Options};
    /// use oxvg_path::geometry::Tolerance;
    /// use oxvg_path::parser::Parse as _;
    ///
    /// let mut path = Path::parse_string("M 10,30 L 10,50 L 30 30 H 10").unwrap();
    /// let options = Options::default();
    ///
    /// path = path.optimize(options, &Tolerance::default());
    /// assert_eq!(&path.to_string(), "M10 30v20l20-20H10");
    /// ```
    #[must_use]
    pub fn optimize(&self, options: Options, tolerance: &Tolerance) -> Path {
        let mut segments = segment::Path::from_svg(self);

        if options.contains(Options::CloseReturningSegments) {
            segments.close_returning_segments(tolerance);
        }
        if options.contains(Options::CloseSegments) {
            segments.close_segments();
        }

        segments.simplify(options, tolerance);

        segments.to_svg(tolerance, options.contains(Options::SmartArcRounding))
    }
}

#[cfg(feature = "algorithm")]
impl crate::paths::bool::Path {
    /// See [`Path::optimize`].
    ///
    /// Returns an optimised version of the input path, including unions when safe to do so.
    #[must_use]
    pub fn optimize(mut self, options: Options, tolerance: &Tolerance) -> Path {
        if options.contains(Options::CloseReturningSegments) {
            self.inner.close_returning_segments(tolerance);
        }
        if options.contains(Options::CloseSegments) {
            self.inner.close_segments();
        }

        self.inner.simplify(options, tolerance);

        let segments_svg = self
            .inner
            .to_svg(tolerance, options.contains(Options::SmartArcRounding));
        if options.contains(Options::UniteSegments) {
            let united_segments = self.union(&self);
            let united_segments_svg =
                united_segments.to_svg(tolerance, options.contains(Options::SmartArcRounding));
            if united_segments_svg.to_string().len() < segments_svg.to_string().len() {
                united_segments_svg
            } else {
                segments_svg
            }
        } else {
            segments_svg
        }
    }
}
