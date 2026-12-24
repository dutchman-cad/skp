//! Right circular cones the file states: two arcs of different radii on one axis, or an arc and a
//! point, joined by flat sides whose edges are soft or smooth. They are found as [`Cylinder`]s are,
//! with the same checks. Nothing is fitted to points, and the faces stay as they are.

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::TAU;

use openskp::{Definition, EntityId};

use crate::cylinders::{
    arc_of, chords, clashing, flat, nearest, part_above, pick, plus, soft, spend, still_round, turn,
    unit, Cylinder, Facet, Groups, Surface, Uses, ANGLE, LEAST_TURN, NEAR,
};
use crate::map::{cross, dot, length, minus, Bounded, Side};
use crate::Point;

/// The least height of a cone, beside its larger radius. The corners of a flatter one are too near
/// one plane to say which way its sides lean.
pub(crate) const LEAST_HEIGHT: f64 = 1e-3;

/// A right circular cone, cut off at both ends or with its tip, full or partial, in the coordinates
/// of its part, in millimeters. A countersink, the chamfered rim of a round hole or rod, and a
/// tapered pin are such cones.
///
/// The faces it stands for stay in the body as they are, so it can be ignored. To use the true
/// surface, put it in place of [`Cone::faces`], and in every other face of the body put the arc in
/// place of each straight side between neighboring points of [`Cone::rims`]. Both sides of a rim then
/// follow the same curve, and a closed body stays watertight. The straight lines at the two ends of
/// a partial cone do not change, and nor does the tip, where there is one.
///
/// **At a shared rim** that is different. Where [`Cone::shared`] says so, as where a countersink meets
/// its hole, the faces beside the rim are the slanted facets of a [`Cylinder`] or of another cone,
/// and a slanted flat face can't take the arc. When the true surfaces on both sides are used, they
/// meet in the arc, and nothing else is needed. When only one is, leave the facets of the other as
/// they are, straight sides included, and close the gap at the rim with flat faces in its plane: one
/// for each straight side, between it and its arc. A caller that doesn't do this must leave faceted
/// what has a shared rim.
///
/// Each cone can be used or left on its own, whatever is done with the others and the cylinders. So
/// one that could cut through another round surface of the body, or through its facets, is not
/// reported.
///
/// The corners lie on the circles, so the facets lie inside the cone: by at most 3.4% of the radius
/// at that height, and 0.86% at SketchUp's usual 24 sides to a circle. See [`Cone::volume_change`] for
/// the difference in volume.
///
/// A placement scaled unevenly makes it no cone, unless the scale is along its axis.
/// [`Document::with_rigid_placements`](crate::Document::with_rigid_placements) leaves out those
/// that stop being one. A mirrored placement turns the sweep the other way.
#[derive(Debug, Clone, PartialEq)]
pub struct Cone {
    /// The radii of the two end circles, which differ. One is 0 when the cone ends in its tip.
    pub radii: [f64; 2],
    /// Unit vector along the axis, from the first center to the second. Either may be the wider end.
    pub axis: Point,
    /// The centers of the two end circles. The one with the radius 0 is the tip.
    pub centers: [Point; 2],
    /// Unit vector from the axis toward the first point of each rim.
    pub start: Point,
    /// The angle covered, in radians, counterclockwise about [`Cone::axis`] from [`Cone::start`].
    /// All the way around is 2 pi.
    pub sweep: f64,
    /// The faces look away from the axis, as on a pin. A countersink has them look toward it.
    pub outward: bool,
    /// The flat faces on this surface, as positions in [`Body::all_faces`](crate::Body::all_faces),
    /// in order along the sweep. Where the file has two triangles between neighboring points of the
    /// rims, both are here, one after the other, so there can be more faces than steps.
    pub faces: Vec<usize>,
    /// The corners on each end circle, in order along the sweep, exactly as the faces have them. A
    /// partial cone has one more than it has steps. A full one has as many, and the last joins the
    /// first. At a tip there is one point, the tip.
    pub rims: [Vec<Point>; 2],
    /// Whether the faces beside each rim are the slanted facets of a [`Cylinder`] or another cone,
    /// and not flat in the plane of that end. That surface is reported too, unless it had to stay
    /// faceted. Never at a tip.
    pub shared: [bool; 2],
}

impl Cone {
    /// The distance between the two centers.
    pub fn height(&self) -> f64 {
        let [low, high] = self.centers;
        length(minus(high, low))
    }

    /// How much the volume of a closed body grows, in cubic millimeters, when this surface takes
    /// the place of its faces. It is negative for a hole.
    pub fn volume_change(&self) -> f64 {
        // Cut across the axis at the height z, a facet is a straight line between two points at the
        // radius r(z), as its corners are at the same two angles on both rims. So the gap between it
        // and the cone is the sliver between a chord and its arc, whose area is
        // r(z)^2 (t - sin t) / 2 for a facet that turns by t. Only r depends on z. It goes straight
        // from a to b over the height h, and the integral of r(z)^2 is then h (a^2 + a b + b^2) / 3.
        // With a = b that is what a cylinder has, and with b = 0 a third of it.
        let ([a, b], (center, _)) = (self.radii, self.widest());
        let slivers: f64 = self
            .chords()
            .map(|(p, q)| {
                let (u, v) = (self.radial(p, center), self.radial(q, center));
                let turn = turn(u, v, self.axis).abs();
                (turn - turn.sin()) / 2.0
            })
            .sum();
        let sign = if self.outward { 1.0 } else { -1.0 };
        sign * slivers * self.height() * (a * a + a * b + b * b) / 3.0
    }

    /// The center and the radius of the wider end.
    fn widest(&self) -> (Point, f64) {
        let ([low, high], [a, b]) = (self.centers, self.radii);
        if a >= b {
            (low, a)
        } else {
            (high, b)
        }
    }

    /// The straight sides along the wider rim.
    fn chords(&self) -> impl Iterator<Item = (Point, Point)> + '_ {
        let ([low, high], [a, b]) = (&self.rims, self.radii);
        let rim = if a >= b { low } else { high };
        let full = self.sweep >= TAU - ANGLE;
        chords(rim, rim.len().saturating_sub(usize::from(!full)))
    }

    /// Where a point is from `center`, across the axis.
    fn radial(&self, point: Point, center: Point) -> Point {
        flat(minus(point, center), self.axis)
    }

    /// Whether no edge comes between the facets and the true surface, where it would cross it.
    fn clear_of(&self, segments: &[(Point, Point)], work: &mut usize) -> bool {
        if !spend(work, self.faces.len().saturating_mul(segments.len())) {
            return false;
        }
        let (center, radius) = self.widest();
        self.chords().all(|(a, b)| {
            let (u, v) = (self.radial(a, center), self.radial(b, center));
            let toward = unit(plus(u, v));
            // The middle of a facet is as much nearer to the axis than the cone at every height.
            let share = dot(u, toward) / radius;
            segments
                .iter()
                .all(|&(p, q)| !self.crosses(toward, share, p, q))
        })
    }

    /// Whether the line from `p` to `q` passes beyond the facet toward `toward`, whose middle is at
    /// `share` of the radius, and inside the cone.
    fn crosses(&self, toward: Point, share: f64, p: Point, q: Point) -> bool {
        let ([center, _], [first, second]) = (self.centers, self.radii);
        let (height, tolerance) = (self.height(), first.max(second) * NEAR);
        let (p, step) = (minus(p, center), minus(q, p));
        // All of these change evenly along the line: how high it is, and the radius there.
        let (up, rise) = (dot(p, self.axis), dot(step, self.axis));
        let grown = (second - first) / height;
        let (radius, widen) = (first + grown * up, grown * rise);
        let above = [
            (up + tolerance, rise),
            (height + tolerance - up, -rise),
            (
                dot(p, toward) - share * radius - tolerance,
                dot(step, toward) - share * widen,
            ),
            (radius - tolerance, widen),
        ];
        let Some((low, high)) = part_above(above) else {
            return false;
        };
        let (p, step) = (flat(p, self.axis), flat(step, self.axis));
        let inside = |at: f64| {
            let point = plus(p, step.map(|value| value * at));
            length(point) < radius - tolerance + widen * at
        };
        // The distance from the axis squared less the radius squared is a parabola along the line.
        // It is lowest at an end, or where it turns when it opens upward.
        let opens = dot(step, step) - widen * widen;
        let turns = -(dot(p, step) - (radius - tolerance) * widen) / opens;
        inside(low) || inside(high) || (opens > 0.0 && inside(turns.clamp(low, high)))
    }

    /// The low and high corners of a box around the whole circles of both ends.
    fn bounds(&self) -> (Point, Point) {
        let ([one, two], [a, b]) = (self.centers, self.radii);
        let widest = a.max(b);
        let reach = |radius: f64, i: usize| {
            let along = pick(self.axis, i);
            radius * (1.0 - along * along).max(0.0).sqrt() + widest * NEAR
        };
        let low = [0, 1, 2].map(|i| (pick(one, i) - reach(a, i)).min(pick(two, i) - reach(b, i)));
        let high = [0, 1, 2].map(|i| (pick(one, i) + reach(a, i)).max(pick(two, i) + reach(b, i)));
        (low, high)
    }

    /// The cone moved by the linear map `apply`, which must not mirror, or nothing when it is then
    /// no right circular cone.
    pub(crate) fn transformed(&self, apply: impl Fn(Point) -> Point) -> Option<Cone> {
        let (axis, start, size) = still_round(self.axis, self.start, &apply)?;
        let moved = |points: &Vec<Point>| points.iter().map(|&p| apply(p)).collect();
        let [low, high] = &self.rims;
        Some(Cone {
            radii: self.radii.map(|radius| radius * size),
            axis,
            centers: self.centers.map(&apply),
            start,
            rims: [moved(low), moved(high)],
            faces: self.faces.clone(),
            ..*self
        })
    }

    /// About how much memory a copy takes.
    pub(crate) fn bytes(&self) -> usize {
        let [low, high] = &self.rims;
        size_of::<Cone>()
            + size_of_val(self.faces.as_slice())
            + size_of_val(low.as_slice())
            + size_of_val(high.as_slice())
    }
}

/// A triangle with one side on an arc.
pub(crate) struct Triangle {
    face: usize,
    arc: EntityId,
    chord: Side,
    /// The next side around, and the one after it.
    others: [Side; 2],
}

pub(crate) fn triangle(definition: &Definition, index: usize, face: &Bounded) -> Option<Triangle> {
    let &[a, b, c] = face.edges.as_slice() else {
        return None;
    };
    if !face.face.holes.is_empty() {
        return None;
    }
    let arc = |side: Side| arc_of(definition, side);
    let mut turned = [(a, [b, c]), (b, [c, a]), (c, [a, b])].into_iter();
    turned.find_map(|(chord, others)| {
        // With two sides on arcs, which one runs along the cone is not certain.
        let plain = others.iter().all(|&side| arc(side).is_none());
        let arc = arc(chord).filter(|_| plain)?;
        Some(Triangle {
            face: index,
            arc,
            chord,
            others,
        })
    })
}

/// Triangles between an arc and a point, by the arc and the vertex, with where that is.
pub(crate) type Tips = BTreeMap<(EntityId, EntityId), (Point, Vec<Facet>)>;

/// Sorts triangles into facets. Two that share a diagonal between two arcs are one facet, added to
/// `groups`. Every other one may lead to a tip.
///
/// Two triangles in one plane are mostly one face by now, whether the diagonal was soft or hard. They
/// stay apart where joining them was not certain, and where a facet slightly out of its plane was
/// split. So the diagonal need not be soft here either.
pub(crate) fn strips(
    definition: &Definition,
    triangles: &[Triangle],
    uses: &Uses,
    groups: &mut Groups,
) -> Tips {
    let at: HashMap<usize, usize> = triangles
        .iter()
        .enumerate()
        .map(|(index, triangle)| (triangle.face, index))
        .collect();
    // The other half of a facet, and the diagonal. Nothing when either side could lead to it.
    let half = |triangle: &Triangle| -> Option<(usize, EntityId)> {
        let mut found = None;
        for side in triangle.others {
            let Some(&[a, b]) = uses.get(&side.edge).map(Vec::as_slice) else {
                continue;
            };
            let beside = if a == triangle.face { b } else { a };
            let Some(&index) = at.get(&beside) else {
                continue;
            };
            let next = triangles.get(index)?;
            if next.arc != triangle.arc && parallel(next.chord, triangle.chord) {
                if found.is_some() {
                    return None;
                }
                found = Some((index, side.edge));
            }
        }
        found
    };
    let halves: Vec<_> = triangles.iter().map(half).collect();
    let mut tips = Tips::new();
    for (index, triangle) in triangles.iter().enumerate() {
        let other = halves.get(index).copied().flatten();
        let other = other.filter(|&(other, diagonal)| {
            halves.get(other).copied().flatten() == Some((index, diagonal))
        });
        let Some((other, diagonal)) = other else {
            let [next, last] = triangle.others;
            if soft(definition, next) && soft(definition, last) {
                let (tip, point) = next.to;
                let facets = tips.entry((triangle.arc, tip));
                let (_, facets) = facets.or_insert_with(|| (point, Vec::new()));
                facets.push(Facet {
                    face: triangle.face,
                    second: None,
                    chords: [Some(triangle.chord), None],
                    generators: [next.edge, last.edge],
                });
            }
            continue;
        };
        // Once for both halves, from the one on the first arc.
        let Some(other) = triangles.get(other).filter(|o| triangle.arc < o.arc) else {
            continue;
        };
        let rest = |half: &Triangle| {
            let mut sides = half.others.into_iter();
            sides.find(|side| side.edge != diagonal && soft(definition, *side))
        };
        if let (Some(g), Some(h)) = (rest(triangle), rest(other)) {
            let arcs = (triangle.arc, other.arc);
            groups.entry(arcs).or_default().push(Facet {
                face: triangle.face,
                second: Some(other.face),
                chords: [Some(triangle.chord), Some(other.chord)],
                generators: [g.edge, h.edge],
            });
        }
    }
    tips
}

/// Whether two straight sides run along one line, either way. Those of neighboring facets are at
/// least [`LEAST_TURN`] apart.
fn parallel(one: Side, two: Side) -> bool {
    let [u, v] = [one, two].map(|side| minus(side.to.1, side.from.1));
    length(cross(u, v)) <= LEAST_TURN / 4.0 * length(u) * length(v)
}

/// Those of `joined` and `cones` that can each be used alone or with any of the others, and with
/// `settled`, the cylinders that are kept whatever is found here. So where one of these and a settled
/// one could cross, only the settled one is kept.
pub(crate) fn sound(
    settled: &[Cylinder],
    joined: Vec<Cylinder>,
    cones: Vec<Cone>,
    near: &[(Point, Point)],
    work: &mut usize,
) -> (Vec<Cylinder>, Vec<Cone>) {
    if joined.is_empty() && cones.is_empty() {
        return Default::default();
    }
    let all: Vec<Any> = settled
        .iter()
        .map(Any::Settled)
        .chain(joined.iter().map(Any::Cylinder))
        .chain(cones.iter().map(Any::Cone))
        .collect();
    let Some(clashing) = clashing(&all, work) else {
        return Default::default();
    };
    drop(all);
    let mut clashing = clashing.into_iter().skip(settled.len());
    let joined = joined
        .into_iter()
        .zip(clashing.by_ref())
        .filter(|(found, clashes)| !clashes && found.clear_of(near, work))
        .map(|(found, _)| found)
        .collect();
    let cones = cones
        .into_iter()
        .zip(clashing)
        .filter(|(found, clashes)| !clashes && found.clear_of(near, work))
        .map(|(found, _)| found)
        .collect();
    (joined, cones)
}

/// Any round surface of a body.
enum Any<'a> {
    /// One of the cylinders already known not to cross each other.
    Settled(&'a Cylinder),
    Cylinder(&'a Cylinder),
    Cone(&'a Cone),
}

impl Any<'_> {
    fn frustum(&self) -> Frustum {
        match self {
            Any::Settled(found) | Any::Cylinder(found) => Frustum::of_cylinder(found),
            Any::Cone(found) => Frustum::of_cone(found),
        }
    }
}

impl Surface for Any<'_> {
    fn bounds(&self) -> (Point, Point) {
        match self {
            Any::Settled(found) | Any::Cylinder(found) => Surface::bounds(*found),
            Any::Cone(found) => found.bounds(),
        }
    }

    fn count(&self) -> usize {
        match self {
            Any::Settled(found) | Any::Cylinder(found) => found.faces.len(),
            Any::Cone(found) => found.faces.len(),
        }
    }

    fn clashes(&self, other: &Self) -> bool {
        match (self, other) {
            (Any::Settled(_), Any::Settled(_)) => false,
            (Any::Settled(one) | Any::Cylinder(one), Any::Settled(two) | Any::Cylinder(two)) => {
                Surface::clashes(*one, *two)
            }
            _ => self.frustum().clashes(&other.frustum()),
        }
    }
}

/// The shape of a cylinder or a cone, to hold two of them against each other. Whatever is between
/// the facets and the true surface is in the space the surface spans, that between its two arcs and
/// the straight lines that join their ends, and outside [`Frustum::share`] of the radius.
struct Frustum {
    centers: [Point; 2],
    radii: [f64; 2],
    axis: Point,
    height: f64,
    start: Point,
    sweep: f64,
    /// How near the facets come to the axis, beside the radius at that height.
    share: f64,
}

impl Frustum {
    fn of_cylinder(found: &Cylinder) -> Self {
        let ([rim, _], [center, _]) = (&found.rims, found.centers);
        let sides = chords(rim, found.faces.len());
        Frustum {
            centers: found.centers,
            radii: [found.radius; 2],
            axis: found.axis,
            height: found.height(),
            start: found.start,
            sweep: found.sweep,
            share: share(sides, center, found.axis, found.radius),
        }
    }

    fn of_cone(found: &Cone) -> Self {
        let (center, radius) = found.widest();
        Frustum {
            centers: found.centers,
            radii: found.radii,
            axis: found.axis,
            height: found.height(),
            start: found.start,
            sweep: found.sweep,
            share: share(found.chords(), center, found.axis, radius),
        }
    }

    /// Whether the true surface of one could cross that of the other, or its facets. Surfaces that
    /// only touch don't. It is `true` where that is not certain, so some that are apart are missed.
    fn clashes(&self, other: &Frustum) -> bool {
        let ([a, b], [c, d]) = (self.radii, other.radii);
        let tolerance = a.max(b).max(c).max(d) * NEAR;
        if length(cross(self.axis, other.axis)) <= ANGLE {
            return self.clashes_along(other, tolerance);
        }
        !(self.apart(other, tolerance)
            || self.holds(other, tolerance)
            || other.holds(self, tolerance))
    }

    /// [`Frustum::clashes`] for parallel axes. Every cut across them goes through two circles whose
    /// radii change evenly along the axis, while the distance between the centers stays. So what is
    /// told by comparing such lengths holds all along when it holds at both ends.
    fn clashes_along(&self, other: &Frustum, tolerance: f64) -> bool {
        let ([base, _], [from, _]) = (self.centers, other.centers);
        let [first, second] = other
            .centers
            .map(|center| dot(minus(center, base), self.axis));
        let low = first.min(second).max(0.0);
        let high = first.max(second).min(self.height);
        if low > high + tolerance {
            return false;
        }
        let between = flat(minus(from, base), self.axis);
        let distance = length(between);
        let cuts = [low, high].map(|at| {
            let along = if first < second {
                at - first
            } else {
                first - at
            };
            (self.radius_at(at), other.radius_at(along))
        });
        let all = |holds: &dyn Fn(f64, f64) -> bool| cuts.iter().all(|&(r, s)| holds(r, s));
        // One goes on where the other ends, on the same circle.
        let touching = high - low <= tolerance;
        if touching && distance <= tolerance && all(&|r, s| (r - s).abs() <= tolerance) {
            return false;
        }
        // One is inside the facets of the other.
        let nested = all(&|r, s| distance + s < self.share * r - tolerance)
            || all(&|r, s| distance + r < other.share * s - tolerance);
        if nested {
            return false;
        }
        // A line comes between the two arcs, at every height. It may move evenly from one to the
        // next.
        let (one, two) = (self.middle(), other.middle());
        let back = one.map(|value| -value);
        ![between, two, back, minus(two, one)].iter().any(|&toward| {
            let toward = unit(flat(toward, self.axis));
            let away = toward.map(|value| -value);
            let (reach, reached) = (self.facing(toward), other.facing(away));
            let gap = dot(between, toward);
            all(&|r, s| r * reach + s * reached <= gap + tolerance)
        })
    }

    /// The radius at a height above the first center, kept between the two ends.
    fn radius_at(&self, height: f64) -> f64 {
        let [first, second] = self.radii;
        first + (second - first) * (height / self.height).clamp(0.0, 1.0)
    }

    /// From the axis toward the middle of the sweep.
    fn middle(&self) -> Point {
        let (sin, cos) = (self.sweep / 2.0).sin_cos();
        let across = cross(self.axis, self.start);
        plus(
            self.start.map(|value| value * cos),
            across.map(|value| value * sin),
        )
    }

    /// How far the arc of radius one reaches along the unit vector `toward`, from its center.
    fn facing(&self, toward: Point) -> f64 {
        let across = flat(toward, self.axis);
        let size = length(across);
        if self.sweep >= TAU - ANGLE {
            return size;
        }
        let angle = turn(self.start, across, self.axis).rem_euclid(TAU);
        if angle <= self.sweep {
            return size;
        }
        // The nearer end of the sweep.
        size * (angle - self.sweep).min(TAU - angle).cos()
    }

    /// How far the surface reaches along the unit vector `toward`.
    fn most(&self, toward: Point) -> f64 {
        let ([one, two], [a, b]) = (self.centers, self.radii);
        let facing = self.facing(toward);
        (dot(one, toward) + a * facing).max(dot(two, toward) + b * facing)
    }

    /// The direction the side of the whole cone looks in, on the side of `toward`.
    fn side(&self, toward: Point) -> Point {
        let [first, second] = self.radii;
        let out = unit(flat(toward, self.axis)).map(|value| value * self.height);
        unit(minus(out, self.axis.map(|value| value * (second - first))))
    }

    /// Whether a plane surely comes between the two surfaces. Only a few are tried: across the
    /// shortest line between the axes, along the side of either one there, and at the ends.
    fn apart(&self, other: &Frustum, tolerance: f64) -> bool {
        let opposite = |v: Point| v.map(|value| -value);
        let toward = nearest(
            (self.centers, self.axis, self.height),
            (other.centers, other.axis, other.height),
        );
        // Not numbers when the axes meet, and then no comparison holds.
        let tried = [
            toward,
            self.side(toward),
            opposite(other.side(opposite(toward))),
            self.axis,
            opposite(self.axis),
            other.axis,
            opposite(other.axis),
        ];
        tried.iter().any(|&toward| {
            let start = -other.most(opposite(toward));
            start - self.most(toward) > tolerance
        })
    }

    /// Whether all of the other whole cone is inside the facets of this one, seen along its axis,
    /// as if this one went on both ways.
    fn holds(&self, other: &Frustum, tolerance: f64) -> bool {
        let ([base, _], [first, second]) = (self.centers, self.radii);
        let grown = (second - first) / self.height;
        // How far the circles of the other one reach along this axis, beside their radii.
        let tilt = length(cross(self.axis, other.axis));
        other.centers.iter().zip(other.radii).all(|(&center, s)| {
            let from = minus(center, base);
            let least = first + grown * dot(from, self.axis) - grown.abs() * tilt * s;
            length(flat(from, self.axis)) + s < self.share * least - tolerance
        })
    }
}

/// How near the middles of these straight sides come to `center`, beside `radius`.
fn share(
    sides: impl Iterator<Item = (Point, Point)>,
    center: Point,
    axis: Point,
    radius: f64,
) -> f64 {
    let reach = sides.map(|(a, b)| {
        let [u, v] = [a, b].map(|point| flat(minus(point, center), axis));
        dot(u, unit(plus(u, v)))
    });
    reach.fold(radius, f64::min) / radius
}
