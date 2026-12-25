//! Right circular cylinders the file states: two arcs of one radius on one axis, joined by flat
//! sides whose edges are soft or smooth. Nothing is fitted to points, and the faces stay as they are.
//! Cones are found along with them, in the same way.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::{PI, TAU};

use openskp::{ArcCurve, Definition, EntityId};

use crate::cones::{self, Cone};
use crate::map::{area_vector, cross, dot, length, minus, Bounded, Side, MM_PER_INCH};
use crate::Point;

/// How far a corner may be from its arc, beside the radius.
pub(crate) const NEAR: f64 = 1e-6;

/// How far angles may be off, in radians.
pub(crate) const ANGLE: f64 = 1e-6;

/// How near the end of a sweep a crossing counts as at the end, in radians.
pub(crate) const AT_END: f64 = 1e-5;

/// The most one facet may turn, so that a hexagon stays a hexagon: 12 sides to a full turn.
pub(crate) const MOST_TURN: f64 = PI / 6.0;

/// The least one facet may turn. Flatter ones are joined into one face elsewhere.
pub(crate) const LEAST_TURN: f64 = 1e-3;

/// How far a face at the end of a cylinder may be from the plane of its arc, in millimeters.
pub(crate) const OFF_END: f64 = 1e-4;

/// Bounds the checks around the cylinders and cones of a whole file. Past it, the rest stay faceted.
const MOST_WORK: usize = 200_000_000;

/// A right circular cylinder, full or partial, in the coordinates of its part, in millimeters.
///
/// The faces it stands for stay in the body as they are, so it can be ignored. To use the true
/// surface, put it in place of [`Cylinder::faces`], and in every other face of the body put the
/// arc in place of each straight side between neighboring points of [`Cylinder::rims`]. Both sides
/// of a rim then follow the same curve, and a closed body stays watertight. The straight lines at
/// the two ends of a partial cylinder do not change.
///
/// **At a shared rim** that is different. Where [`Cylinder::shared`] says so, as where a
/// countersink meets its hole, the faces beside the rim are the slanted facets of a [`Cone`], and a
/// slanted flat face can't take the arc. When the true surfaces on both sides are used, they meet
/// in the arc, and nothing else is needed. When only one is, leave the facets of the other as they
/// are, straight sides included, and close the gap at the rim with flat faces in its plane: one for
/// each straight side, between it and its arc. A caller that doesn't do this must leave faceted
/// what has a shared rim. A rim is shared only where it is a hard edge, as said at [`Cone`].
///
/// Each cylinder can be used or left on its own, whatever is done with the others and the cones.
/// That is why a tube with a wall thinner than the gap between its outer facets and the true surface
/// has none: its true inner surface would cut through the outer facets if it were used alone. It is
/// also why a cylinder that goes with part of a ball or a ring is not in
/// [`Body::cylinders`](crate::Body::cylinders), but in [`Turned::beside`](crate::Turned::beside).
///
/// The corners lie on the circle, so the facets lie inside it: by at most 3.4% of the radius
/// between two corners, and 0.86% at SketchUp's usual 24 sides to a circle. See
/// [`Cylinder::volume_change`] for the difference in volume.
///
/// A placement scaled unevenly makes it no cylinder.
/// [`Document::with_rigid_placements`](crate::Document::with_rigid_placements) leaves out those
/// that stop being one. A mirrored placement turns the sweep the other way.
#[derive(Debug, Clone, PartialEq)]
pub struct Cylinder {
    pub radius: f64,
    /// Unit vector along the axis, from the first center to the second.
    pub axis: Point,
    /// The centers of the two end circles.
    pub centers: [Point; 2],
    /// Unit vector from the axis toward the first point of each rim.
    pub start: Point,
    /// The angle covered, in radians, counterclockwise about [`Cylinder::axis`] from
    /// [`Cylinder::start`]. A full cylinder has 2 pi.
    pub sweep: f64,
    /// The faces look away from the axis, as on a rod. A hole has them look toward it.
    pub outward: bool,
    /// The flat faces on this surface, as positions in [`Body::all_faces`](crate::Body::all_faces).
    /// The face at `i` spans points `i` and `i + 1` of each rim.
    pub faces: Vec<usize>,
    /// The corners on each end circle, in order along the sweep, exactly as the faces have them.
    /// A partial cylinder has one more than it has faces. A full one has as many, and the last
    /// joins the first.
    pub rims: [Vec<Point>; 2],
    /// Whether the faces beside each rim are the slanted facets of a [`Cone`], and not flat in the
    /// plane of that end. That cone is in [`Body::cones`](crate::Body::cones), unless it had to
    /// stay faceted. Always false in [`Turned::beside`](crate::Turned::beside), whose set says what
    /// goes together.
    pub shared: [bool; 2],
}

impl Cylinder {
    /// The distance between the two centers.
    pub fn height(&self) -> f64 {
        let [low, high] = self.centers;
        length(minus(high, low))
    }

    /// How much the volume of a closed body grows, in cubic millimeters, when this surface takes
    /// the place of its faces. It is negative for a hole.
    pub fn volume_change(&self) -> f64 {
        let slivers: f64 = self
            .chords()
            .map(|(a, b)| {
                let turn = turn(self.radial(a), self.radial(b), self.axis).abs();
                self.radius * self.radius * (turn - turn.sin()) / 2.0
            })
            .sum();
        let sign = if self.outward { 1.0 } else { -1.0 };
        sign * slivers * self.height()
    }

    /// The straight sides along the first rim.
    fn chords(&self) -> impl Iterator<Item = (Point, Point)> + '_ {
        let [rim, _] = &self.rims;
        chords(rim, self.faces.len())
    }

    /// How far a facet is from the true surface at most.
    pub(crate) fn gap(&self) -> f64 {
        let turns = self.chords();
        let turns = turns.map(|(a, b)| turn(self.radial(a), self.radial(b), self.axis).abs());
        self.radius * (1.0 - (turns.fold(0.0, f64::max) / 2.0).cos())
    }

    /// Where a point on the first rim is from the axis.
    fn radial(&self, point: Point) -> Point {
        let [center, _] = self.centers;
        flat(minus(point, center), self.axis)
    }

    /// Whether no edge comes between the facets and the true surface, where it would cross it.
    pub(crate) fn clear_of(&self, segments: &[(Point, Point)], work: &mut usize) -> bool {
        if !spend(work, self.faces.len().saturating_mul(segments.len())) {
            return false;
        }
        // An edge that is nowhere between the two ends crosses at no facet.
        let beside: Vec<(Point, Point)> = segments
            .iter()
            .copied()
            .filter(|&(p, q)| part_above(self.between(p, q)).is_some())
            .collect();
        self.chords().all(|(a, b)| {
            let toward = unit(plus(self.radial(a), self.radial(b)));
            let reach = dot(self.radial(a), toward);
            beside
                .iter()
                .all(|&(p, q)| !self.crosses(toward, reach, p, q))
        })
    }

    /// How far above the lower end and below the upper end the line from `p` to `q` starts, and how
    /// both change along it, for [`part_above`].
    fn between(&self, p: Point, q: Point) -> [(f64, f64); 2] {
        let [center, _] = self.centers;
        let tolerance = self.radius * NEAR;
        let up = dot(minus(p, center), self.axis);
        let rise = dot(minus(q, p), self.axis);
        [
            (up + tolerance, rise),
            (self.height() + tolerance - up, -rise),
        ]
    }

    /// Whether the line from `p` to `q` passes beyond the facet that is `reach` from the axis
    /// toward `toward`, and inside the circle.
    fn crosses(&self, toward: Point, reach: f64, p: Point, q: Point) -> bool {
        let [center, _] = self.centers;
        let tolerance = self.radius * NEAR;
        let [lower, upper] = self.between(p, q);
        let (p, step) = (minus(p, center), minus(q, p));
        // Between the two ends, and beyond the facet.
        let above = [
            lower,
            upper,
            (dot(p, toward) - reach - tolerance, dot(step, toward)),
        ];
        let Some((low, high)) = part_above(above) else {
            return false;
        };
        let (p, step) = (flat(p, self.axis), flat(step, self.axis));
        let square = dot(step, step);
        let nearest = if square > 0.0 {
            (-dot(p, step) / square).clamp(low, high)
        } else {
            low
        };
        length(plus(p, step.map(|value| value * nearest))) < self.radius - tolerance
    }

    /// Whether the two surfaces may cross, or one may cross the other's facets. Exact for parallel
    /// axes. Any others must be surely apart or nested.
    pub(crate) fn clashes(&self, other: &Cylinder) -> bool {
        if length(cross(self.axis, other.axis)) > ANGLE {
            return !(self.apart(other) || self.holds(other) || other.holds(self));
        }
        let [base, _] = self.centers;
        let [low, high] = other.centers.map(|c| dot(minus(c, base), self.axis));
        let tolerance = self.radius * NEAR;
        // Ends that only touch count, as the two rims then share a plane.
        if low.min(high) > self.height() + tolerance || low.max(high) < -tolerance {
            return false;
        }
        self.circles_cross(other) || self.entered_by(other) || other.entered_by(self)
    }

    /// Whether a plane surely comes between the two whole cylinders, whose axes are not parallel.
    /// It is tried only across the shortest line between the axes, so some that are apart near
    /// their ends are missed.
    fn apart(&self, other: &Cylinder) -> bool {
        let toward = nearest(
            (self.centers, self.axis, self.height()),
            (other.centers, other.axis, other.height()),
        );
        // Not a number when the axes meet, which is then not apart.
        let ((_, end), (start, _)) = (self.span(toward), other.span(toward));
        start - end > (self.radius + other.radius) * NEAR
    }

    /// Where the whole cylinder starts and ends, seen along the unit vector `toward`.
    fn span(&self, toward: Point) -> (f64, f64) {
        let [one, two] = self.centers.map(|center| dot(center, toward));
        let reach = self.radius * length(cross(self.axis, toward));
        (one.min(two) - reach, one.max(two) + reach)
    }

    /// Whether all of `other` is inside the facets of this one, seen along its axis.
    fn holds(&self, other: &Cylinder) -> bool {
        let reach = self
            .chords()
            .map(|(a, b)| dot(self.radial(a), unit(plus(self.radial(a), self.radial(b)))))
            .fold(self.radius, f64::min);
        other
            .centers
            .iter()
            .all(|&center| length(self.radial(center)) + other.radius < reach - self.radius * NEAR)
    }

    /// Whether two parallel arcs pass through each other. Arcs that touch, or meet where both
    /// end, do not.
    fn circles_cross(&self, other: &Cylinder) -> bool {
        let [center, _] = other.centers;
        let between = self.radial(center);
        let distance = length(between);
        let (r, s) = (self.radius, other.radius);
        let depth = (r + s - distance).min(distance - (r - s).abs());
        if depth <= (r + s) * NEAR {
            return false;
        }
        let along = (distance * distance + r * r - s * s) / (2.0 * distance);
        let aside = (r * r - along * along).max(0.0).sqrt();
        let toward = between.map(|value| value / distance);
        let across = cross(self.axis, toward);
        [aside, -aside].iter().any(|&aside| {
            let point = plus(
                toward.map(|value| value * along),
                across.map(|value| value * aside),
            );
            let there = flat(minus(point, between), other.axis);
            match (self.ends_at(point), other.ends_at(there)) {
                (Some(one), Some(two)) => !(one && two),
                _ => false,
            }
        })
    }

    /// Nothing when the sweep does not reach `radial`, and whether it ends there when it does.
    fn ends_at(&self, radial: Point) -> Option<bool> {
        if self.sweep >= TAU - ANGLE {
            return Some(false);
        }
        let angle = turn(self.start, radial, self.axis).rem_euclid(TAU);
        if angle <= AT_END || angle >= TAU - AT_END || (angle - self.sweep).abs() <= AT_END {
            return Some(true);
        }
        (angle < self.sweep).then_some(false)
    }

    /// Whether the arc of `other`, with a parallel axis, comes between a facet of this cylinder
    /// and its true surface. In a thin tube only the inner arc does this. The two true surfaces are
    /// sound there together, but the inner one is not without the outer one, so it counts.
    fn entered_by(&self, other: &Cylinder) -> bool {
        let [center, _] = other.centers;
        let offset = self.radial(center);
        let x = flat(other.start, self.axis);
        let y = flat(cross(other.axis, other.start), self.axis);
        let tolerance = self.radius * NEAR;
        let (r, s) = (self.radius - tolerance, other.radius);
        // Inside the circle, `inside` is above zero at the angle it is taken at.
        let inside = [
            r * r - dot(offset, offset) - s * s,
            -2.0 * s * dot(offset, x),
            -2.0 * s * dot(offset, y),
        ];
        self.chords().any(|(a, b)| {
            let toward = unit(plus(self.radial(a), self.radial(b)));
            let reach = dot(self.radial(a), toward);
            // Likewise beyond the facet.
            let beyond = [
                dot(offset, toward) - reach - tolerance,
                s * dot(x, toward),
                s * dot(y, toward),
            ];
            both_above_zero(inside, beyond, other.sweep)
        })
    }

    /// The low and high corners of a box around the whole circles of both ends.
    pub(crate) fn bounds(&self) -> (Point, Point) {
        let [one, two] = self.centers;
        let reach = self
            .axis
            .map(|along| self.radius * ((1.0 - along * along).max(0.0).sqrt() + NEAR));
        let low = [0, 1, 2].map(|i| pick(one, i).min(pick(two, i)) - pick(reach, i));
        let high = [0, 1, 2].map(|i| pick(one, i).max(pick(two, i)) + pick(reach, i));
        (low, high)
    }

    /// The cylinder moved by the linear map `apply`, which must not mirror, or nothing when it is
    /// then no right circular cylinder.
    pub(crate) fn transformed(&self, apply: impl Fn(Point) -> Point) -> Option<Cylinder> {
        let (axis, start, size) = still_round(self.axis, self.start, &apply)?;
        let moved = |points: &Vec<Point>| points.iter().map(|&p| apply(p)).collect();
        let [low, high] = &self.rims;
        Some(Cylinder {
            radius: self.radius * size,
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
        size_of::<Cylinder>()
            + size_of_val(self.faces.as_slice())
            + size_of_val(low.as_slice())
            + size_of_val(high.as_slice())
    }
}

/// A flat side of what may be a cylinder or a cone.
pub(crate) struct Facet {
    pub(crate) face: usize,
    /// The other triangle, where the side is two of them that share a diagonal.
    pub(crate) second: Option<usize>,
    /// Its sides along the two arcs, in the order of the arcs' numbers. The tip of a cone has none.
    pub(crate) chords: [Option<Side>; 2],
    pub(crate) generators: [EntityId; 2],
}

impl Facet {
    fn faces(&self) -> impl Iterator<Item = usize> {
        std::iter::once(self.face).chain(self.second)
    }
}

/// The facets between each two arcs.
pub(crate) type Groups = BTreeMap<(EntityId, EntityId), Vec<Facet>>;

/// The faces on each edge.
pub(crate) type Uses = HashMap<EntityId, Vec<usize>>;

/// The cylinders and cones among the faces of one body. `work` counts over the whole file.
pub(crate) fn find(
    definition: &Definition,
    faces: &[Bounded],
    cavities: &[Vec<Bounded>],
    closed: bool,
    work: &mut usize,
) -> (Vec<Cylinder>, Vec<Cone>) {
    if definition.arcs.is_empty() {
        return Default::default();
    }
    let all: Vec<&Bounded> = faces.iter().chain(cavities.iter().flatten()).collect();
    let mut groups = Groups::new();
    let mut triangles = Vec::new();
    for (index, face) in all.iter().enumerate() {
        if let Some((arcs, facet)) = facet(definition, index, face) {
            groups.entry(arcs).or_default().push(facet);
        } else {
            triangles.extend(cones::triangle(definition, index, face));
        }
    }
    if groups.is_empty() && triangles.is_empty() {
        return Default::default();
    }
    let mut uses = Uses::new();
    let mut edges: BTreeMap<EntityId, (Point, Point)> = BTreeMap::new();
    for (index, face) in all.iter().enumerate() {
        for side in &face.edges {
            uses.entry(side.edge).or_default().push(index);
            edges.insert(side.edge, (side.from.1, side.to.1));
        }
    }
    let tips = cones::strips(definition, &triangles, &uses, &mut groups);
    let between = groups.iter().filter_map(|(&(first, second), facets)| {
        let ends = [End::arc(definition, first)?, End::arc(definition, second)?];
        round(definition, ends, facets, &all, &uses, closed)
    });
    let pointed = tips.iter().filter_map(|(&(arc, _), (tip, facets))| {
        let ends = [End::arc(definition, arc)?, End::tip(*tip)];
        round(definition, ends, facets, &all, &uses, closed)
    });
    let rounds: Vec<Round> = between.chain(pointed).collect();
    let on: HashMap<usize, usize> = rounds
        .iter()
        .enumerate()
        .flat_map(|(index, round)| round.faces.iter().map(move |&face| (face, index)))
        .collect();
    // Those with flat ends come first, and are judged as if there were no others.
    let (mut plain, mut joined, mut cones) = (Vec::new(), Vec::new(), Vec::new());
    for (index, round) in rounds.iter().enumerate() {
        let Some(shared) = ends(index, &rounds, &on, &all, &uses, closed, work) else {
            continue;
        };
        if !round.straight {
            cones.push(round.cone(shared));
        } else if shared == [false; 2] {
            plain.push(round.cylinder(shared));
        } else {
            joined.push(round.cylinder(shared));
        }
    }
    drop(rounds);
    let near: Vec<(Point, Point)> = edges.into_values().collect();
    let Some(clashing) = clashing(&plain, work) else {
        return Default::default();
    };
    let mut cylinders: Vec<Cylinder> = plain
        .into_iter()
        .zip(clashing)
        .filter(|(found, clashes)| !clashes && found.clear_of(&near, work))
        .map(|(found, _)| found)
        .collect();
    let (joined, cones) = cones::sound(&cylinders, joined, cones, &near, work);
    cylinders.extend(joined);
    (cylinders, cones)
}

/// The first `count` straight sides along a rim. The last one of a full circle ends at its start.
pub(crate) fn chords(rim: &[Point], count: usize) -> impl Iterator<Item = (Point, Point)> + '_ {
    let next = rim.iter().cycle().skip(1);
    rim.iter().copied().zip(next.copied()).take(count)
}

/// What [`clashing`] asks of a surface.
pub(crate) trait Surface {
    /// The low and high corners of a box around it.
    fn bounds(&self) -> (Point, Point);
    /// How many flat faces it stands for.
    fn count(&self) -> usize;
    /// Whether one of the two could cut through the other, or through its facets.
    fn clashes(&self, other: &Self) -> bool;
}

impl Surface for Cylinder {
    fn bounds(&self) -> (Point, Point) {
        Cylinder::bounds(self)
    }

    fn count(&self) -> usize {
        self.faces.len()
    }

    fn clashes(&self, other: &Self) -> bool {
        Cylinder::clashes(self, other)
    }
}

/// Which surfaces may cross another one of the body, or nothing when there is too much to check.
pub(crate) fn clashing<T: Surface>(found: &[T], work: &mut usize) -> Option<Vec<bool>> {
    // Only those whose boxes meet can cross. In order of the low side along x, each needs to be
    // held against the ones that start before it ends.
    let mut boxes: Vec<(usize, &T, Point, Point)> = found
        .iter()
        .enumerate()
        .map(|(index, surface)| {
            let (low, high) = surface.bounds();
            (index, surface, low, high)
        })
        .collect();
    boxes.sort_by(|a, b| {
        let ([a, ..], [b, ..]) = (a.2, b.2);
        a.total_cmp(&b)
    });
    let mut out = vec![false; found.len()];
    for (at, &(i, one, low, high)) in boxes.iter().enumerate() {
        for &(j, two, from, to) in boxes.iter().skip(at + 1) {
            let ([start, ..], [end, ..]) = (from, high);
            if start > end {
                break;
            }
            if !spend(work, 1) {
                return None;
            }
            let apart = low.iter().zip(&to).any(|(low, to)| low > to)
                || from.iter().zip(&high).any(|(from, high)| from > high);
            if apart {
                continue;
            }
            if !spend(work, one.count().saturating_add(two.count())) {
                return None;
            }
            if one.clashes(two) {
                for index in [i, j] {
                    if let Some(slot) = out.get_mut(index) {
                        *slot = true;
                    }
                }
            }
        }
    }
    Some(out)
}

/// The axis, the start, and the scale across the axis of a round surface moved by the linear map
/// `apply`, or nothing when it is no longer round about an axis at a right angle to its ends.
pub(crate) fn still_round(
    axis: Point,
    start: Point,
    apply: impl Fn(Point) -> Point,
) -> Option<(Point, Point, f64)> {
    let (x, y) = (apply(start), apply(cross(axis, start)));
    let axis = apply(axis);
    let (size, along) = (length(x), length(axis));
    let square = |a: Point, b: Point, most: f64| dot(a, b).abs() <= NEAR * most;
    let round = (length(y) - size).abs() <= NEAR * size
        && square(x, y, size * size)
        && square(x, axis, size * along)
        && square(y, axis, size * along);
    if !round || size <= 0.0 || along <= 0.0 || !(size + along).is_finite() {
        return None;
    }
    let axis = axis.map(|value| value / along);
    Some((axis, x.map(|value| value / size), size))
}

/// Along the shortest line from one axis to another that is not parallel, each kept between its
/// ends, as a unit vector. Each axis is its two centers, its direction, and its length.
pub(crate) fn nearest(
    ([base, _], axis, height): ([Point; 2], Point, f64),
    ([from, _], other, length): ([Point; 2], Point, f64),
) -> Point {
    let between = minus(from, base);
    let along = dot(axis, other);
    let (a, b) = (dot(between, axis), dot(between, other));
    // How far along each axis the shortest line is, kept between the ends.
    let at = ((a - along * b) / (1.0 - along * along)).clamp(0.0, height);
    let on = (at * along - b).clamp(0.0, length);
    let at = (a + on * along).clamp(0.0, height);
    unit(minus(
        plus(between, other.map(|value| value * on)),
        axis.map(|value| value * at),
    ))
}

/// From where to where, between 0 and 1, every `at + t * along` is above zero.
pub(crate) fn part_above<const N: usize>(above: [(f64, f64); N]) -> Option<(f64, f64)> {
    let (mut low, mut high) = (0.0_f64, 1.0_f64);
    for (at, along) in above {
        if along > 0.0 {
            low = low.max(-at / along);
        } else if along < 0.0 {
            high = high.min(-at / along);
        } else if at < 0.0 {
            return None;
        }
    }
    (low <= high).then_some((low, high))
}

/// Whether `k + m cos t + n sin t` is above zero for both of these at some `t` from 0 to `sweep`.
fn both_above_zero(one: [f64; 3], two: [f64; 3], sweep: f64) -> bool {
    // Neither changes its sign between the places where one of them is zero.
    let mut at = vec![0.0, sweep];
    for [k, m, n] in [one, two] {
        let size = m.hypot(n);
        if size > 0.0 && k.abs() <= size {
            let (middle, half) = (n.atan2(m), (-k / size).acos());
            let zeros = [middle - half, middle + half].map(|t| t.rem_euclid(TAU));
            at.extend(zeros.into_iter().filter(|&t| t < sweep));
        }
    }
    at.sort_by(f64::total_cmp);
    at.windows(2).any(|pair| {
        let &[from, to] = pair else { return false };
        let (sin, cos) = ((from + to) / 2.0).sin_cos();
        to - from > ANGLE
            && [one, two]
                .iter()
                .all(|[k, m, n]| k + m * cos + n * sin > 0.0)
    })
}

fn facet(
    definition: &Definition,
    index: usize,
    face: &Bounded,
) -> Option<((EntityId, EntityId), Facet)> {
    let &[a, b, c, d] = face.edges.as_slice() else {
        return None;
    };
    if !face.face.holes.is_empty() {
        return None;
    }
    let soft = |side: Side| soft(definition, side);
    let arc = |side: Side| arc_of(definition, side);
    for (one, two, g, h) in [(a, c, b, d), (b, d, a, c)] {
        let (Some(first), Some(second)) = (arc(one), arc(two)) else {
            continue;
        };
        if first == second || !soft(g) || !soft(h) {
            continue;
        }
        let (arcs, chords) = if first < second {
            ((first, second), [one, two])
        } else {
            ((second, first), [two, one])
        };
        let generators = [g.edge, h.edge];
        let facet = Facet {
            face: index,
            second: None,
            chords: chords.map(Some),
            generators,
        };
        return Some((arcs, facet));
    }
    None
}

pub(crate) fn soft(definition: &Definition, side: Side) -> bool {
    let edge = definition.edges.get(&side.edge);
    edge.is_some_and(|edge| edge.soft || edge.smooth)
}

/// The arc a side is part of.
pub(crate) fn arc_of(definition: &Definition, side: Side) -> Option<EntityId> {
    let curve = definition.edges.get(&side.edge)?.curve_id;
    curve.filter(|curve| definition.arcs.contains_key(curve))
}

/// What an arc states, in millimeters.
#[derive(Clone, Copy)]
pub(crate) struct Circle {
    pub(crate) center: Point,
    pub(crate) normal: Point,
    pub(crate) radius: f64,
}

/// Nothing when the arc is not part of a circle, as after an uneven scale.
pub(crate) fn circle(arc: &ArcCurve) -> Option<Circle> {
    let mm = |v: Point| v.map(|value| value * MM_PER_INCH);
    let (center, x, y, normal) = (mm(arc.center), mm(arc.x_axis), mm(arc.y_axis), arc.normal);
    let radius = length(x);
    let tolerance = radius * NEAR;
    let sound = radius > 0.0
        && radius.is_finite()
        && center.iter().all(|value| value.is_finite())
        && (length(y) - radius).abs() <= tolerance
        && dot(x, y).abs() <= tolerance * radius
        && (length(normal) - 1.0).abs() <= NEAR
        && dot(normal, x).abs() <= tolerance
        && dot(normal, y).abs() <= tolerance;
    sound.then_some(Circle {
        center,
        normal,
        radius,
    })
}

/// Whether an arc says it covers `angle`, or a full turn when `full`. It runs from its start to its
/// end angle, either way around: which way the surface goes is up to the corners. A full circle has
/// the two equal in older files, and a turn apart in newer ones. Anything else is taken to say
/// nothing.
pub(crate) fn covers(arc: &ArcCurve, angle: f64, full: bool) -> bool {
    let stated = (arc.end_angle - arc.start_angle).abs();
    if full {
        return stated <= ANGLE || (stated - TAU).abs() <= ANGLE;
    }
    angle > ANGLE && (stated - angle).abs() <= ANGLE
}

/// One facet along a strip: its position in the group, and the generators it is entered and
/// left through.
pub(crate) type Step = (usize, EntityId, EntityId);

/// The facets, each given by its generators, in order, and whether they go all the way around.
/// Nothing when they are not one strip.
pub(crate) fn walk(
    facets: &[[EntityId; 2]],
    uses: &HashMap<EntityId, Vec<usize>>,
) -> Option<(Vec<Step>, bool)> {
    let mut on: HashMap<EntityId, Vec<usize>> = HashMap::new();
    for (index, generators) in facets.iter().enumerate() {
        for &generator in generators {
            // A third face on this line, such as a wall inside.
            if uses.get(&generator)?.len() > 2 {
                return None;
            }
            on.entry(generator).or_default().push(index);
        }
    }
    let end = facets.iter().enumerate().find_map(|(index, generators)| {
        let mut ends = generators.iter().copied();
        let end = ends.find(|g| on.get(g).is_some_and(|facets| facets.len() == 1));
        end.map(|end| (index, end))
    });
    let &[any, _] = facets.first()?;
    let (mut at, mut entry) = end.unwrap_or((0, any));
    let start = at;
    let mut order = Vec::with_capacity(facets.len());
    while order.len() < facets.len() {
        let &[g, h] = facets.get(at)?;
        let exit = if g == entry { h } else { g };
        order.push((at, entry, exit));
        match on.get(&exit)?.iter().find(|&&next| next != at) {
            Some(&next) if next != start => (at, entry) = (next, exit),
            _ => break,
        }
    }
    (order.len() == facets.len()).then_some((order, end.is_none()))
}

/// Whether the side `edge` of the faces `own` has one other face at most, or exactly one in a closed
/// body, and no corner of that one is `off`. `checked` has the faces that were looked at.
pub(crate) fn fits_beside(
    (all, uses): (&[&Bounded], &HashMap<EntityId, Vec<usize>>),
    (own, edge): ([usize; 2], EntityId),
    closed: bool,
    off: impl Fn(Point) -> bool,
    checked: &mut HashSet<usize>,
    work: &mut usize,
) -> bool {
    let Some(users) = uses.get(&edge) else {
        return false;
    };
    if users.len() > 2 || (closed && users.len() != 2) {
        return false;
    }
    let mut others = users.iter().filter(|user| !own.contains(user));
    others.all(|&other| {
        !checked.insert(other)
            || all.get(other).is_some_and(|face| {
                spend(work, face.edges.len()) && !face.loops().flatten().any(|&point| off(point))
            })
    })
}

/// One end of what may be a cylinder or a cone.
pub(crate) struct End<'a> {
    center: Point,
    /// Zero at the tip of a cone.
    radius: f64,
    /// What the file states of it, which is nothing at a tip.
    arc: Option<(EntityId, &'a ArcCurve, Point)>,
}

impl<'a> End<'a> {
    pub(crate) fn arc(definition: &'a Definition, id: EntityId) -> Option<Self> {
        let arc = definition.arcs.get(&id)?;
        let Circle {
            center,
            normal,
            radius,
        } = circle(arc)?;
        Some(End {
            center,
            radius,
            arc: Some((id, arc, normal)),
        })
    }

    pub(crate) fn tip(center: Point) -> Self {
        End {
            center,
            radius: 0.0,
            arc: None,
        }
    }
}

/// Facets that lie on one cylinder or cone. What is at its two ends is not looked at yet.
struct Round {
    /// The radii are the same, so it is a cylinder.
    straight: bool,
    centers: [Point; 2],
    radii: [f64; 2],
    axis: Point,
    start: Point,
    sweep: f64,
    outward: bool,
    faces: Vec<usize>,
    rims: [Vec<Point>; 2],
    arcs: [Option<EntityId>; 2],
    chords: Vec<Chord>,
}

/// A straight side along a rim.
struct Chord {
    /// Which of the two ends it is at.
    end: usize,
    edge: EntityId,
    /// The faces of its facet, twice the same where there is one.
    own: [usize; 2],
    /// Soft or smooth, so the file has the surface go on over it.
    soft: bool,
}

impl Round {
    fn cylinder(&self, shared: [bool; 2]) -> Cylinder {
        let [radius, _] = self.radii;
        Cylinder {
            radius,
            axis: self.axis,
            centers: self.centers,
            start: self.start,
            sweep: self.sweep,
            outward: self.outward,
            faces: self.faces.clone(),
            rims: self.rims.clone(),
            shared,
        }
    }

    fn cone(&self, shared: [bool; 2]) -> Cone {
        Cone {
            radii: self.radii,
            axis: self.axis,
            centers: self.centers,
            start: self.start,
            sweep: self.sweep,
            outward: self.outward,
            faces: self.faces.clone(),
            rims: self.rims.clone(),
            shared,
        }
    }
}

/// What one strip of facets stands for.
pub(crate) enum Strip {
    Cylinder(Cylinder),
    Cone(Cone),
}

/// The cylinder or cone these facets between two ends make, when every one of them and every face at
/// its ends agree. An end that is `joined` to another round surface may have any faces.
pub(crate) fn strip(
    definition: &Definition,
    ends: [End; 2],
    facets: &[Facet],
    all: &[&Bounded],
    uses: &Uses,
    (closed, mut joined): (bool, [bool; 2]),
    work: &mut usize,
) -> Option<Strip> {
    let [one, _] = &ends;
    let first = one.arc.map(|(id, ..)| id);
    let round = round(definition, ends, facets, all, uses, closed)?;
    // Only cones may have facets of two triangles.
    if round.straight && facets.iter().any(|facet| facet.second.is_some()) {
        return None;
    }
    let [low, _] = round.arcs;
    if low != first {
        joined.reverse();
    }
    let mut checked = [HashSet::new(), HashSet::new()];
    let flat = round.chords.iter().all(|chord| {
        let end = chord.end;
        let (Some(&center), Some(&joined)) = (round.centers.get(end), joined.get(end)) else {
            return false;
        };
        let off = |point| !joined && dot(minus(point, center), round.axis).abs() > OFF_END;
        let side = (chord.own, chord.edge);
        checked
            .get_mut(end)
            .is_some_and(|checked| fits_beside((all, uses), side, closed, off, checked, work))
    });
    flat.then(|| {
        if round.straight {
            Strip::Cylinder(round.cylinder([false; 2]))
        } else {
            Strip::Cone(round.cone([false; 2]))
        }
    })
}

/// The cylinder or cone these facets make, when every one of them agrees.
fn round(
    definition: &Definition,
    ends: [End; 2],
    facets: &[Facet],
    all: &[&Bounded],
    uses: &Uses,
    closed: bool,
) -> Option<Round> {
    let [one, two] = &ends;
    let up = minus(two.center, one.center);
    let height = length(up);
    let straight = (two.radius - one.radius).abs() <= one.radius * NEAR;
    let radii = if straight {
        [one.radius; 2]
    } else {
        [one.radius, two.radius]
    };
    let least = if straight { NEAR } else { cones::LEAST_HEIGHT };
    let [near, far] = radii;
    if height <= near.max(far) * least || !height.is_finite() {
        return None;
    }
    // Only cones are looked for among pairs of triangles, which come last.
    let whole = facets.iter().take_while(|facet| facet.second.is_none());
    let facets = if straight {
        facets.get(..whole.count())?
    } else {
        facets
    };
    let mut axis = up.map(|value| value / height);
    let stated = || ends.iter().filter_map(|end| end.arc);
    if stated().any(|(.., normal)| length(cross(normal, axis)) > ANGLE) {
        return None;
    }

    let generators: Vec<_> = facets.iter().map(|facet| facet.generators).collect();
    let (order, full) = walk(&generators, uses)?;
    let corner = |side: Side, generator: EntityId| -> Option<Point> {
        let edge = definition.edges.get(&generator)?;
        let mut ends = [side.from, side.to].into_iter();
        let end = ends.find(|end| end.0 == edge.v1_id || end.0 == edge.v2_id);
        end.map(|end| end.1)
    };
    let mut rims = [Vec::new(), Vec::new()];
    let last = order.last().filter(|_| !full);
    let entries = order.iter().map(|&(at, entry, _)| (at, entry));
    for (at, generator) in entries.chain(last.map(|&(at, _, exit)| (at, exit))) {
        for (rim, chord) in rims.iter_mut().zip(facets.get(at)?.chords) {
            if let Some(chord) = chord {
                rim.push(corner(chord, generator)?);
            }
        }
    }
    for (rim, end) in rims.iter_mut().zip(&ends) {
        if end.arc.is_none() {
            rim.push(end.center);
        }
    }

    let mut centers = [one.center, two.center];
    for ((rim, center), radius) in rims.iter().zip(centers).zip(radii) {
        let tolerance = radius * NEAR;
        let off = |&point: &Point| {
            let from = minus(point, center);
            dot(from, axis).abs() > tolerance
                || (length(flat(from, axis)) - radius).abs() > tolerance
        };
        if rim.iter().any(off) {
            return None;
        }
    }
    let [low, high] = &rims;
    let [from, _] = centers;
    if near > 0.0 && far > 0.0 {
        // Both corners of a straight side between the rims are at one angle, so the second is as
        // much farther out than the first as its radius is larger.
        let grown = if straight { 0.0 } else { far / near - 1.0 };
        let askew = |(&a, &b): (&Point, &Point)| {
            let out = minus(a, from).map(|value| value * grown);
            length(minus(minus(minus(b, a), up), out)) > far * NEAR
        };
        if low.iter().zip(high).any(askew) {
            return None;
        }
    }

    // Measured where it is widest, as a tip has no angles.
    let (center, rim) = if near >= far {
        (one.center, low)
    } else {
        (two.center, high)
    };
    let look = all.get(facets.first()?.face)?;
    let next = rim.iter().cycle().skip(1);
    let (mut covered, mut way, mut side) = (0.0, 0.0, 0.0);
    for (&(at, ..), (&a, &b)) in order.iter().zip(rim.iter().zip(next)) {
        let (u, v) = (flat(minus(a, center), axis), flat(minus(b, center), axis));
        let turn = turn(u, v, axis);
        // Every facet turns the same way and faces the same side.
        if !(LEAST_TURN..=MOST_TURN + ANGLE).contains(&turn.abs()) || turn * way < 0.0 {
            return None;
        }
        for face in facets.get(at)?.faces() {
            let face = all.get(face)?;
            let facing = dot(area_vector(&face.face.outer), plus(u, v));
            if facing * side < 0.0 || facing == 0.0 || !face.looks_like(look, closed) {
                return None;
            }
            side = facing;
        }
        way = turn;
        covered += turn.abs();
    }
    let turns = if full {
        (covered - TAU).abs() <= ANGLE
    } else {
        covered < TAU - ANGLE
    };
    if !turns || !stated().all(|(_, arc, _)| covers(arc, covered, full)) {
        return None;
    }

    let mut faces = Vec::with_capacity(order.len());
    let mut chords = Vec::with_capacity(2 * order.len());
    for &(at, ..) in &order {
        let facet = facets.get(at)?;
        faces.extend(facet.faces());
        let own = [facet.face, facet.second.unwrap_or(facet.face)];
        for (end, chord) in facet.chords.iter().enumerate() {
            chords.extend(chord.map(|side| Chord {
                end,
                edge: side.edge,
                own,
                soft: soft(definition, side),
            }));
        }
    }
    let mut radii = radii;
    let mut arcs = [one, two].map(|end| end.arc.map(|(id, ..)| id));
    // Counterclockwise about the axis, so it is turned around when the facets go the other way.
    if way < 0.0 {
        axis = axis.map(|value| -value);
        centers.reverse();
        radii.reverse();
        rims.reverse();
        arcs.reverse();
        chords
            .iter_mut()
            .for_each(|chord| chord.end = 1 - chord.end);
    }
    let ([low, high], [center, other], [radius, _]) = (&rims, centers, radii);
    let (center, rim) = if radius > 0.0 {
        (center, low)
    } else {
        (other, high)
    };
    let start = unit(flat(minus(*rim.first()?, center), axis));
    Some(Round {
        straight,
        centers,
        radii,
        axis,
        start,
        sweep: if full { TAU } else { covered },
        outward: side > 0.0,
        faces,
        rims,
        arcs,
        chords,
    })
}

/// Whether each rim is shared with a slanted neighbor, or nothing when something else is there that
/// a true surface could not end at. All that is on the straight sides of a rim must be flat in the
/// plane of that end, or else all of it must be the facets of one other cylinder or cone, on the
/// same arc and beyond that plane. One of the two must be a cone, and the rim must be a hard edge:
/// where it is soft or smooth the file has one surface go on over it, as on a ball or a rounded rim
/// made of rings, and two cones with a crease between them are not that surface.
fn ends(
    index: usize,
    rounds: &[Round],
    on: &HashMap<usize, usize>,
    all: &[&Bounded],
    uses: &Uses,
    closed: bool,
    work: &mut usize,
) -> Option<[bool; 2]> {
    let round = rounds.get(index)?;
    let mut checked = HashSet::new();
    // By end, once known: the neighbor there, or nothing for flat faces.
    let mut beside: [Option<Option<usize>>; 2] = [None; 2];
    for &Chord {
        end,
        edge,
        own,
        soft,
    } in &round.chords
    {
        let users = uses.get(&edge)?;
        if users.len() > 2 || (closed && users.len() != 2) {
            return None;
        }
        for &other in users.iter().filter(|user| !own.contains(user)) {
            if !checked.insert((other, end)) {
                continue;
            }
            let face = all.get(other)?;
            if !spend(work, face.edges.len()) {
                return None;
            }
            let center = *round.centers.get(end)?;
            let off = |&point: &Point| dot(minus(point, center), round.axis).abs() > OFF_END;
            let found = if face.loops().flatten().any(off) {
                let next = *on.get(&other)?;
                if soft || !meets(round, end, rounds.get(next)?) {
                    return None;
                }
                Some(next)
            } else {
                None
            };
            let slot = beside.get_mut(end)?;
            if slot.is_some_and(|known| known != found) {
                return None;
            }
            *slot = Some(found);
        }
    }
    Some(beside.map(|found| found.flatten().is_some()))
}

/// Whether `next` goes on from the rim at `end` of `round`, on the other side of its plane.
fn meets(round: &Round, end: usize, next: &Round) -> bool {
    let far = |round: &Round, end: usize| round.centers.get(1 - end).copied();
    let arc = round.arcs.get(end).copied().flatten();
    let theirs = next
        .arcs
        .iter()
        .position(|&own| own.is_some() && own == arc);
    let Some((theirs, &center)) = theirs.zip(round.centers.get(end)) else {
        return false;
    };
    let (Some(here), Some(there)) = (far(round, end), far(next, theirs)) else {
        return false;
    };
    !(round.straight && next.straight)
        && dot(minus(here, center), round.axis) * dot(minus(there, center), round.axis) < 0.0
}

pub(crate) fn spend(work: &mut usize, steps: usize) -> bool {
    *work = work.saturating_add(steps);
    *work <= MOST_WORK
}

/// The angle from `u` to `v`, counterclockwise about `axis`.
pub(crate) fn turn(u: Point, v: Point, axis: Point) -> f64 {
    dot(cross(u, v), axis).atan2(dot(u, v))
}

/// The part of `v` across the unit vector `axis`.
pub(crate) fn flat(v: Point, axis: Point) -> Point {
    let along = dot(v, axis);
    minus(v, axis.map(|value| value * along))
}

pub(crate) fn pick(point: Point, axis: usize) -> f64 {
    point.get(axis).copied().unwrap_or_default()
}

pub(crate) fn plus([a, b, c]: Point, [x, y, z]: Point) -> Point {
    [a + x, b + y, c + z]
}

pub(crate) fn unit(v: Point) -> Point {
    let size = length(v);
    v.map(|value| value / size)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
pub(crate) mod tests {
    use openskp::{CoEdge, SkpModel};

    use super::*;
    use crate::{Body, Document, Instance, Limits, Options};

    /// A definition built corner by corner, in millimeters. Edges between the same two corners
    /// are shared, as in a SketchUp file.
    #[derive(Default)]
    pub(crate) struct Shape {
        pub(crate) definition: Definition,
        edges: HashMap<(usize, usize), EntityId>,
        corners: usize,
    }

    impl Shape {
        pub(crate) fn corner(&mut self, point: Point) -> usize {
            let id = self.corners as EntityId + 1;
            let [x, y, z] = point.map(|value| value / MM_PER_INCH);
            let vertex = openskp::Vertex { id, x, y, z };
            self.definition.vertices.insert(id, vertex);
            self.corners += 1;
            self.corners - 1
        }

        pub(crate) fn edge(&mut self, a: usize, b: usize) -> &mut openskp::Edge {
            let next = self.edges.len() as EntityId + 1;
            let id = *self.edges.entry((a.min(b), a.max(b))).or_insert(next);
            let edge = openskp::Edge {
                id,
                v1_id: a.min(b) as EntityId + 1,
                v2_id: a.max(b) as EntityId + 1,
                ..Default::default()
            };
            self.definition.edges.entry(id).or_insert(edge)
        }

        pub(crate) fn face(&mut self, loops: &[Vec<usize>]) {
            let mut face = openskp::Face::default();
            for around in loops {
                let mut walked = Vec::new();
                for (&a, &b) in around.iter().zip(around.iter().cycle().skip(1)) {
                    walked.push(CoEdge {
                        edge_id: self.edge(a, b).id,
                        orientation: if a < b { 1 } else { -1 },
                    });
                }
                face.loops.push(walked);
            }
            let id = self.definition.faces.len() as EntityId;
            self.definition.faces.insert(id, face);
        }

        /// The sides between a ring of corners and the ring above it, facing outward when the
        /// rings go counterclockwise.
        pub(crate) fn sides(&mut self, low: &[usize], high: &[usize]) {
            for (i, &corner) in low.iter().enumerate() {
                let j = (i + 1) % low.len();
                self.face(&[vec![corner, low[j], high[j], high[i]]]);
            }
        }

        pub(crate) fn soften(&mut self, low: &[usize], high: &[usize]) {
            for (&a, &b) in low.iter().zip(high) {
                self.edge(a, b).soft = true;
            }
        }

        /// Makes the edges along `path` an arc about `center`, from `from` radians.
        pub(crate) fn arc(
            &mut self,
            path: &[usize],
            center: Point,
            radius: f64,
            from: f64,
            sweep: f64,
        ) {
            let id = self.definition.arcs.len() as EntityId + 1;
            for pair in path.windows(2) {
                self.edge(pair[0], pair[1]).curve_id = Some(id);
            }
            let inches = |value: f64| value / MM_PER_INCH;
            let (sin, cos) = from.sin_cos();
            let arc = ArcCurve {
                center: center.map(inches),
                normal: [0.0, 0.0, 1.0],
                x_axis: [inches(radius * cos), inches(radius * sin), 0.0],
                y_axis: [inches(-radius * sin), inches(radius * cos), 0.0],
                start_angle: 0.0,
                end_angle: sweep,
            };
            self.definition.arcs.insert(id, arc);
        }

        /// A ring of `n` corners, counterclockwise, turned by `phase` of one step.
        pub(crate) fn ring(
            &mut self,
            center: Point,
            radius: f64,
            n: usize,
            phase: f64,
        ) -> Vec<usize> {
            (0..n)
                .map(|i| {
                    let (sin, cos) = (TAU * (i as f64 + phase) / n as f64).sin_cos();
                    let [x, y, z] = center;
                    self.corner([x + radius * cos, y + radius * sin, z])
                })
                .collect()
        }

        /// Marks a ring as a full circle.
        pub(crate) fn circle(&mut self, ring: &[usize], center: Point, radius: f64) {
            let mut path = ring.to_vec();
            path.push(ring[0]);
            self.arc(&path, center, radius, 0.0, TAU);
        }

        /// Moves all there is so far by a rotation about the origin.
        pub(crate) fn rotate(&mut self, moved: impl Fn(Point) -> Point) {
            for vertex in self.definition.vertices.values_mut() {
                [vertex.x, vertex.y, vertex.z] = moved([vertex.x, vertex.y, vertex.z]);
            }
            for arc in self.definition.arcs.values_mut() {
                arc.center = moved(arc.center);
                arc.normal = moved(arc.normal);
                arc.x_axis = moved(arc.x_axis);
                arc.y_axis = moved(arc.y_axis);
            }
        }

        pub(crate) fn read(self, cylinders: bool) -> Document {
            self.read_with(Options {
                cylinders,
                ..Options::default()
            })
        }

        pub(crate) fn read_with(self, options: Options) -> Document {
            let mut model = SkpModel::default();
            *model.root_mut() = self.definition;
            crate::map::document(&model, &Limits::default(), &options).unwrap()
        }

        pub(crate) fn body(self) -> Body {
            self.read(true).parts.remove(0).bodies.remove(0)
        }
    }

    /// A closed round bar standing on the origin, with its two rings.
    pub(crate) fn bar(n: usize, soft: bool, top: f64) -> (Shape, Vec<usize>, Vec<usize>) {
        let mut shape = Shape::default();
        let low = shape.ring([0.0; 3], 10.0, n, 0.0);
        let high = shape.ring([0.0, 0.0, 20.0], top, n, 0.0);
        shape.face(&[low.iter().rev().copied().collect()]);
        shape.face(std::slice::from_ref(&high));
        shape.sides(&low, &high);
        if soft {
            shape.soften(&low, &high);
        }
        shape.circle(&low, [0.0; 3], 10.0);
        shape.circle(&high, [0.0, 0.0, 20.0], top);
        (shape, low, high)
    }

    /// A 40 x 30 x 10 mm box with a round hole of radius 5 about `at`.
    pub(crate) fn holed(at: [f64; 2], phase: f64) -> Shape {
        let mut shape = Shape::default();
        let mut outline = |z| {
            [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]]
                .map(|[x, y]| shape.corner([x, y, z]))
                .to_vec()
        };
        let (low, high) = (outline(0.0), outline(10.0));
        let [x, y] = at;
        let inner_low = shape.ring([x, y, 0.0], 5.0, 24, phase);
        let inner_high = shape.ring([x, y, 10.0], 5.0, 24, phase);
        let reversed = |ring: &[usize]| ring.iter().rev().copied().collect::<Vec<_>>();
        shape.face(&[reversed(&low), inner_low.clone()]);
        shape.face(&[high.clone(), reversed(&inner_high)]);
        shape.sides(&low, &high);
        // The sides of the hole face its axis.
        shape.sides(&reversed(&inner_low), &reversed(&inner_high));
        shape.soften(&inner_low, &inner_high);
        shape.circle(&inner_low, [x, y, 0.0], 5.0);
        shape.circle(&inner_high, [x, y, 10.0], 5.0);
        shape
    }

    pub(crate) fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    /// The area of a polygon with `n` corners on a circle.
    fn polygon(n: usize, radius: f64) -> f64 {
        n as f64 * radius * radius * (TAU / n as f64).sin() / 2.0
    }

    #[test]
    fn a_round_bar_is_a_full_cylinder_and_keeps_its_faces() {
        let body = bar(24, true, 10.0).0.body();
        let plain = bar(24, true, 10.0)
            .0
            .read(false)
            .parts
            .remove(0)
            .bodies
            .remove(0);
        assert!(plain.cylinders.is_empty());
        assert_eq!(body.faces, plain.faces);
        let [found] = body.cylinders.as_slice() else {
            panic!("{:?}", body.cylinders);
        };
        assert!(close(found.radius, 10.0) && close(found.height(), 20.0));
        assert!(found.outward);
        assert_eq!(found.sweep, TAU);
        assert_eq!(found.faces.len(), 24);
        let gain = (PI * 100.0 - polygon(24, 10.0)) * 20.0;
        assert!(close(found.volume_change(), gain));
        // Each face spans its two rim points, which the end faces have too.
        let [low, high] = &found.rims;
        assert_eq!((low.len(), high.len()), (24, 24));
        for (i, &face) in found.faces.iter().enumerate() {
            let outer = &body.faces[face].outer;
            for rim in [low, high] {
                assert!(outer.contains(&rim[i]) && outer.contains(&rim[(i + 1) % 24]));
            }
        }
        // The rims go counterclockwise about the axis.
        let u = flat(minus(low[0], found.centers[0]), found.axis);
        let v = flat(minus(low[1], found.centers[0]), found.axis);
        assert!(turn(u, v, found.axis) > 0.0);
    }

    #[test]
    fn a_hole_through_a_box_takes_volume_away() {
        let body = holed([20.0, 15.0], 0.0).body();
        assert!(body.closed);
        let [found] = body.cylinders.as_slice() else {
            panic!("{:?}", body.cylinders);
        };
        assert!(!found.outward);
        assert_eq!(found.sweep, TAU);
        let loss = (PI * 25.0 - polygon(24, 5.0)) * 10.0;
        assert!(close(found.volume_change(), -loss));
    }

    #[test]
    fn a_wall_thinner_than_the_gap_keeps_the_hole_faceted() {
        // Half a step around, so the middle of a facet looks at the side of the box. The circle
        // reaches 0.04 mm farther than the facet there.
        let thin = holed([40.0 - 4.98, 15.0], 0.5).body();
        assert!(thin.cylinders.is_empty());
        let thick = holed([40.0 - 5.02, 15.0], 0.5).body();
        assert_eq!(thick.cylinders.len(), 1);
    }

    #[test]
    fn rounded_corners_are_quarter_cylinders() {
        let mut shape = Shape::default();
        let centers = [[35.0, 25.0], [5.0, 25.0], [5.0, 5.0], [35.0, 5.0]];
        let mut ring = |z: f64| {
            let mut all = Vec::new();
            for (quarter, [x, y]) in centers.iter().enumerate() {
                for step in 0..=6 {
                    let angle = PI / 12.0 * (quarter * 6 + step) as f64;
                    let (sin, cos) = angle.sin_cos();
                    all.push(shape.corner([x + 5.0 * cos, y + 5.0 * sin, z]));
                }
            }
            all
        };
        let (low, high) = (ring(0.0), ring(8.0));
        shape.face(&[low.iter().rev().copied().collect()]);
        shape.face(std::slice::from_ref(&high));
        shape.sides(&low, &high);
        shape.soften(&low, &high);
        for (ring, z) in [(&low, 0.0), (&high, 8.0)] {
            for (quarter, [x, y]) in centers.iter().enumerate() {
                let path = &ring[quarter * 7..quarter * 7 + 7];
                let from = PI / 2.0 * quarter as f64;
                shape.arc(path, [*x, *y, z], 5.0, from, PI / 2.0);
            }
        }
        let body = shape.body();
        assert!(body.closed);
        assert_eq!(body.cylinders.len(), 4);
        for found in &body.cylinders {
            assert!(found.outward && close(found.sweep, PI / 2.0));
            assert_eq!(found.faces.len(), 6);
            assert_eq!(found.rims[0].len(), 7);
        }
    }

    /// The same arc, which must start at angle zero, stored from its other end about the opposite
    /// normal.
    fn other_way(arc: &mut ArcCurve) {
        let (sin, cos) = arc.end_angle.sin_cos();
        let (x, y) = (arc.x_axis, arc.y_axis);
        arc.x_axis = plus(x.map(|v| v * cos), y.map(|v| v * sin));
        arc.y_axis = minus(x.map(|v| v * sin), y.map(|v| v * cos));
        arc.normal = arc.normal.map(|v| -v);
    }

    /// The same arc, stored from its end angle back to its start angle.
    fn backward(arc: &mut ArcCurve) {
        std::mem::swap(&mut arc.start_angle, &mut arc.end_angle);
    }

    /// Checks that both rims go counterclockwise about the axis, side by side.
    fn assert_in_order(found: &Cylinder) {
        let [low, high] = &found.rims;
        assert_eq!(low.len(), high.len());
        let up = minus(found.centers[1], found.centers[0]);
        assert!(close(dot(up, found.axis), found.height()));
        for (&a, &b) in low.iter().zip(high) {
            assert!(length(minus(minus(b, a), up)) < 1e-6);
        }
        for pair in low.windows(2) {
            let (u, v) = (found.radial(pair[0]), found.radial(pair[1]));
            assert!(turn(u, v, found.axis) > 0.0);
        }
        assert!(length(minus(unit(found.radial(low[0])), found.start)) < 1e-6);
    }

    /// A closed quarter of a round bar. The corners of its upper arc are numbered from the other
    /// end when `renumbered`, so its edges are stored the other way around.
    pub(crate) fn quarter(renumbered: bool) -> Shape {
        let mut shape = Shape::default();
        let mut ring = |z: f64, renumbered: bool| {
            let mut steps: Vec<usize> = (0..=6).collect();
            if renumbered {
                steps.reverse();
            }
            let mut all: Vec<usize> = steps
                .iter()
                .map(|&step| {
                    let (sin, cos) = (PI / 12.0 * step as f64).sin_cos();
                    shape.corner([10.0 * cos, 10.0 * sin, z])
                })
                .collect();
            if renumbered {
                all.reverse();
            }
            all.push(shape.corner([0.0, 0.0, z]));
            all
        };
        let (low, high) = (ring(0.0, false), ring(20.0, renumbered));
        shape.face(&[low.iter().rev().copied().collect()]);
        shape.face(std::slice::from_ref(&high));
        shape.sides(&low, &high);
        shape.soften(&low[..7], &high[..7]);
        shape.arc(&low[..7], [0.0; 3], 10.0, 0.0, PI / 2.0);
        shape.arc(&high[..7], [0.0, 0.0, 20.0], 10.0, 0.0, PI / 2.0);
        shape
    }

    #[test]
    fn the_way_an_arc_is_stored_does_not_matter() {
        let changes: [fn(&mut ArcCurve); 3] = [other_way, backward, |arc| {
            other_way(arc);
            backward(arc);
        }];
        for renumbered in [false, true] {
            for change in changes {
                for ends in [&[1][..], &[2], &[1, 2]] {
                    let mut shape = quarter(renumbered);
                    for id in ends {
                        change(shape.definition.arcs.get_mut(id).unwrap());
                    }
                    let body = shape.body();
                    assert!(body.closed);
                    let [found] = body.cylinders.as_slice() else {
                        panic!("{:?}", body.cylinders);
                    };
                    assert!(close(found.sweep, PI / 2.0) && found.outward);
                    assert_eq!((found.faces.len(), found.rims[0].len()), (6, 7));
                    assert_in_order(found);
                }
            }
        }
    }

    #[test]
    fn full_circles_may_start_anywhere_and_go_either_way() {
        let (mut shape, ..) = bar(24, true, 10.0);
        let arc = shape.definition.arcs.get_mut(&2).unwrap();
        // From a quarter turn on, about the opposite normal, and then backward.
        (arc.x_axis, arc.y_axis) = (arc.y_axis, arc.x_axis);
        arc.normal = [0.0, 0.0, -1.0];
        backward(arc);
        let body = shape.body();
        let [found] = body.cylinders.as_slice() else {
            panic!("{:?}", body.cylinders);
        };
        assert_eq!((found.sweep, found.faces.len()), (TAU, 24));
        assert_in_order(found);
    }

    #[test]
    fn a_corner_off_its_arc_keeps_the_faces_flat() {
        let (mut shape, _, high) = bar(24, true, 10.0);
        let vertex = shape
            .definition
            .vertices
            .get_mut(&(high[0] as EntityId + 1));
        vertex.unwrap().x += 0.01 / MM_PER_INCH;
        assert!(shape.body().cylinders.is_empty());
    }

    #[test]
    fn hard_edges_and_coarse_circles_stay_prisms() {
        assert!(bar(24, false, 10.0).0.body().cylinders.is_empty());
        assert!(bar(6, true, 10.0).0.body().cylinders.is_empty());
        assert_eq!(bar(12, true, 10.0).0.body().cylinders.len(), 1);
        // One hard side is enough.
        let (mut shape, low, high) = bar(24, true, 10.0);
        shape.edge(low[3], high[3]).soft = false;
        assert!(shape.body().cylinders.is_empty());
    }

    #[test]
    fn two_radii_are_no_cylinder() {
        assert!(bar(24, true, 8.0).0.body().cylinders.is_empty());
    }

    #[test]
    fn a_hollow_round_space_faces_its_axis() {
        let (mut shape, ..) = bar(24, true, 10.0);
        // Every face of the bar looks into it, and a box is around it.
        for face in shape.definition.faces.values_mut() {
            for around in &mut face.loops {
                around.reverse();
                around.iter_mut().for_each(|used| used.orientation *= -1);
            }
        }
        let corners: Vec<usize> = (0..8)
            .map(|i| {
                let pick = |bit: usize, low, high| if i & bit == 0 { low } else { high };
                let point = [
                    pick(1, -20.0, 20.0),
                    pick(2, -20.0, 20.0),
                    pick(4, -5.0, 30.0),
                ];
                shape.corner(point)
            })
            .collect();
        for face in [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ] {
            shape.face(&[face.map(|i| corners[i]).to_vec()]);
        }
        let body = shape.body();
        assert_eq!(body.cavities.len(), 1);
        let [found] = body.cylinders.as_slice() else {
            panic!("{:?}", body.cylinders);
        };
        assert!(!found.outward && found.volume_change() < 0.0);
        let all: Vec<_> = body.all_faces().collect();
        assert!(found
            .faces
            .iter()
            .all(|&face| face >= 6 && face < all.len()));
    }

    #[test]
    fn a_scaled_placement_keeps_only_what_is_still_round() {
        let mut doc = bar(24, true, 10.0).0.read(true);
        doc.root = None;
        for scale in [[2.0, 2.0, 2.0], [1.0, 1.0, 3.0], [2.0, 1.0, 1.0]] {
            let [x, y, z] = scale;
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
        let cylinders = |i: usize| &rigid.parts[rigid.instances[i].part].bodies[0].cylinders;
        let size = |i: usize| (cylinders(i)[0].radius, cylinders(i)[0].height());
        assert!(close(size(0).0, 20.0) && close(size(0).1, 40.0));
        assert!(close(size(1).0, 10.0) && close(size(1).1, 60.0));
        assert!(cylinders(2).is_empty());
        let stretched = &rigid.parts[rigid.instances[2].part].bodies[0];
        assert_eq!(stretched.faces.len(), 26);
    }

    #[test]
    fn a_document_without_arcs_has_none() {
        let mut shape = bar(24, true, 10.0).0;
        shape.definition.arcs.clear();
        let doc: Document = shape.read(true);
        assert!(doc.parts[0].bodies[0].cylinders.is_empty());
    }

    /// Two 24-sided holes of radius 10 through a 70 x 40 x 10 mm plate, their rings turned a
    /// quarter step, with `apart` between the axes.
    fn two_holes(apart: f64) -> Body {
        let mut shape = Shape::default();
        let mut outline = |z| {
            [[0.0, 0.0], [70.0, 0.0], [70.0, 40.0], [0.0, 40.0]]
                .map(|[x, y]| shape.corner([x, y, z]))
                .to_vec()
        };
        let (low, high) = (outline(0.0), outline(10.0));
        let reversed = |ring: &[usize]| ring.iter().rev().copied().collect::<Vec<_>>();
        let (mut bottom, mut top) = (vec![reversed(&low)], vec![high.clone()]);
        shape.sides(&low, &high);
        for x in [20.0, 20.0 + apart] {
            let down = shape.ring([x, 20.0, 0.0], 10.0, 24, 0.25);
            let up = shape.ring([x, 20.0, 10.0], 10.0, 24, 0.25);
            shape.sides(&reversed(&down), &reversed(&up));
            shape.soften(&down, &up);
            shape.circle(&down, [x, 20.0, 0.0], 10.0);
            shape.circle(&up, [x, 20.0, 10.0], 10.0);
            bottom.push(down);
            top.push(reversed(&up));
        }
        shape.face(&bottom);
        shape.face(&top);
        shape.body()
    }

    #[test]
    fn holes_whose_true_circles_cross_stay_faceted() {
        // The facets are 0.013 mm apart, and the circles overlap by 0.03 mm.
        let body = two_holes(19.97);
        assert!(body.closed);
        assert!(body.cylinders.is_empty());
    }

    #[test]
    fn holes_well_apart_are_both_cylinders() {
        assert_eq!(two_holes(25.0).cylinders.len(), 2);
    }

    /// A 40 mm cube with two holes of radius 5 at right angles, `apart` between their axes, and
    /// turned so that no side of it is along an axis of the part.
    pub(crate) fn crossing_holes(apart: f64) -> Shape {
        crossing(apart, 0.0)
    }

    /// The same, where the radius of the second hole is off by `taper` at each end, wider at first.
    pub(crate) fn crossing(apart: f64, taper: f64) -> Shape {
        let reversed = |ring: &[usize]| ring.iter().rev().copied().collect::<Vec<_>>();
        let mut shape = Shape::default();
        let hole = |shape: &mut Shape, [x, y]: [f64; 2], taper: f64| {
            // The middles of facets look at the other hole.
            let low = shape.ring([x, y, 0.0], 5.0 + taper, 24, 0.5);
            let high = shape.ring([x, y, 40.0], 5.0 - taper, 24, 0.5);
            shape.sides(&reversed(&low), &reversed(&high));
            shape.soften(&low, &high);
            shape.circle(&low, [x, y, 0.0], 5.0 + taper);
            shape.circle(&high, [x, y, 40.0], 5.0 - taper);
            (low, high)
        };
        // The first hole is laid along x.
        let (left, right) = hole(&mut shape, [10.0, 20.0], 0.0);
        shape.rotate(|[x, y, z]| [z, x, y]);
        let (down, up) = hole(&mut shape, [20.0, 10.0 + apart], taper);
        let mut outline = |z| {
            [[0.0, 0.0], [40.0, 0.0], [40.0, 40.0], [0.0, 40.0]]
                .map(|[x, y]| shape.corner([x, y, z]))
        };
        let ([a, b, c, d], [e, f, g, h]) = (outline(0.0), outline(40.0));
        shape.face(&[vec![d, c, b, a], down]);
        shape.face(&[vec![e, f, g, h], reversed(&up)]);
        shape.face(&[vec![a, b, f, e]]);
        shape.face(&[vec![b, c, g, f], reversed(&right)]);
        shape.face(&[vec![c, d, h, g]]);
        shape.face(&[vec![d, a, e, h], left]);
        let ((s, c), (t, d)) = (0.6_f64.sin_cos(), 0.7_f64.sin_cos());
        shape.rotate(|[x, y, z]| [c * x - s * y, s * x + c * y, z]);
        shape.rotate(|[x, y, z]| [x, d * y - t * z, t * y + d * z]);
        shape
    }

    #[test]
    fn crossing_holes_that_do_not_meet_are_both_cylinders() {
        for apart in [20.0, 10.03] {
            let body = crossing_holes(apart).body();
            assert!(body.closed);
            assert_eq!(body.cylinders.len(), 2);
            assert!(body.cylinders.iter().all(|found| !found.outward));
        }
        // The facets are still 0.05 mm apart, and the true surfaces overlap by 0.03 mm.
        let body = crossing_holes(9.97).body();
        assert!(body.closed);
        assert!(body.cylinders.is_empty());
    }

    #[test]
    fn a_boss_beside_a_hole_stays_faceted_when_their_circles_cross() {
        let boss_and_hole = |apart: f64| {
            let mut shape = Shape::default();
            let mut outline = |z| {
                [[0.0, 0.0], [70.0, 0.0], [70.0, 40.0], [0.0, 40.0]]
                    .map(|[x, y]| shape.corner([x, y, z]))
                    .to_vec()
            };
            let (low, high) = (outline(0.0), outline(10.0));
            let reversed = |ring: &[usize]| ring.iter().rev().copied().collect::<Vec<_>>();
            shape.sides(&low, &high);
            let x = 20.0 + apart;
            let down = shape.ring([20.0, 20.0, 0.0], 10.0, 24, 0.25);
            let up = shape.ring([20.0, 20.0, 10.0], 10.0, 24, 0.25);
            shape.sides(&reversed(&down), &reversed(&up));
            let root = shape.ring([x, 20.0, 10.0], 10.0, 24, 0.25);
            let cap = shape.ring([x, 20.0, 20.0], 10.0, 24, 0.25);
            shape.sides(&root, &cap);
            for (one, two, x, z) in [(&down, &up, 20.0, 0.0), (&root, &cap, x, 10.0)] {
                shape.soften(one, two);
                shape.circle(one, [x, 20.0, z], 10.0);
                shape.circle(two, [x, 20.0, z + 10.0], 10.0);
            }
            shape.face(&[reversed(&low), down.clone()]);
            shape.face(&[high.clone(), reversed(&up), reversed(&root)]);
            shape.face(std::slice::from_ref(&cap));
            shape.body()
        };
        assert!(boss_and_hole(19.97).cylinders.is_empty());
        assert_eq!(boss_and_hole(25.0).cylinders.len(), 2);
    }

    /// A round tube of outer radius 10 and height 20.
    fn tube(inner: f64) -> Body {
        let mut shape = Shape::default();
        let mut rings = |radius| {
            let low = shape.ring([0.0; 3], radius, 24, 0.0);
            let high = shape.ring([0.0, 0.0, 20.0], radius, 24, 0.0);
            shape.soften(&low, &high);
            shape.circle(&low, [0.0; 3], radius);
            shape.circle(&high, [0.0, 0.0, 20.0], radius);
            (low, high)
        };
        let ((outer_low, outer_high), (inner_low, inner_high)) = (rings(10.0), rings(inner));
        let reversed = |ring: &[usize]| ring.iter().rev().copied().collect::<Vec<_>>();
        shape.sides(&outer_low, &outer_high);
        shape.sides(&reversed(&inner_low), &reversed(&inner_high));
        shape.face(&[reversed(&outer_low), inner_low.clone()]);
        shape.face(&[outer_high.clone(), reversed(&inner_high)]);
        shape.body()
    }

    #[test]
    fn coaxial_tubes_are_both_cylinders() {
        // The middles of the outer facets are 9.914 mm from the axis.
        for inner in [5.0, 9.9] {
            let body = tube(inner);
            assert!(body.closed);
            assert_eq!(body.cylinders.len(), 2);
        }
    }

    #[test]
    fn a_tube_thinner_than_the_gap_stays_faceted() {
        let body = tube(9.95);
        assert!(body.closed);
        assert_eq!(body.faces.len(), 50);
        assert!(body.cylinders.is_empty());
        // The true inner surface would cut the outer facets if it were used alone.
        let round = |radius| surface([0.0; 3], [0.0, 0.0, 1.0], radius, 0.0, TAU);
        let (outer, inner) = (round(10.0), round(9.95));
        assert!(!outer.circles_cross(&inner));
        assert!(outer.entered_by(&inner) && !inner.entered_by(&outer));
    }

    /// A surface from `from` through `sweep` radians about `at`, in 15 degree steps.
    pub(crate) fn surface(at: Point, axis: Point, radius: f64, from: f64, sweep: f64) -> Cylinder {
        let x = unit(flat([0.6, 0.64, 0.48], axis));
        let x = if axis == [0.0, 0.0, 1.0] {
            [1.0, 0.0, 0.0]
        } else {
            x
        };
        let y = cross(axis, x);
        let steps = (sweep / (PI / 12.0)).round() as usize;
        let full = sweep == TAU;
        let rim = |center: Point| -> Vec<Point> {
            (0..steps + usize::from(!full))
                .map(|i| {
                    let (sin, cos) = (from + PI / 12.0 * i as f64).sin_cos();
                    let out = plus(x.map(|v| v * cos), y.map(|v| v * sin));
                    plus(center, out.map(|v| v * radius))
                })
                .collect()
        };
        let top = plus(at, axis.map(|v| v * 10.0));
        let (sin, cos) = from.sin_cos();
        Cylinder {
            radius,
            axis,
            centers: [at, top],
            start: plus(x.map(|v| v * cos), y.map(|v| v * sin)),
            sweep,
            outward: true,
            faces: (0..steps).collect(),
            rims: [rim(at), rim(top)],
            shared: [false; 2],
        }
    }

    fn clash(one: &Cylinder, two: &Cylinder) -> bool {
        let both = [one.clone(), two.clone()];
        let found = clashing(&both, &mut 0).unwrap();
        assert_eq!(found[0], found[1]);
        found[0]
    }

    #[test]
    fn surfaces_that_touch_or_nest_do_not_clash() {
        const UP: Point = [0.0, 0.0, 1.0];
        let round = |x: f64, radius| surface([x, 0.0, 0.0], UP, radius, 0.0, TAU);
        // Nearly touching from inside, then through.
        assert!(!clash(&round(0.0, 10.0), &round(4.0, 5.0)));
        assert!(clash(&round(0.0, 10.0), &round(5.03, 5.0)));
        // An S bend: two quarters that meet on one line.
        let one = surface([0.0; 3], UP, 5.0, 0.0, PI / 2.0);
        let two = surface([0.0, 10.0, 0.0], UP, 5.0, 1.5 * PI, PI / 2.0);
        assert!(!clash(&one, &two));
        // A lens: two arcs that cross, but only where both end.
        let left = surface([-5.0, 0.0, 0.0], UP, 10.0, -PI / 3.0, 2.0 * PI / 3.0);
        let right = surface([5.0, 0.0, 0.0], UP, 10.0, 2.0 * PI / 3.0, 2.0 * PI / 3.0);
        assert!(!clash(&left, &right));
        // Along another axis: apart, inside, and through.
        let lying = |z, radius| surface([0.0, 0.0, z], [1.0, 0.0, 0.0], radius, 0.0, TAU);
        assert!(!clash(&round(0.0, 10.0), &lying(40.0, 2.0)));
        assert!(!clash(&round(0.0, 30.0), &lying(5.0, 1.0)));
        assert!(clash(&round(0.0, 10.0), &lying(5.0, 1.0)));
    }

    #[test]
    fn skew_surfaces_clash_unless_surely_apart() {
        let (a, b) = (unit([1.0, -1.0, 0.0]), unit([1.0, 1.0, -2.0]));
        let across = unit([1.0, 1.0, 1.0]);
        let scaled = |v: Point, by: f64| v.map(|value| value * by);
        let one = surface(scaled(a, -5.0), a, 2.0, 0.0, TAU);
        // Side by side at the middle of both.
        let beside = |apart| {
            let at = minus(scaled(across, apart), scaled(b, 5.0));
            surface(at, b, 2.0, 0.0, TAU)
        };
        // The end of one toward the side of the other.
        let beyond = |apart| surface(scaled(b, apart), b, 2.0, 0.0, TAU);
        for (near, far) in [
            (beside(3.99), beside(4.01)),
            (beyond(1.99), beyond(2.01)),
            (beside(0.0), beside(6.0)),
        ] {
            assert!(clash(&one, &near) && clash(&near, &one));
            assert!(!clash(&one, &far) && !clash(&far, &one));
            // Their boxes do not tell them apart.
            let ((low, high), (from, to)) = (one.bounds(), far.bounds());
            assert!((0..3).all(|i| low[i] <= to[i] && from[i] <= high[i]));
        }
        // At a slant, and with the nearest points at two ends.
        let slanted = |x| surface([x, 0.0, 0.0], [0.6, 0.0, 0.8], 1.0, 0.0, TAU);
        let upright = surface([0.0; 3], [0.0, 0.0, 1.0], 1.0, 0.0, TAU);
        assert!(!upright.apart(&slanted(1.5)));
        assert!(upright.apart(&slanted(2.5)));
    }

    /// Lines in and around a surface of radius 10 and height 10 at the origin, many of them level,
    /// and many that start or end at the height of an end or next to it.
    pub(crate) fn lines_about(count: usize) -> Vec<(Point, Point)> {
        let mut state = 7_u64;
        let mut next = |choices: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % choices
        };
        let heights = [
            -3.0, -1e-5, -5e-6, 0.0, 4.0, 10.0, 10.000005, 10.00001, 13.0,
        ];
        let mut point = || {
            let [x, y] = [0; 2].map(|_| next(3001) as f64 / 100.0 - 15.0);
            [x, y, heights[next(9) as usize]]
        };
        (0..count).map(|_| (point(), point())).collect()
    }

    #[test]
    fn edges_beyond_the_ends_are_passed_over_without_a_change() {
        let mut seen = [0; 2];
        for sweep in [TAU, PI / 2.0] {
            let round = surface([0.0; 3], [0.0, 0.0, 1.0], 10.0, 0.0, sweep);
            for line in lines_about(2000) {
                let plainly = round.chords().all(|(a, b)| {
                    let toward = unit(plus(round.radial(a), round.radial(b)));
                    let reach = dot(round.radial(a), toward);
                    !round.crosses(toward, reach, line.0, line.1)
                });
                assert_eq!(round.clear_of(&[line], &mut 0), plainly, "{line:?}");
                seen[usize::from(plainly)] += 1;
            }
        }
        assert!(seen[0] > 100 && seen[1] > 100, "{seen:?}");
    }

    #[test]
    fn an_arc_that_states_another_angle_says_nothing() {
        let arc = |end_angle| ArcCurve {
            end_angle,
            ..Default::default()
        };
        assert!(covers(&arc(PI / 2.0), PI / 2.0, false));
        assert!(!covers(&arc(-1.5 * PI), PI / 2.0, false));
        assert!(!covers(&arc(2.5 * PI), PI / 2.0, false));
        assert!(covers(&arc(0.0), TAU, true));
        assert!(covers(&arc(TAU), TAU, true));
        // Either way around.
        assert!(covers(&arc(-PI / 2.0), PI / 2.0, false));
        assert!(covers(&arc(-TAU), TAU, true));
        assert!(!covers(&arc(-PI / 2.0), TAU, true));
        assert!(!covers(&arc(f64::NAN), PI / 2.0, false));
    }
}
