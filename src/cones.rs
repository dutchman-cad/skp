//! Right circular cones the file states: two arcs of different radii on one axis, or an arc and a
//! point, joined by flat sides whose edges are soft or smooth. They are found as [`Cylinder`]s are,
//! with the same checks. Nothing is fitted to points, and the faces stay as they are.

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::TAU;

use openskp::{Definition, EntityId};

use crate::cylinders::{
    arc_of, chords, clashing, flat, nearest, part_above, pick, plus, soft, spend, still_round,
    turn, unit, Cylinder, Facet, Groups, Surface, Uses, ANGLE, LEAST_TURN, NEAR,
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
/// place of each straight side between neighboring points of [`Cone::rims`]. Both sides of a rim
/// then follow the same curve, and a closed body stays watertight. The straight lines at the two
/// ends of a partial cone do not change, and nor does the tip, where there is one.
///
/// **At a shared rim** that is different. Where [`Cone::shared`] says so, as where a countersink
/// meets its hole, the faces beside the rim are the slanted facets of a [`Cylinder`] or of another
/// cone, and a slanted flat face can't take the arc. When the true surfaces on both sides are used,
/// they meet in the arc, and nothing else is needed. When only one is, leave the facets of the
/// other as they are, straight sides included, and close the gap at the rim with flat faces in its
/// plane: one for each straight side, between it and its arc. A caller that doesn't do this must
/// leave faceted what has a shared rim.
///
/// A rim is shared only where it is a hard edge. A soft or smooth one says that one surface goes on
/// over it, as on a ball or a rounded rim made of rings. Those stay faceted, unless they are part of
/// a ball or a ring, as at [`Turned`](crate::Turned).
///
/// Each cone can be used or left on its own, whatever is done with the others and the cylinders. So
/// one that could cut through another round surface of the body, or through its facets, is not
/// reported. One that goes with part of a ball or a ring can't, so it is not in
/// [`Body::cones`](crate::Body::cones), but in
/// [`Turned::beside_cones`](crate::Turned::beside_cones).
///
/// The corners lie on the circles, so the facets lie inside the cone: by at most 3.4% of the radius
/// at that height, and 0.86% at SketchUp's usual 24 sides to a circle. See [`Cone::volume_change`]
/// for the difference in volume.
///
/// A placement scaled unevenly makes it no cone, unless the scale is along its axis.
/// [`Document::with_rigid_placements`](crate::Document::with_rigid_placements) leaves out those
/// that stop being one. A mirrored placement turns the sweep the other way.
#[derive(Debug, Clone, PartialEq)]
pub struct Cone {
    /// The radii of the two end circles, which differ. One is 0 when the cone ends in its tip.
    pub radii: [f64; 2],
    /// Unit vector along the axis, from the first center to the second. Either may be the wider
    /// end.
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
    /// faceted. Never at a tip, and never in [`Turned::beside_cones`](crate::Turned::beside_cones),
    /// whose set says what goes together.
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
        // radius r(z), as its corners are at the same two angles on both rims. So the gap between
        // it and the cone is the sliver between a chord and its arc, whose area is r(z)^2 (t - sin
        // t) / 2 for a facet that turns by t. Only r depends on z. It goes straight from a to b
        // over the height h, and the integral of r(z)^2 is then h (a^2 + a b + b^2) / 3. With a = b
        // that is what a cylinder has, and with b = 0 a third of it.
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
    pub(crate) fn widest(&self) -> (Point, f64) {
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

    /// How far a facet is from the true surface at most.
    pub(crate) fn gap(&self) -> f64 {
        let (center, radius) = self.widest();
        let turns = self.chords().map(|(a, b)| {
            let (u, v) = (self.radial(a, center), self.radial(b, center));
            turn(u, v, self.axis).abs()
        });
        radius * (1.0 - (turns.fold(0.0, f64::max) / 2.0).cos())
    }

    /// Where a point is from `center`, across the axis.
    fn radial(&self, point: Point, center: Point) -> Point {
        flat(minus(point, center), self.axis)
    }

    /// Whether no edge comes between the facets and the true surface, where it would cross it.
    pub(crate) fn clear_of(&self, segments: &[(Point, Point)], work: &mut usize) -> bool {
        if !spend(work, self.faces.len().saturating_mul(segments.len())) {
            return false;
        }
        let (center, radius) = self.widest();
        // An edge that is nowhere between the two ends crosses at no facet.
        let beside: Vec<(Point, Point)> = segments
            .iter()
            .copied()
            .filter(|&(p, q)| part_above(self.between(p, q)).is_some())
            .collect();
        self.chords().all(|(a, b)| {
            let (u, v) = (self.radial(a, center), self.radial(b, center));
            let toward = unit(plus(u, v));
            // The middle of a facet is as much nearer to the axis than the cone at every height.
            let share = dot(u, toward) / radius;
            beside
                .iter()
                .all(|&(p, q)| !self.crosses(toward, share, p, q))
        })
    }

    /// How far above the lower end and below the upper end the line from `p` to `q` starts, and how
    /// both change along it, for [`part_above`].
    fn between(&self, p: Point, q: Point) -> [(f64, f64); 2] {
        let ([center, _], [first, second]) = (self.centers, self.radii);
        let tolerance = first.max(second) * NEAR;
        let up = dot(minus(p, center), self.axis);
        let rise = dot(minus(q, p), self.axis);
        [
            (up + tolerance, rise),
            (self.height() + tolerance - up, -rise),
        ]
    }

    /// Whether the line from `p` to `q` passes beyond the facet toward `toward`, whose middle is at
    /// `share` of the radius, and inside the cone.
    fn crosses(&self, toward: Point, share: f64, p: Point, q: Point) -> bool {
        let ([center, _], [first, second]) = (self.centers, self.radii);
        let (height, tolerance) = (self.height(), first.max(second) * NEAR);
        let [lower, upper] = self.between(p, q);
        let (p, step) = (minus(p, center), minus(q, p));
        // All of these change evenly along the line: how high it is, and the radius there.
        let (up, rise) = (dot(p, self.axis), dot(step, self.axis));
        let grown = (second - first) / height;
        let (radius, widen) = (first + grown * up, grown * rise);
        let above = [
            lower,
            upper,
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
    pub(crate) fn bounds(&self) -> (Point, Point) {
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
/// Two triangles in one plane are mostly one face by now, whether the diagonal was soft or hard.
/// They stay apart where joining them was not certain, and where a facet slightly out of its plane
/// was split. So the diagonal need not be soft here either.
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
/// `settled`, the cylinders that are kept whatever is found here. So where one of these and a
/// settled one could cross, only the settled one is kept.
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

/// Whether a cylinder and a cone could cut through each other, or through each other's facets.
pub(crate) fn may_cross(cylinder: &Cylinder, cone: &Cone) -> bool {
    Any::Cylinder(cylinder).clashes(&Any::Cone(cone))
}

/// Whether two cones could.
pub(crate) fn both_may_cross(one: &Cone, two: &Cone) -> bool {
    Any::Cone(one).clashes(&Any::Cone(two))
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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use std::f64::consts::PI;

    use super::*;
    use crate::cylinders::tests::{close, crossing, holed, lines_about, surface, Shape};
    use crate::{Body, Instance, Limits};

    fn reversed(ring: &[usize]) -> Vec<usize> {
        ring.iter().rev().copied().collect()
    }

    /// A closed solid turned about the z axis, with `n` soft sides at each step, through circles
    /// of these radii at these heights. A radius of zero is a tip.
    fn turned(levels: &[[f64; 2]], n: usize) -> Shape {
        let mut shape = Shape::default();
        let rings: Vec<Vec<usize>> = levels
            .iter()
            .map(|&[radius, z]| {
                let center = [0.0, 0.0, z];
                if radius == 0.0 {
                    return vec![shape.corner(center)];
                }
                let ring = shape.ring(center, radius, n, 0.0);
                shape.circle(&ring, center, radius);
                ring
            })
            .collect();
        for pair in rings.windows(2) {
            let (low, high) = (&pair[0], &pair[1]);
            for i in 0..n {
                let j = (i + 1) % n;
                match (low.len(), high.len()) {
                    (1, _) => shape.face(&[vec![low[0], high[j], high[i]]]),
                    (_, 1) => shape.face(&[vec![low[i], low[j], high[0]]]),
                    _ => shape.face(&[vec![low[i], low[j], high[j], high[i]]]),
                }
                shape.edge(low[i % low.len()], high[i % high.len()]).soft = true;
            }
        }
        let (low, high) = (&rings[0], &rings[rings.len() - 1]);
        if low.len() > 1 {
            shape.face(&[reversed(low)]);
        }
        if high.len() > 1 {
            shape.face(std::slice::from_ref(high));
        }
        shape
    }

    /// How many cylinders and cones there are.
    fn counts(body: &Body) -> (usize, usize) {
        (body.cylinders.len(), body.cones.len())
    }

    /// How much larger a cone is than the pyramid with `n` sides inside it.
    fn gain(n: usize, [a, b]: [f64; 2], height: f64) -> f64 {
        let step = TAU / n as f64;
        n as f64 * (step - step.sin()) / 2.0 * height * (a * a + a * b + b * b) / 3.0
    }

    /// The volume between the facets and the true surface, added up from small pieces.
    fn added_up(cone: &Cone) -> f64 {
        const STEPS: usize = 400;
        let [first, second] = cone.radii;
        let (center, _) = cone.widest();
        let middle = |i: usize| (i as f64 + 0.5) / STEPS as f64;
        let mut sum = 0.0;
        for (a, b) in cone.chords() {
            let (u, v) = (cone.radial(a, center), cone.radial(b, center));
            let turn = turn(u, v, cone.axis);
            for i in 0..STEPS {
                let radius = first + (second - first) * middle(i);
                for j in 0..STEPS {
                    // From the facet out to the cone, in this direction.
                    let angle = turn * (middle(j) - 0.5);
                    let facet = radius * (turn / 2.0).cos() / angle.cos();
                    sum += (radius * radius - facet * facet) / 2.0 * turn;
                }
            }
        }
        sum * cone.height() / (STEPS * STEPS) as f64
    }

    /// Checks that the rims go counterclockwise about the axis, side by side, on their circles.
    fn assert_in_order(cone: &Cone) {
        let up = minus(cone.centers[1], cone.centers[0]);
        assert!(close(dot(up, cone.axis), cone.height()));
        for ((rim, center), radius) in cone.rims.iter().zip(cone.centers).zip(cone.radii) {
            if radius == 0.0 {
                assert_eq!(rim, &[center]);
                continue;
            }
            for pair in rim.windows(2) {
                let (u, v) = (cone.radial(pair[0], center), cone.radial(pair[1], center));
                assert!(turn(u, v, cone.axis) > 0.0);
                assert!(close(length(u), radius) && close(length(v), radius));
            }
            let first = unit(cone.radial(rim[0], center));
            assert!(length(minus(first, cone.start)) < 1e-6);
        }
    }

    #[test]
    fn a_tapered_pin_is_a_full_cone_and_keeps_its_faces() {
        let levels = [[10.0, 0.0], [8.0, 20.0]];
        let body = turned(&levels, 24).body();
        let plain = turned(&levels, 24).read(false).parts.remove(0);
        assert!(body.closed && plain.bodies[0].cones.is_empty());
        assert_eq!(body.faces, plain.bodies[0].faces);
        assert_eq!(counts(&body), (0, 1));
        let found = &body.cones[0];
        assert_in_order(found);
        assert!(found.outward && found.shared == [false; 2]);
        assert_eq!((found.sweep, found.faces.len()), (TAU, 24));
        assert!(close(found.radii[0] + found.radii[1], 18.0));
        for (i, &face) in found.faces.iter().enumerate() {
            let outer = &body.faces[face].outer;
            for rim in &found.rims {
                assert!(outer.contains(&rim[i]) && outer.contains(&rim[(i + 1) % 24]));
            }
        }
        assert!(close(found.volume_change(), gain(24, [10.0, 8.0], 20.0)));
    }

    #[test]
    fn the_change_in_volume_is_what_the_pieces_add_up_to() {
        for levels in [[[10.0, 0.0], [8.0, 20.0]], [[10.0, 0.0], [0.0, 15.0]]] {
            let body = turned(&levels, 12).body();
            let found = &body.cones[0];
            let (change, sum) = (found.volume_change(), added_up(found));
            assert!((change - sum).abs() < 1e-4 * change, "{change} {sum}");
        }
    }

    #[test]
    fn a_cone_may_end_in_its_tip_either_way_up() {
        for levels in [[[10.0, 0.0], [0.0, 15.0]], [[0.0, 0.0], [10.0, 15.0]]] {
            let body = turned(&levels, 24).body();
            assert!(body.closed);
            assert_eq!(counts(&body), (0, 1));
            let found = &body.cones[0];
            assert_in_order(found);
            assert!(found.outward && close(found.height(), 15.0));
            assert_eq!(found.faces.len(), 24);
            let mut sizes = [found.rims[0].len(), found.rims[1].len()];
            sizes.sort_unstable();
            assert_eq!(sizes, [1, 24]);
            assert!(close(found.volume_change(), gain(24, [10.0, 0.0], 15.0)));
        }
    }

    /// A 40 x 30 x 10 mm plate with a hole of radius 5, widened to 8 over the top 3 mm.
    fn countersunk() -> Shape {
        let mut shape = Shape::default();
        let mut outline = |z| {
            [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]]
                .map(|[x, y]| shape.corner([x, y, z]))
                .to_vec()
        };
        let (low, high) = (outline(0.0), outline(10.0));
        let rings = [[5.0, 0.0], [5.0, 7.0], [8.0, 10.0]].map(|[radius, z]| {
            let center = [20.0, 15.0, z];
            let ring = shape.ring(center, radius, 24, 0.0);
            shape.circle(&ring, center, radius);
            ring
        });
        shape.sides(&low, &high);
        for pair in rings.windows(2) {
            shape.sides(&reversed(&pair[0]), &reversed(&pair[1]));
            shape.soften(&pair[0], &pair[1]);
        }
        shape.face(&[reversed(&low), rings[0].clone()]);
        shape.face(&[high, reversed(&rings[2])]);
        shape
    }

    #[test]
    fn a_countersunk_hole_is_a_cylinder_and_a_cone_with_one_shared_rim() {
        let body = countersunk().body();
        assert!(body.closed);
        assert_eq!(counts(&body), (1, 1));
        let (hole, sink) = (&body.cylinders[0], &body.cones[0]);
        assert_in_order(sink);
        assert!(!hole.outward && !sink.outward);
        assert!(close(sink.volume_change(), -gain(24, [5.0, 8.0], 3.0)));
        // Only the rims halfway up are shared, and they have the same corners.
        let shared = |shared: [bool; 2], rims: &[Vec<Point>; 2], centers: [Point; 2]| {
            let ends: Vec<usize> = (0..2).filter(|&end| shared[end]).collect();
            assert_eq!(ends.len(), 1);
            assert!(close(centers[ends[0]][2], 7.0));
            rims[ends[0]].clone()
        };
        let one = shared(hole.shared, &hole.rims, hole.centers);
        let two = shared(sink.shared, &sink.rims, sink.centers);
        assert_eq!(one.len(), two.len());
        assert!(one.iter().all(|point| two.contains(point)));
    }

    #[test]
    fn a_plain_hole_shares_no_rim() {
        let body = holed([20.0, 15.0], 0.0).body();
        assert_eq!(counts(&body), (1, 0));
        assert_eq!(body.cylinders[0].shared, [false; 2]);
    }

    #[test]
    fn a_chamfered_rod_is_a_cylinder_between_cones() {
        let one = turned(&[[10.0, 0.0], [10.0, 18.0], [8.0, 20.0]], 24).body();
        assert_eq!(counts(&one), (1, 1));
        let both = [[8.0, 0.0], [10.0, 2.0], [10.0, 18.0], [8.0, 20.0]];
        let both = turned(&both, 24).body();
        assert!(both.closed);
        assert_eq!(counts(&both), (1, 2));
        assert_eq!(both.cylinders[0].shared, [true; 2]);
        // Two cones that meet at their narrow ends.
        let waist = turned(&[[10.0, 0.0], [5.0, 10.0], [10.0, 20.0]], 24).body();
        assert_eq!(counts(&waist), (0, 2));
    }

    #[test]
    fn a_rim_with_cones_on_the_same_side_of_it_keeps_both_faceted() {
        // A cup with a sharp edge: a rod with a hollow cone that starts at its very rim.
        let levels = [[10.0, 0.0], [10.0, 20.0], [0.0, 10.0]];
        let body = turned(&levels, 24).body();
        assert!(body.closed);
        assert_eq!(counts(&body), (0, 0));
    }

    #[test]
    fn a_rod_with_a_point_is_a_cylinder_and_a_cone_with_its_tip() {
        // The bottom of a drilled hole is this from the inside.
        let body = turned(&[[10.0, 0.0], [10.0, 20.0], [0.0, 26.0]], 24).body();
        assert!(body.closed);
        assert_eq!(counts(&body), (1, 1));
        let (rod, point) = (&body.cylinders[0], &body.cones[0]);
        assert_in_order(point);
        for end in 0..2 {
            assert_eq!(rod.shared[end], close(rod.centers[end][2], 20.0));
            assert_eq!(point.shared[end], close(point.centers[end][2], 20.0));
        }
        assert!(close(point.volume_change(), gain(24, [10.0, 0.0], 6.0)));
    }

    #[test]
    fn a_ball_of_rings_is_no_stack_of_cones() {
        let levels: Vec<[f64; 2]> = (0..=6)
            .map(|i| {
                let (sin, cos) = (PI / 6.0 * f64::from(i)).sin_cos();
                [if i % 6 == 0 { 0.0 } else { 10.0 * sin }, -10.0 * cos]
            })
            .collect();
        let hard = turned(&levels, 24).body();
        assert!(hard.closed);
        assert_eq!(counts(&hard), (0, 6));
        for smooth in [false, true] {
            let mut ball = turned(&levels, 24);
            for edge in ball.definition.edges.values_mut() {
                (edge.soft, edge.smooth) = (!smooth, smooth);
            }
            let body = ball.body();
            assert!(body.closed);
            assert_eq!(counts(&body), (0, 0));
        }
    }

    #[test]
    fn a_countersink_needs_a_hard_rim_and_a_round_hole_beside_it() {
        // The corners of the hole are 8 to 31 at the bottom, and 32 to 55 where it widens.
        let mut soft = countersunk();
        soft.edge(35, 36).soft = true;
        let mut hard_side = countersunk();
        hard_side.edge(11, 35).soft = false;
        // One surface goes on over a soft rim. And beside flat sides, the other has nothing round to
        // meet at the rim.
        for shape in [soft, hard_side] {
            let body = shape.body();
            assert!(body.closed);
            assert_eq!(counts(&body), (0, 0));
        }
        // At the bottom, where the face beside it is flat, a soft rim changes nothing.
        let mut bottom = countersunk();
        bottom.edge(11, 12).soft = true;
        assert_eq!(counts(&bottom.body()), (1, 1));
    }

    #[test]
    fn a_hollow_cone_faces_its_axis_in_every_placement() {
        let mut shape = turned(&[[10.0, 0.0], [4.0, 20.0]], 24);
        // Every face of the bar looks into it, and a box is around it.
        for face in shape.definition.faces.values_mut() {
            for around in &mut face.loops {
                around.reverse();
                around.iter_mut().for_each(|used| used.orientation *= -1);
            }
        }
        let mut outline = |z| {
            [[-20.0, -20.0], [20.0, -20.0], [20.0, 20.0], [-20.0, 20.0]]
                .map(|[x, y]| shape.corner([x, y, z]))
                .to_vec()
        };
        let (low, high) = (outline(-5.0), outline(30.0));
        shape.sides(&low, &high);
        shape.face(&[reversed(&low)]);
        shape.face(&[high]);
        let mut doc = shape.read(true);
        doc.root = None;
        for [x, y] in [[1.0, 1.0], [-1.0, 1.0], [2.0, 2.0]] {
            let mut transform = [0.0; 16];
            (transform[0], transform[5], transform[10], transform[15]) = (x, y, y, 1.0);
            doc.instances.push(Instance {
                part: 0,
                parent: None,
                name: None,
                transform,
                layer: None,
                hidden: false,
                color: None,
                material: None,
                attributes: Vec::new(),
            });
        }
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        for (instance, scale) in rigid.instances.iter().zip([1.0_f64, 1.0, 2.0]) {
            let body = &rigid.parts[instance.part].bodies[0];
            assert!(body.closed);
            assert_eq!((body.faces.len(), body.cavities.len()), (6, 1));
            assert_eq!(counts(body), (0, 1));
            let cone = &body.cones[0];
            assert_in_order(cone);
            assert!(!cone.outward);
            let loss = gain(24, [10.0, 4.0], 20.0) * scale.powi(3);
            assert!((cone.volume_change() + loss).abs() < 1e-6 * loss);
            // The faces are those of the cavity, which come after the six of the box.
            let all: Vec<_> = body.all_faces().collect();
            for (step, &face) in cone.faces.iter().enumerate() {
                assert!(face >= 6);
                let outer = &all[face].outer;
                assert!(cone.rims.iter().all(|rim| outer.contains(&rim[step])));
            }
        }
    }

    #[test]
    fn half_a_countersink_at_an_edge_is_half_a_cone() {
        let mut shape = Shape::default();
        let mut half = |radius: f64, z: f64| {
            let ring: Vec<usize> = (0..=12)
                .map(|i| {
                    let (sin, cos) = (PI / 12.0 * f64::from(i)).sin_cos();
                    shape.corner([20.0 + radius * cos, radius * sin, z])
                })
                .collect();
            shape.arc(&ring, [20.0, 0.0, z], radius, 0.0, PI);
            ring
        };
        let (low, middle, high) = (half(5.0, 0.0), half(5.0, 7.0), half(8.0, 10.0));
        let mut outline = |z| {
            [[40.0, 0.0], [40.0, 30.0], [0.0, 30.0], [0.0, 0.0]]
                .map(|[x, y]| shape.corner([x, y, z]))
        };
        let (down, up) = (outline(0.0), outline(10.0));
        // Along the front from the left, around the half circle, and on around the plate.
        let around =
            |ring: &[usize], corners: [usize; 4]| [reversed(ring), corners.to_vec()].concat();
        shape.face(&[reversed(&around(&low, down))]);
        shape.face(&[around(&high, up)]);
        for i in 0..3 {
            shape.face(&[vec![down[i], down[i + 1], up[i + 1], up[i]]]);
        }
        shape.face(&[vec![down[3], low[12], middle[12], high[12], up[3]]]);
        shape.face(&[vec![low[0], down[0], up[0], high[0], middle[0]]]);
        for (one, two) in [(&low, &middle), (&middle, &high)] {
            for i in 0..12 {
                shape.face(&[vec![one[i + 1], one[i], two[i], two[i + 1]]]);
            }
            shape.soften(one, two);
        }
        let body = shape.body();
        assert!(body.closed);
        assert_eq!(counts(&body), (1, 1));
        let found = &body.cones[0];
        assert_in_order(found);
        assert!(!found.outward && close(found.sweep, PI));
        assert_eq!((found.faces.len(), found.rims[0].len()), (12, 13));
        assert!(close(
            found.volume_change(),
            -gain(24, [5.0, 8.0], 3.0) / 2.0
        ));
    }

    /// A round bar from radius 10 to 8, whose upper corners are moved.
    fn moved(change: impl Fn(Point) -> Point) -> Shape {
        let mut shape = turned(&[[10.0, 0.0], [8.0, 20.0]], 24);
        for vertex in shape.definition.vertices.values_mut() {
            if vertex.z > 0.0 {
                [vertex.x, vertex.y, vertex.z] = change([vertex.x, vertex.y, vertex.z]);
            }
        }
        shape
    }

    #[test]
    fn a_taper_that_ends_at_a_slanted_face_stays_faceted() {
        // Each upper corner slides along its own side of the cone, to the plane z = 20 + x / 10.
        let slide = |[x, y, z]: Point| {
            let inch = crate::map::MM_PER_INCH;
            // The radius is 10 - z / 10, and x is `along` times it.
            let along = x * inch / 8.0;
            let height = (20.0 + along) / (1.0 + along / 100.0);
            let grown = (10.0 - height / 10.0) / 8.0;
            [x * grown, y * grown, z * height / 20.0]
        };
        let body = moved(slide).body();
        assert!(body.closed);
        assert_eq!(counts(&body), (0, 0));
        // Nor does it matter that no arc is stated there, as in a real file.
        let mut shape = moved(slide);
        shape.definition.arcs.remove(&2);
        assert_eq!(counts(&shape.body()), (0, 0));
    }

    #[test]
    fn arcs_that_are_not_on_one_axis_make_no_cone() {
        let aside = 0.01 / crate::map::MM_PER_INCH;
        let mut shape = moved(|[x, y, z]| [x + aside, y, z]);
        let arc = shape.definition.arcs.get_mut(&2).unwrap();
        arc.center[0] += aside;
        let body = shape.body();
        assert!(body.closed);
        assert_eq!(counts(&body), (0, 0));
    }

    #[test]
    fn coarse_hard_and_mixed_sides_stay_flat() {
        let levels = [[10.0, 0.0], [8.0, 20.0]];
        assert_eq!(counts(&turned(&levels, 6).body()), (0, 0));
        assert_eq!(counts(&turned(&levels, 12).body()), (0, 1));
        let tip = [[10.0, 0.0], [0.0, 20.0]];
        assert_eq!(counts(&turned(&tip, 6).body()), (0, 0));
        // One hard side is enough, and so is one that looks different.
        let mut hard = turned(&levels, 24);
        hard.edge(3, 27).soft = false;
        assert_eq!(counts(&hard.body()), (0, 0));
        let mut mixed = turned(&levels, 24);
        mixed.definition.faces.get_mut(&5).unwrap().hidden = true;
        assert_eq!(counts(&mixed.body()), (0, 0));
    }

    #[test]
    fn a_disk_of_triangles_is_no_cone() {
        let body = turned(&[[10.0, 0.0], [0.0, 0.005]], 24).body();
        assert_eq!(counts(&body), (0, 0));
    }

    /// A bar of radius 1000 whose sides, up to a radius of 800, are two triangles each. Every other
    /// upper corner is `off` farther out.
    fn halved(off: f64) -> Body {
        let mut shape = Shape::default();
        let low = shape.ring([0.0; 3], 1000.0, 24, 0.0);
        let high: Vec<usize> = (0..24)
            .map(|i| {
                let (sin, cos) = (TAU * f64::from(i) / 24.0).sin_cos();
                let radius = if i % 2 == 0 { 800.0 } else { 800.0 + off };
                shape.corner([radius * cos, radius * sin, 400.0])
            })
            .collect();
        for i in 0..24 {
            let j = (i + 1) % 24;
            // The diagonals do not all go the same way.
            if i % 3 == 0 {
                shape.face(&[vec![low[i], low[j], high[i]]]);
                shape.face(&[vec![low[j], high[j], high[i]]]);
            } else {
                shape.face(&[vec![low[i], low[j], high[j]]]);
                shape.face(&[vec![low[i], high[j], high[i]]]);
            }
        }
        shape.soften(&low, &high);
        shape.circle(&low, [0.0; 3], 1000.0);
        shape.circle(&high, [0.0, 0.0, 400.0], 800.0);
        shape.face(&[reversed(&low)]);
        shape.face(std::slice::from_ref(&high));
        shape.body()
    }

    #[test]
    fn sides_split_along_a_diagonal_count_joined_or_not() {
        // The halves are joined when they lie in one plane, and are not when a corner is off it by
        // more than 0.0001 mm. That is still near enough to the arc.
        for (off, faces) in [(0.0, 24), (6e-4, 48)] {
            let body = halved(off);
            assert!(body.closed);
            assert_eq!(body.faces.len(), faces + 2);
            assert_eq!(counts(&body), (0, 1));
            let found = &body.cones[0];
            assert_eq!((found.faces.len(), found.rims[0].len()), (faces, 24));
            // In order along the sweep, with both halves of a side one after the other.
            for (i, &face) in found.faces.iter().enumerate() {
                let step = i * 24 / faces;
                let own = |point: &Point| {
                    let mut rims = found.rims.iter();
                    rims.any(|rim| [rim[step], rim[(step + 1) % 24]].contains(point))
                };
                assert!(body.faces[face].outer.iter().all(own));
            }
        }
    }

    #[test]
    fn a_scaled_placement_keeps_only_what_is_still_a_cone() {
        let mut doc = countersunk().read(true);
        doc.root = None;
        let scales = [
            [2.0, 2.0, 2.0],
            [-2.0, 2.0, 2.0],
            [-1.0, 1.0, 1.0],
            [1.0, 1.0, 3.0],
            [2.0, 1.0, 1.0],
        ];
        for [x, y, z] in scales {
            let mut transform = [0.0; 16];
            (transform[0], transform[5], transform[10], transform[15]) = (x, y, z, 1.0);
            doc.instances.push(Instance {
                part: 0,
                parent: None,
                name: None,
                transform,
                layer: None,
                hidden: false,
                color: None,
                material: None,
                attributes: Vec::new(),
            });
        }
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        let body = |i: usize| &rigid.parts[rigid.instances[i].part].bodies[0];
        let wanted = [(16.0, 6.0), (16.0, 6.0), (8.0, 3.0), (8.0, 9.0)];
        for (i, (radius, height)) in wanted.into_iter().enumerate() {
            assert_eq!(counts(body(i)), (1, 1));
            let cone = &body(i).cones[0];
            assert_in_order(cone);
            assert!(close(cone.widest().1, radius) && close(cone.height(), height));
            // The faces are still the ones it stands for.
            for (step, &face) in cone.faces.iter().enumerate() {
                let outer = &body(i).faces[face].outer;
                assert!(cone.rims.iter().all(|rim| outer.contains(&rim[step])));
            }
        }
        assert_eq!(counts(body(4)), (0, 0));
        assert_eq!(body(4).faces.len(), 54);
    }

    #[test]
    fn a_tapered_hole_that_a_crossing_hole_comes_too_near_stays_faceted() {
        // The true surfaces are 0.03 mm apart, along the side of the taper.
        let body = crossing(10.03, 0.5).body();
        assert!(body.closed);
        assert_eq!(counts(&body), (1, 1));
        // The facets still are apart, and the true surfaces overlap. The cylinder is kept, as if
        // there were no cones.
        let body = crossing(9.97, 0.5).body();
        assert!(body.closed);
        assert_eq!(counts(&body), (1, 0));
    }

    /// A cone 10 mm high from `at` up, from `from` through `sweep` radians, in 15 degree steps.
    fn upright(at: Point, radii: [f64; 2], from: f64, sweep: f64) -> Cone {
        let along = |angle: f64| {
            let (sin, cos) = angle.sin_cos();
            [cos, sin, 0.0]
        };
        let steps = (sweep / (PI / 12.0)).round() as usize;
        let top = plus(at, [0.0, 0.0, 10.0]);
        let rim = |center: Point, radius: f64| -> Vec<Point> {
            (0..steps + usize::from(sweep != TAU))
                .map(|i| {
                    let out = along(from + PI / 12.0 * i as f64);
                    plus(center, out.map(|value| value * radius))
                })
                .collect()
        };
        Cone {
            radii,
            axis: [0.0, 0.0, 1.0],
            centers: [at, top],
            start: along(from),
            sweep,
            outward: true,
            faces: (0..steps).collect(),
            rims: [rim(at, radii[0]), rim(top, radii[1])],
            shared: [false; 2],
        }
    }

    fn clash(one: Any, two: Any) -> bool {
        let found = clashing(&[one, two], &mut 0).unwrap();
        assert_eq!(found[0], found[1]);
        found[0]
    }

    #[test]
    fn cones_that_touch_nest_or_are_apart_do_not_clash() {
        let full = |x: f64, z: f64, radii| upright([x, 0.0, z], radii, 0.0, TAU);
        let base = full(0.0, 0.0, [10.0, 8.0]);
        for (other, wanted) in [
            // Inside its facets, between them and the true surface, and through it.
            (full(0.0, 0.0, [9.0, 7.0]), false),
            (full(0.0, 0.0, [9.95, 7.95]), true),
            (full(0.0, 0.0, [7.0, 9.0]), true),
            // Beside it, and leaning into it.
            (full(20.1, 0.0, [10.0, 10.0]), false),
            (full(18.1, 0.0, [8.0, 10.0]), false),
            (full(17.9, 0.0, [8.0, 10.0]), true),
            // On top of it: on the same circle, on a smaller one, and on one that crosses.
            (full(0.0, 10.0, [8.0, 3.0]), false),
            (full(0.0, 10.0, [5.0, 6.0]), false),
            (full(5.0, 10.0, [8.0, 3.0]), true),
            (full(0.0, 11.0, [20.0, 3.0]), false),
        ] {
            assert_eq!(clash(Any::Cone(&base), Any::Cone(&other)), wanted);
            assert_eq!(clash(Any::Cone(&other), Any::Cone(&base)), wanted);
        }
    }

    #[test]
    fn part_cones_are_only_where_their_sweep_is() {
        // Two halves of one cone, and two quarters that meet in an S bend.
        let half = |from| upright([0.0; 3], [10.0, 8.0], from, PI);
        assert!(!clash(Any::Cone(&half(0.0)), Any::Cone(&half(PI))));
        assert!(clash(Any::Cone(&half(0.0)), Any::Cone(&half(PI / 2.0))));
        let one = upright([0.0; 3], [5.0, 4.0], 0.0, PI / 2.0);
        let two = upright([0.0, 10.0, 0.0], [5.0, 6.0], 1.5 * PI, PI / 2.0);
        assert!(!clash(Any::Cone(&one), Any::Cone(&two)));
    }

    #[test]
    fn a_cone_and_a_cylinder_across_it_clash_unless_apart_or_nested() {
        let base = upright([0.0; 3], [10.0, 5.0], 0.0, TAU);
        let lying = |x, z, radius| surface([x, 0.0, z], [1.0, 0.0, 0.0], radius, 0.0, TAU);
        for (cylinder, wanted) in [
            // Inside, and then too wide for that.
            (lying(-5.0, 5.0, 1.0), false),
            (lying(-5.0, 5.0, 4.0), true),
            // In through the end alone, which is no part of the cone, and out through the side.
            (lying(-5.0, -1.0, 2.0), false),
            (lying(5.0, -1.0, 2.0), true),
            // Below, and beside.
            (lying(5.0, -3.0, 2.0), false),
            (lying(12.0, 5.0, 2.0), false),
        ] {
            assert_eq!(clash(Any::Cone(&base), Any::Settled(&cylinder)), wanted);
        }
    }

    #[test]
    fn an_edge_between_a_facet_and_the_cone_is_seen_at_every_height() {
        let cone = upright([0.0; 3], [10.0, 5.0], 0.0, TAU);
        let (sin, cos) = (PI / 24.0).sin_cos();
        // Straight out from the axis through the middle of a facet, at a share of the radius there.
        let at = |z: f64, share: f64| {
            let radius = (10.0 - z / 2.0) * share;
            [radius * cos, radius * sin, z]
        };
        let clear = |p: Point, q: Point| cone.clear_of(&[(p, q)], &mut 0);
        // The facets are at 0.9914 of the radius.
        assert!(!clear(at(2.0, 0.995), at(8.0, 0.995)));
        assert!(clear(at(2.0, 0.99), at(8.0, 0.99)));
        assert!(clear(at(2.0, 1.01), at(8.0, 1.01)));
        assert!(!clear(at(2.0, 0.5), at(2.0, 2.0)));
        // It would cross a cylinder of the larger radius, and is outside this cone.
        assert!(clear(
            [9.95 * cos, 9.95 * sin, 5.0],
            [9.95 * cos, 9.95 * sin, 9.0]
        ));
        // Past the tip there is nothing to cross.
        let pointed = upright([0.0; 3], [10.0, 0.0], 0.0, TAU);
        assert!(pointed.clear_of(&[([0.0, 0.0, 10.5], [1.0, 1.0, 12.0])], &mut 0));
    }

    #[test]
    fn edges_beyond_the_ends_are_passed_over_without_a_change() {
        let mut seen = [0; 2];
        for radii in [[10.0, 5.0], [10.0, 0.0], [5.0, 10.0]] {
            let cone = upright([0.0; 3], radii, 0.0, TAU);
            let (center, radius) = cone.widest();
            for line in lines_about(2000) {
                let plainly = cone.chords().all(|(a, b)| {
                    let (u, v) = (cone.radial(a, center), cone.radial(b, center));
                    let toward = unit(plus(u, v));
                    !cone.crosses(toward, dot(u, toward) / radius, line.0, line.1)
                });
                assert_eq!(cone.clear_of(&[line], &mut 0), plainly, "{line:?}");
                seen[usize::from(plainly)] += 1;
            }
        }
        assert!(seen[0] > 100 && seen[1] > 100, "{seen:?}");
    }

    #[test]
    fn a_cone_stays_when_the_cylinder_at_its_rim_is_left_out() {
        // A hole that widens at z = 0, and another across it, well below that.
        let mut hole = surface([0.0, 0.0, -10.0], [0.0, 0.0, 1.0], 5.0, 0.0, TAU);
        let mut sink = upright([0.0; 3], [5.0, 8.0], 0.0, TAU);
        (hole.shared, sink.shared) = ([false, true], [true, false]);
        let across = surface([-5.0, 0.0, -5.0], [1.0, 0.0, 0.0], 1.0, 0.0, TAU);
        let find = |settled: &[Cylinder]| {
            let (joined, cones) = (vec![hole.clone()], vec![sink.clone()]);
            sound(settled, joined, cones, &[], &mut 0)
        };
        assert_eq!(find(&[]), (vec![hole.clone()], vec![sink.clone()]));
        // The caller still learns that slanted facets are beside the rim.
        assert_eq!(find(&[across]), (Vec::new(), vec![sink.clone()]));
    }

    #[test]
    fn past_the_bound_on_work_nothing_new_is_found() {
        let cone = upright([0.0; 3], [10.0, 5.0], 0.0, TAU);
        let mut work = usize::MAX;
        let (cylinders, cones) = sound(&[], Vec::new(), vec![cone], &[], &mut work);
        assert!(cylinders.is_empty() && cones.is_empty());
    }
}
