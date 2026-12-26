//! Compositing properties for any entity: group opacity, a 2D transform and
//! blur.
//!
//! Both act after layout. Siblings keep their rectangles, and the entity's
//! own [`Rect`] and [`crate::Clip`] stay in untransformed layout points.
//! A paint projection draws the entity and its descendants as one group and
//! composites the group once, so overlapping children at half opacity read
//! as one half-transparent picture rather than stacking.

use crate::layout::Rect;
use crate::world::Component;

impl Component for Opacity {}
impl Component for Transform {}
impl Component for Perspective {}
impl Component for Blur {}
impl Component for BackdropBlur {}

/// Gaussian blur of an entity and its descendants after they are drawn, like
/// CSS `filter: blur()`.
///
/// The value is the standard deviation in logical points. Zero, negative and
/// non-finite values draw unblurred and cost nothing. The blurred group
/// spreads about three sigma past its content and is cut by the parent's
/// [`crate::Clip`]. Hit testing is unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Blur(
    /// Gaussian sigma in logical points.
    pub f32,
);

impl Blur {
    /// Sigma to paint with: `0.0` for a zero, negative or non-finite value.
    pub fn sigma(self) -> f32 {
        finite_sigma(self.0)
    }
}

/// Blurs what is already drawn behind an entity, like CSS
/// `backdrop-filter: blur()`: a frosted panel.
///
/// The blur fills the entity's rect inside its largest corner radius and its
/// parent's [`crate::Clip`]. The entity's own fill then draws over it as a
/// tint, with its border and children on top, so a translucent fill such as
/// white at 40% reads as frosted glass. The value is the standard deviation
/// in logical points; zero, negative and non-finite values turn it off.
///
/// Inside a group drawn as one layer ([`Opacity`] below one, a [`Transform`]
/// or [`Blur`]), the backdrop is what that group has drawn so far. A target
/// the renderer cannot copy draws only the fill.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BackdropBlur(
    /// Gaussian sigma in logical points.
    pub f32,
);

impl BackdropBlur {
    /// Sigma to paint with: `0.0` for a zero, negative or non-finite value.
    pub fn sigma(self) -> f32 {
        finite_sigma(self.0)
    }
}

fn finite_sigma(sigma: f32) -> f32 {
    if sigma.is_finite() && sigma > 0.0 {
        sigma
    } else {
        0.0
    }
}

/// Group opacity for an entity and its descendants. `1.0` is opaque.
///
/// Values are clamped to `0.0..=1.0` when painted; a non-finite value paints
/// as opaque. Zero paints nothing but leaves hit testing unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opacity(
    /// Multiplier on the composited group's alpha.
    pub f32,
);

impl Default for Opacity {
    fn default() -> Self {
        Self(1.0)
    }
}

impl Opacity {
    /// Clamped multiplier. Non-finite values are opaque.
    pub fn alpha(self) -> f32 {
        if self.0.is_finite() {
            self.0.clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
}

/// 2D transform for an entity and its descendants, applied after layout.
///
/// The map is: move [`Self::origin`] to the coordinate origin, scale, rotate,
/// move back, then translate. Hit testing maps the pointer through the
/// inverse, so a scaled or rotated control is pressed where it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    /// Offset in logical points, x then y, applied last.
    pub translate: [f32; 2],
    /// Scale factors, x then y. `[1.0, 1.0]` keeps the size.
    pub scale: [f32; 2],
    /// Rotation in radians, clockwise on screen.
    pub rotate: f32,
    /// Pivot as a fraction of the entity's layout rect. `[0.5, 0.5]` is the
    /// center, `[0.0, 0.0]` the top-left corner.
    pub origin: [f32; 2],
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    /// No movement, unit scale, no rotation, centered pivot.
    pub const IDENTITY: Self = Self {
        translate: [0.0, 0.0],
        scale: [1.0, 1.0],
        rotate: 0.0,
        origin: [0.5, 0.5],
    };

    /// Offset by `x`, `y` logical points.
    pub fn translate(x: f32, y: f32) -> Self {
        Self {
            translate: [x, y],
            ..Self::IDENTITY
        }
    }

    /// Uniform scale about the center.
    pub fn scale(scale: f32) -> Self {
        Self {
            scale: [scale, scale],
            ..Self::IDENTITY
        }
    }

    /// Rotation in radians about the center.
    pub fn rotate(radians: f32) -> Self {
        Self {
            rotate: radians,
            ..Self::IDENTITY
        }
    }

    /// Same transform with a different pivot.
    pub fn with_origin(mut self, x: f32, y: f32) -> Self {
        self.origin = [x, y];
        self
    }

    /// Maps every point to itself.
    pub fn is_identity(&self) -> bool {
        self.translate == [0.0, 0.0] && self.scale == [1.0, 1.0] && self.rotate == 0.0
    }

    /// Column-vector matrix `a, b, c, d, tx, ty` in logical points for an
    /// entity laid out at `rect`:
    /// `x' = a * x + c * y + tx`, `y' = b * x + d * y + ty`.
    ///
    /// Non-finite fields fall back to their identity values.
    pub fn matrix(&self, rect: Rect) -> [f32; 6] {
        let finite = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        let sx = finite(self.scale[0], 1.0);
        let sy = finite(self.scale[1], 1.0);
        let (sin, cos) = finite(self.rotate, 0.0).sin_cos();
        let px = rect.x + rect.w * finite(self.origin[0], 0.5);
        let py = rect.y + rect.h * finite(self.origin[1], 0.5);
        let (a, b, c, d) = (cos * sx, sin * sx, -sin * sy, cos * sy);
        let tx = px - (a * px + c * py) + finite(self.translate[0], 0.0);
        let ty = py - (b * px + d * py) + finite(self.translate[1], 0.0);
        [a, b, c, d, tx, ty]
    }
}

/// Which side of a turned entity shows once it faces away from the viewer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Backface {
    /// The entity stays drawn, mirrored, as a sheet of glass would be.
    #[default]
    Visible,
    /// The entity is not drawn or hit while it faces away: two entities
    /// back to back make the two sides of a card.
    Hidden,
}

/// 3D turn of an entity and its descendants, seen in perspective.
///
/// The entity is a flat sheet turned about axes through [`Self::origin`]:
/// [`Self::rotate_x`] about the horizontal axis, then [`Self::rotate_y`]
/// about the vertical one. The viewer sits [`Self::distance`] points in
/// front of the sheet, so the near edge grows and the far edge shrinks.
/// The turn applies in the entity's layout space first; its [`Transform`],
/// if any, applies to the result.
///
/// [`Self::homography`] is the one map for drawing and hit testing, so a
/// turned control is pressed where it is drawn.
///
/// The backface rule reads the entity's own turn, not its ancestors'. Like
/// a transformed group, a turned group is composited inside its parent's
/// clip and clips its own subtree in its layout space. Popup anchors and
/// caret and IME rects are reported in layout space, unturned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Perspective {
    /// Turn about the horizontal axis, in radians. Positive tips the top
    /// edge away from the viewer.
    pub rotate_x: f32,
    /// Turn about the vertical axis, in radians. Positive turns the right
    /// edge away from the viewer.
    pub rotate_y: f32,
    /// Viewer distance in logical points. Smaller is a stronger
    /// perspective. Zero, negative or non-finite is a flat projection.
    pub distance: f32,
    /// Pivot as a fraction of the layout rect: `[0.5, 0.5]` is the center,
    /// `[0.5, 1.0]` the middle of the bottom edge.
    pub origin: [f32; 2],
    /// What shows while the entity faces away.
    pub backface: Backface,
}

impl Default for Perspective {
    fn default() -> Self {
        Self::FLAT
    }
}

impl Perspective {
    /// Viewer distance a new [`Perspective`] uses, in logical points.
    pub const DISTANCE: f32 = 900.0;

    /// No turn, the default distance, centered pivot, visible backface.
    pub const FLAT: Self = Self {
        rotate_x: 0.0,
        rotate_y: 0.0,
        distance: Self::DISTANCE,
        origin: [0.5, 0.5],
        backface: Backface::Visible,
    };

    /// Turned `radians` about the horizontal axis.
    pub fn rotate_x(radians: f32) -> Self {
        Self {
            rotate_x: radians,
            ..Self::FLAT
        }
    }

    /// Turned `radians` about the vertical axis.
    pub fn rotate_y(radians: f32) -> Self {
        Self {
            rotate_y: radians,
            ..Self::FLAT
        }
    }

    /// Same turn with a different pivot.
    pub fn with_origin(mut self, x: f32, y: f32) -> Self {
        self.origin = [x, y];
        self
    }

    /// Same turn seen from `points` away.
    pub fn with_distance(mut self, points: f32) -> Self {
        self.distance = points;
        self
    }

    /// Same turn with another backface rule.
    pub fn with_backface(mut self, backface: Backface) -> Self {
        self.backface = backface;
        self
    }

    /// No turn: every point maps to itself.
    pub fn is_identity(&self) -> bool {
        self.rotate_x == 0.0 && self.rotate_y == 0.0
    }

    /// The front of the sheet faces the viewer. Exactly edge-on counts as
    /// facing away.
    pub fn faces_viewer(&self) -> bool {
        let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
        finite(self.rotate_x).cos() * finite(self.rotate_y).cos() > 1.0e-6
    }

    /// Drawn and hit: false only for a [`Backface::Hidden`] entity facing
    /// away.
    pub fn shows(&self) -> bool {
        self.backface == Backface::Visible || self.faces_viewer()
    }

    /// Row-major 3x3 homography in logical points for an entity laid out at
    /// `rect`: `[x', y', w'] = H * [x, y, 1]`, and the drawn point is
    /// `(x' / w', y' / w')`. `w'` is positive for every point in front of the
    /// viewer. Non-finite fields fall back to their [`Self::FLAT`] values.
    pub fn homography(&self, rect: Rect) -> [f32; 9] {
        let finite = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        let (s1, c1) = finite(self.rotate_x, 0.0).sin_cos();
        let (s2, c2) = finite(self.rotate_y, 0.0).sin_cos();
        // Where a sheet point q = (x - px, y - py, 0) lands, z toward the
        // viewer: rotate about x, then about y.
        let (r00, r01) = (c2, s2 * s1);
        let (r10, r11) = (0.0, c1);
        let (r20, r21) = (-s2, c2 * s1);
        let px = rect.x + rect.w * finite(self.origin[0], 0.5);
        let py = rect.y + rect.h * finite(self.origin[1], 0.5);
        let d = finite(self.distance, 0.0);
        // w = 1 - z / d; flat projection drops z.
        let (k0, k1) = if d > 0.0 {
            (-r20 / d, -r21 / d)
        } else {
            (0.0, 0.0)
        };
        // In sheet coordinates: [X + px * w, Y + py * w, w].
        let hq = [
            r00 + px * k0,
            r01 + px * k1,
            px,
            r10 + py * k0,
            r11 + py * k1,
            py,
            k0,
            k1,
            1.0,
        ];
        // Then move layout points into sheet coordinates.
        let t = [1.0, 0.0, -px, 0.0, 1.0, -py, 0.0, 0.0, 1.0];
        mul3(hq, t)
    }
}

/// Row-major 3x3 product `a * b`: `b` applies first.
pub fn mul3(a: [f32; 9], b: [f32; 9]) -> [f32; 9] {
    std::array::from_fn(|i| {
        let (r, c) = (i / 3, i % 3);
        (0..3).map(|k| a[r * 3 + k] * b[k * 3 + c]).sum()
    })
}

/// Map `p` through the row-major homography `h`, or `None` when it lands
/// at or behind the viewer.
pub fn project(h: [f32; 9], p: [f32; 2]) -> Option<[f32; 2]> {
    let w = h[6] * p[0] + h[7] * p[1] + h[8];
    if !w.is_finite() || w <= 1.0e-6 {
        return None;
    }
    Some([
        (h[0] * p[0] + h[1] * p[1] + h[2]) / w,
        (h[3] * p[0] + h[4] * p[1] + h[5]) / w,
    ])
}

/// Inverse of the row-major homography `h`, or `None` when it collapses
/// the plane (an edge-on sheet).
pub fn invert3(h: [f32; 9]) -> Option<[f32; 9]> {
    let [a, b, c, d, e, f, g, i, j] = h;
    let co = [
        e * j - f * i,
        -(b * j - c * i),
        b * f - c * e,
        -(d * j - f * g),
        a * j - c * g,
        -(a * f - c * d),
        d * i - e * g,
        -(a * i - b * g),
        a * e - b * d,
    ];
    let det = a * co[0] + b * co[3] + c * co[6];
    if !det.is_finite() || det.abs() < 1.0e-9 {
        return None;
    }
    Some(co.map(|v| v / det))
}

/// How an entity's layout space maps to where it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DrawnMap {
    /// Drawn where it is laid out.
    Identity,
    /// Only a [`Transform`]: its column-vector matrix.
    Affine([f32; 6]),
    /// Turned, and maybe transformed: row-major homography from layout points
    /// to drawn points, the [`Perspective`] first and the [`Transform`] on
    /// the result.
    Map([f32; 9]),
    /// Neither drawn nor hit, nor anything inside it: edge-on, or a
    /// [`Backface::Hidden`] sheet facing away.
    Hidden,
}

/// The entity has a non-identity [`Transform`] or [`Perspective`], so it
/// is composited as a group inside its parent's clip and clips its own
/// subtree in its layout space.
pub(crate) fn composited(world: &crate::World, entity: crate::Entity) -> bool {
    world
        .get::<Transform>(entity)
        .is_some_and(|t| !t.is_identity())
        || world
            .get::<Perspective>(entity)
            .is_some_and(|p| !p.is_identity())
}

/// The map hit testing uses for `entity`: the same one drawing uses.
pub(crate) fn drawn_map(world: &crate::World, entity: crate::Entity) -> DrawnMap {
    let Some(rect) = world.get::<Rect>(entity).copied() else {
        return DrawnMap::Identity;
    };
    let transform = world
        .get::<Transform>(entity)
        .copied()
        .filter(|t| !t.is_identity());
    let turn = world
        .get::<Perspective>(entity)
        .copied()
        .filter(|p| !p.is_identity());
    let Some(turn) = turn else {
        return transform.map_or(DrawnMap::Identity, |t| DrawnMap::Affine(t.matrix(rect)));
    };
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    let facing = finite(turn.rotate_x).cos() * finite(turn.rotate_y).cos();
    if !turn.shows() || facing.abs() <= 1.0e-6 {
        return DrawnMap::Hidden;
    }
    let turned = turn.homography(rect);
    DrawnMap::Map(match transform {
        Some(transform) => {
            let [a, b, c, d, tx, ty] = transform.matrix(rect);
            mul3([a, c, tx, b, d, ty, 0.0, 0.0, 1.0], turned)
        }
        None => turned,
    })
}

/// Map `p` through the column-vector matrix `m`.
pub(crate) fn apply(m: [f32; 6], p: [f32; 2]) -> [f32; 2] {
    [
        m[0] * p[0] + m[2] * p[1] + m[4],
        m[1] * p[0] + m[3] * p[1] + m[5],
    ]
}

/// Inverse of `m`, or `None` when it collapses an axis.
pub(crate) fn invert(m: [f32; 6]) -> Option<[f32; 6]> {
    let det = m[0] * m[3] - m[2] * m[1];
    if !det.is_finite() || det.abs() < 1.0e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let (a, b, c, d) = (m[3] * inv, -m[1] * inv, -m[2] * inv, m[0] * inv);
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect {
            x: 10.0,
            y: 20.0,
            w: 40.0,
            h: 20.0,
        }
    }

    #[test]
    fn identity_and_default_matrix_is_identity() {
        assert!(Transform::default().is_identity());
        assert_eq!(
            Transform::default().matrix(rect()),
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
        );
    }

    #[test]
    fn scale_keeps_the_pivot_fixed() {
        let m = Transform::scale(2.0).matrix(rect());
        assert_eq!(apply(m, [30.0, 30.0]), [30.0, 30.0]);
        assert_eq!(apply(m, [10.0, 20.0]), [-10.0, 10.0]);
        let corner = Transform::scale(2.0).with_origin(0.0, 0.0).matrix(rect());
        assert_eq!(apply(corner, [10.0, 20.0]), [10.0, 20.0]);
        assert_eq!(apply(corner, [50.0, 40.0]), [90.0, 60.0]);
    }

    #[test]
    fn rotation_is_clockwise_and_invertible() {
        let t = Transform {
            translate: [3.0, -4.0],
            ..Transform::rotate(std::f32::consts::FRAC_PI_2)
        };
        let m = t.matrix(rect());
        // Right of the center moves below it on a y-down screen.
        let p = apply(m, [40.0, 30.0]);
        assert!((p[0] - 33.0).abs() < 1.0e-4 && (p[1] - 36.0).abs() < 1.0e-4);
        let back = apply(invert(m).unwrap(), p);
        assert!((back[0] - 40.0).abs() < 1.0e-4 && (back[1] - 30.0).abs() < 1.0e-4);
    }

    #[test]
    fn collapsed_and_non_finite_values() {
        assert!(invert(Transform::scale(0.0).matrix(rect())).is_none());
        assert_eq!(
            Transform::scale(f32::NAN).matrix(rect()),
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
        );
        assert_eq!(Opacity(f32::INFINITY).alpha(), 1.0);
        assert_eq!(Opacity(-1.0).alpha(), 0.0);
    }

    #[test]
    fn flat_perspective_maps_points_to_themselves() {
        let h = Perspective::FLAT.homography(rect());
        let p = project(h, [13.0, 27.0]).unwrap();
        assert!((p[0] - 13.0).abs() < 1.0e-4 && (p[1] - 27.0).abs() < 1.0e-4);
    }

    #[test]
    fn a_turned_sheet_grows_its_near_edge_and_inverts() {
        // Right edge away: the left edge is nearer and taller.
        let turn = Perspective::rotate_y(0.6).with_distance(200.0);
        let r = rect();
        let h = turn.homography(r);
        let tl = project(h, [r.x, r.y]).unwrap();
        let bl = project(h, [r.x, r.y + r.h]).unwrap();
        let tr = project(h, [r.x + r.w, r.y]).unwrap();
        let br = project(h, [r.x + r.w, r.y + r.h]).unwrap();
        assert!(bl[1] - tl[1] > r.h && br[1] - tr[1] < r.h);
        // The pivot stays put.
        let c = project(h, [30.0, 30.0]).unwrap();
        assert!((c[0] - 30.0).abs() < 1.0e-3 && (c[1] - 30.0).abs() < 1.0e-3);
        let back = project(invert3(h).unwrap(), tr).unwrap();
        assert!((back[0] - 50.0).abs() < 1.0e-3 && (back[1] - 20.0).abs() < 1.0e-3);
    }

    #[test]
    fn past_a_quarter_turn_the_sheet_faces_away() {
        assert!(Perspective::rotate_x(1.5).faces_viewer());
        assert!(!Perspective::rotate_x(1.7).faces_viewer());
        let hidden = Perspective::rotate_y(3.0).with_backface(Backface::Hidden);
        assert!(!hidden.shows());
        assert!(Perspective::rotate_y(3.0).shows());
    }
}
