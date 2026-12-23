//! Right circular cylinders the file states: two arcs of one radius on one axis, joined by flat
//! sides whose edges are soft or smooth. Nothing is fitted to points, and the faces stay as they are.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::{PI, TAU};

use openskp::{ArcCurve, Definition, EntityId};

use crate::map::{area_vector, cross, dot, length, minus, Bounded, Side, MM_PER_INCH};
use crate::Point;

/// How far a corner may be from its arc, beside the radius.
const NEAR: f64 = 1e-6;

/// How far angles may be off, in radians.
const ANGLE: f64 = 1e-6;

/// The most one facet may turn, so that a hexagon stays a hexagon: 12 sides to a full turn.
const MOST_TURN: f64 = PI / 6.0;

/// The least one facet may turn. Flatter ones are joined into one face elsewhere.
const LEAST_TURN: f64 = 1e-3;

/// How far a face at the end of a cylinder may be from the plane of its arc, in millimeters.
const OFF_END: f64 = 1e-4;

/// Bounds the checks around the cylinders of a whole file. Past it, the rest stay faceted.
const MOST_WORK: usize = 200_000_000;

/// A right circular cylinder, full or partial, in the coordinates of its part, in millimeters.
///
/// The faces it stands for stay in the body as they are, so it can be ignored. To use the true
/// surface, put it in place of [`Cylinder::faces`], and in every other face of the body put the
/// arc in place of each straight side between neighboring points of [`Cylinder::rims`]. Both sides
/// of a rim then follow the same curve, and a closed body stays watertight. The straight lines at
/// the two ends of a partial cylinder do not change. Each cylinder can be used or left on its own.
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
        let next = rim.iter().cycle().skip(1);
        rim.iter()
            .copied()
            .zip(next.copied())
            .take(self.faces.len())
    }

    /// Where a point on the first rim is from the axis.
    fn radial(&self, point: Point) -> Point {
        let [center, _] = self.centers;
        flat(minus(point, center), self.axis)
    }

    /// The middle of every arc on both rims.
    fn middles(&self) -> impl Iterator<Item = Point> + '_ {
        let [low, high] = self.centers;
        let up = minus(high, low);
        self.chords().flat_map(move |(a, b)| {
            let toward = unit(plus(self.radial(a), self.radial(b)));
            let middle = plus(low, toward.map(|value| value * self.radius));
            [middle, plus(middle, up)]
        })
    }

    /// Whether nothing comes between the facets and the true surface, where it would cross it.
    fn clear_of(&self, segments: &[(Point, Point)], work: &mut usize) -> bool {
        if !spend(work, self.faces.len().saturating_mul(segments.len())) {
            return false;
        }
        self.chords().all(|(a, b)| {
            let toward = unit(plus(self.radial(a), self.radial(b)));
            let reach = dot(self.radial(a), toward);
            segments
                .iter()
                .all(|&(p, q)| !self.crosses(toward, reach, p, q))
        })
    }

    /// Whether the line from `p` to `q` passes beyond the facet that is `reach` from the axis
    /// toward `toward`, and inside the circle.
    fn crosses(&self, toward: Point, reach: f64, p: Point, q: Point) -> bool {
        let [center, _] = self.centers;
        let tolerance = self.radius * NEAR;
        let (p, step) = (minus(p, center), minus(q, p));
        let (mut low, mut high) = (0.0_f64, 1.0_f64);
        // The part of the line where each of `at + t * along` is above zero: between the two
        // ends, and beyond the facet.
        let above = [
            (dot(p, self.axis) + tolerance, dot(step, self.axis)),
            (
                self.height() + tolerance - dot(p, self.axis),
                -dot(step, self.axis),
            ),
            (dot(p, toward) - reach - tolerance, dot(step, toward)),
        ];
        for (at, along) in above {
            if along > 0.0 {
                low = low.max(-at / along);
            } else if along < 0.0 {
                high = high.min(-at / along);
            } else if at < 0.0 {
                return false;
            }
        }
        if low > high {
            return false;
        }
        let (p, step) = (flat(p, self.axis), flat(step, self.axis));
        let square = dot(step, step);
        let nearest = if square > 0.0 {
            (-dot(p, step) / square).clamp(low, high)
        } else {
            low
        };
        length(plus(p, step.map(|value| value * nearest))) < self.radius - tolerance
    }

    /// The cylinder moved by the linear map `apply`, which must not mirror, or nothing when it is
    /// then no right circular cylinder.
    pub(crate) fn transformed(&self, apply: impl Fn(Point) -> Point) -> Option<Cylinder> {
        let axis = apply(self.axis);
        let (x, y) = (apply(self.start), apply(cross(self.axis, self.start)));
        let (size, along) = (length(x), length(axis));
        let square = |a: Point, b: Point, most: f64| dot(a, b).abs() <= NEAR * most;
        let round = (length(y) - size).abs() <= NEAR * size
            && square(x, y, size * size)
            && square(x, axis, size * along)
            && square(y, axis, size * along);
        if !round || size <= 0.0 || along <= 0.0 || !(size + along).is_finite() {
            return None;
        }
        let moved = |points: &Vec<Point>| points.iter().map(|&p| apply(p)).collect();
        let [low, high] = &self.rims;
        Some(Cylinder {
            radius: self.radius * size,
            axis: axis.map(|value| value / along),
            centers: self.centers.map(&apply),
            start: x.map(|value| value / size),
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

/// A flat face that may be a side of a cylinder.
struct Facet {
    face: usize,
    /// Its sides along the two arcs, in the order of the arcs' numbers.
    chords: [Side; 2],
    generators: [EntityId; 2],
}

/// The cylinders among the faces of one body. `work` counts over the whole file.
pub(crate) fn find(
    definition: &Definition,
    faces: &[Bounded],
    cavities: &[Vec<Bounded>],
    closed: bool,
    work: &mut usize,
) -> Vec<Cylinder> {
    if definition.arcs.is_empty() {
        return Vec::new();
    }
    let all: Vec<&Bounded> = faces.iter().chain(cavities.iter().flatten()).collect();
    let mut groups: BTreeMap<(EntityId, EntityId), Vec<Facet>> = BTreeMap::new();
    for (index, face) in all.iter().enumerate() {
        if let Some((arcs, facet)) = facet(definition, index, face) {
            groups.entry(arcs).or_default().push(facet);
        }
    }
    if groups.is_empty() {
        return Vec::new();
    }
    let mut uses: HashMap<EntityId, Vec<usize>> = HashMap::new();
    let mut edges: BTreeMap<EntityId, (Point, Point)> = BTreeMap::new();
    for (index, face) in all.iter().enumerate() {
        for side in &face.edges {
            uses.entry(side.edge).or_default().push(index);
            edges.insert(side.edge, (side.from.1, side.to.1));
        }
    }
    let found: Vec<Cylinder> = groups
        .iter()
        .filter_map(|(&arcs, facets)| cylinder(definition, arcs, facets, &all, &uses, closed, work))
        .collect();
    // The middles of the arcs count too, as two true surfaces may cross where their facets don't.
    let mut near: Vec<(Point, Point)> = edges.into_values().collect();
    near.extend(found.iter().flat_map(Cylinder::middles).map(|p| (p, p)));
    found
        .into_iter()
        .filter(|found| found.clear_of(&near, work))
        .collect()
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
    let edge = |side: Side| definition.edges.get(&side.edge);
    let soft = |side: Side| edge(side).is_some_and(|edge| edge.soft || edge.smooth);
    let arc = |side: Side| {
        let curve = edge(side).and_then(|edge| edge.curve_id);
        curve.filter(|curve| definition.arcs.contains_key(curve))
    };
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
            chords,
            generators,
        };
        return Some((arcs, facet));
    }
    None
}

/// What an arc states, in millimeters.
struct Circle {
    center: Point,
    normal: Point,
    radius: f64,
}

/// Nothing when the arc is not part of a circle, as after an uneven scale.
fn circle(arc: &ArcCurve) -> Option<Circle> {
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

/// Whether an arc says it covers `angle`, or a full turn when `full`.
fn covers(arc: &ArcCurve, angle: f64, full: bool) -> bool {
    if full || arc.is_full_circle() {
        return full && arc.is_full_circle();
    }
    let stated = arc.end_angle - arc.start_angle;
    [stated.abs(), stated.rem_euclid(TAU)]
        .iter()
        .any(|stated| (stated - angle).abs() <= ANGLE)
}

/// One facet along a cylinder: its position in the group, and the generators it is entered and
/// left through.
type Step = (usize, EntityId, EntityId);

/// The facets in order, and whether they go all the way around. Nothing when they are not one
/// strip.
fn walk(facets: &[Facet], uses: &HashMap<EntityId, Vec<usize>>) -> Option<(Vec<Step>, bool)> {
    let mut on: HashMap<EntityId, Vec<usize>> = HashMap::new();
    for (index, facet) in facets.iter().enumerate() {
        for generator in facet.generators {
            // A third face on this line, such as a wall inside.
            if uses.get(&generator)?.len() > 2 {
                return None;
            }
            on.entry(generator).or_default().push(index);
        }
    }
    let end = facets.iter().enumerate().find_map(|(index, facet)| {
        let mut ends = facet.generators.into_iter();
        let end = ends.find(|g| on.get(g).is_some_and(|facets| facets.len() == 1));
        end.map(|end| (index, end))
    });
    let [any, _] = facets.first()?.generators;
    let (mut at, mut entry) = end.unwrap_or((0, any));
    let start = at;
    let mut order = Vec::with_capacity(facets.len());
    while order.len() < facets.len() {
        let [g, h] = facets.get(at)?.generators;
        let exit = if g == entry { h } else { g };
        order.push((at, entry, exit));
        match on.get(&exit)?.iter().find(|&&next| next != at) {
            Some(&next) if next != start => (at, entry) = (next, exit),
            _ => break,
        }
    }
    (order.len() == facets.len()).then_some((order, end.is_none()))
}

/// The cylinder these facets make, when every one of them and every face at its ends agree.
fn cylinder(
    definition: &Definition,
    (first, second): (EntityId, EntityId),
    facets: &[Facet],
    all: &[&Bounded],
    uses: &HashMap<EntityId, Vec<usize>>,
    closed: bool,
    work: &mut usize,
) -> Option<Cylinder> {
    let arcs = [definition.arcs.get(&first)?, definition.arcs.get(&second)?];
    let [one, two] = arcs;
    let (one, two) = (circle(one)?, circle(two)?);
    let radius = one.radius;
    let tolerance = radius * NEAR;
    let up = minus(two.center, one.center);
    let height = length(up);
    if height <= tolerance || !height.is_finite() || (two.radius - radius).abs() > tolerance {
        return None;
    }
    let mut axis = up.map(|value| value / height);
    if [one.normal, two.normal]
        .iter()
        .any(|&normal| length(cross(normal, axis)) > ANGLE)
    {
        return None;
    }

    let (order, full) = walk(facets, uses)?;
    let corner = |side: Side, generator: EntityId| -> Option<Point> {
        let edge = definition.edges.get(&generator)?;
        let mut ends = [side.from, side.to].into_iter();
        let end = ends.find(|end| end.0 == edge.v1_id || end.0 == edge.v2_id);
        end.map(|end| end.1)
    };
    let mut rims = [Vec::new(), Vec::new()];
    for &(at, entry, _) in &order {
        for (rim, &chord) in rims.iter_mut().zip(&facets.get(at)?.chords) {
            rim.push(corner(chord, entry)?);
        }
    }
    if !full {
        let &(at, _, exit) = order.last()?;
        for (rim, &chord) in rims.iter_mut().zip(&facets.get(at)?.chords) {
            rim.push(corner(chord, exit)?);
        }
    }

    let mut centers = [one.center, two.center];
    for (rim, center) in rims.iter().zip(centers) {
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
    let slanted = |(&a, &b): (&Point, &Point)| length(minus(minus(b, a), up)) > tolerance;
    if low.iter().zip(high).any(slanted) {
        return None;
    }

    let look = all.get(facets.first()?.face)?;
    let next = low.iter().cycle().skip(1);
    let (mut covered, mut way, mut side) = (0.0, 0.0, 0.0);
    for (&(at, ..), (&a, &b)) in order.iter().zip(low.iter().zip(next)) {
        let face = all.get(facets.get(at)?.face)?;
        let [center, _] = centers;
        let (u, v) = (flat(minus(a, center), axis), flat(minus(b, center), axis));
        let turn = turn(u, v, axis);
        let facing = dot(area_vector(&face.face.outer), plus(u, v));
        // Every facet turns the same way and faces the same side.
        let odd = !(LEAST_TURN..=MOST_TURN + ANGLE).contains(&turn.abs())
            || turn * way < 0.0
            || facing * side < 0.0
            || facing == 0.0
            || !face.looks_like(look, closed);
        if odd {
            return None;
        }
        (way, side) = (turn, facing);
        covered += turn.abs();
    }
    let turns = if full {
        (covered - TAU).abs() <= ANGLE
    } else {
        covered < TAU - ANGLE
    };
    if !turns || !arcs.iter().all(|arc| covers(arc, covered, full)) {
        return None;
    }

    // Whatever else is on a straight side of a rim must be flat in the plane of that end.
    let mut checked = HashSet::new();
    for &(at, ..) in &order {
        let facet = facets.get(at)?;
        for ((end, chord), center) in facet.chords.iter().enumerate().zip(centers) {
            let users = uses.get(&chord.edge)?;
            if users.len() > 2 || (closed && users.len() != 2) {
                return None;
            }
            for &other in users.iter().filter(|&&user| user != facet.face) {
                if !checked.insert((other, end)) {
                    continue;
                }
                let face = all.get(other)?;
                if !spend(work, face.edges.len()) {
                    return None;
                }
                let off = |&point: &Point| dot(minus(point, center), axis).abs() > OFF_END;
                if face.loops().flatten().any(off) {
                    return None;
                }
            }
        }
    }

    // Counterclockwise about the axis, so it is turned around when the facets go the other way.
    if way < 0.0 {
        axis = axis.map(|value| -value);
        centers.reverse();
        rims.reverse();
    }
    let ([center, _], [rim, _]) = (centers, &rims);
    let start = unit(flat(minus(*rim.first()?, center), axis));
    let faces = order
        .iter()
        .map(|&(at, ..)| facets.get(at).map(|facet| facet.face))
        .collect::<Option<Vec<_>>>()?;
    Some(Cylinder {
        radius,
        axis,
        centers,
        start,
        sweep: if full { TAU } else { covered },
        outward: side > 0.0,
        faces,
        rims,
    })
}

fn spend(work: &mut usize, steps: usize) -> bool {
    *work = work.saturating_add(steps);
    *work <= MOST_WORK
}

/// The angle from `u` to `v`, counterclockwise about `axis`.
fn turn(u: Point, v: Point, axis: Point) -> f64 {
    dot(cross(u, v), axis).atan2(dot(u, v))
}

/// The part of `v` across the unit vector `axis`.
fn flat(v: Point, axis: Point) -> Point {
    let along = dot(v, axis);
    minus(v, axis.map(|value| value * along))
}

fn plus([a, b, c]: Point, [x, y, z]: Point) -> Point {
    [a + x, b + y, c + z]
}

fn unit(v: Point) -> Point {
    let size = length(v);
    v.map(|value| value / size)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use openskp::{CoEdge, SkpModel};

    use super::*;
    use crate::{Body, Document, Instance, Limits, Options};

    /// A definition built corner by corner, in millimeters. Edges between the same two corners
    /// are shared, as in a SketchUp file.
    #[derive(Default)]
    struct Shape {
        definition: Definition,
        edges: HashMap<(usize, usize), EntityId>,
        corners: usize,
    }

    impl Shape {
        fn corner(&mut self, point: Point) -> usize {
            let id = self.corners as EntityId + 1;
            let [x, y, z] = point.map(|value| value / MM_PER_INCH);
            let vertex = openskp::Vertex { id, x, y, z };
            self.definition.vertices.insert(id, vertex);
            self.corners += 1;
            self.corners - 1
        }

        fn edge(&mut self, a: usize, b: usize) -> &mut openskp::Edge {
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

        fn face(&mut self, loops: &[Vec<usize>]) {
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
        fn sides(&mut self, low: &[usize], high: &[usize]) {
            for (i, &corner) in low.iter().enumerate() {
                let j = (i + 1) % low.len();
                self.face(&[vec![corner, low[j], high[j], high[i]]]);
            }
        }

        fn soften(&mut self, low: &[usize], high: &[usize]) {
            for (&a, &b) in low.iter().zip(high) {
                self.edge(a, b).soft = true;
            }
        }

        /// Makes the edges along `path` an arc about `center`, from `from` radians.
        fn arc(&mut self, path: &[usize], center: Point, radius: f64, from: f64, sweep: f64) {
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
        fn ring(&mut self, center: Point, radius: f64, n: usize, phase: f64) -> Vec<usize> {
            (0..n)
                .map(|i| {
                    let (sin, cos) = (TAU * (i as f64 + phase) / n as f64).sin_cos();
                    let [x, y, z] = center;
                    self.corner([x + radius * cos, y + radius * sin, z])
                })
                .collect()
        }

        /// Marks a ring as a full circle.
        fn circle(&mut self, ring: &[usize], center: Point, radius: f64) {
            let mut path = ring.to_vec();
            path.push(ring[0]);
            self.arc(&path, center, radius, 0.0, TAU);
        }

        fn read(self, cylinders: bool) -> Document {
            let mut model = SkpModel::default();
            *model.root_mut() = self.definition;
            let options = Options { cylinders };
            crate::map::document(&model, &Limits::default(), &options).unwrap()
        }

        fn body(self) -> Body {
            self.read(true).parts.remove(0).bodies.remove(0)
        }
    }

    /// A closed round bar standing on the origin, with its two rings.
    fn bar(n: usize, soft: bool, top: f64) -> (Shape, Vec<usize>, Vec<usize>) {
        let mut shape = Shape::default();
        let low = shape.ring([0.0; 3], 10.0, n, 0.0);
        let high = shape.ring([0.0, 0.0, 20.0], top, n, 0.0);
        shape.face(&[low.iter().rev().copied().collect()]);
        shape.face(&[high.clone()]);
        shape.sides(&low, &high);
        if soft {
            shape.soften(&low, &high);
        }
        shape.circle(&low, [0.0; 3], 10.0);
        shape.circle(&high, [0.0, 0.0, 20.0], top);
        (shape, low, high)
    }

    /// A 40 x 30 x 10 mm box with a round hole of radius 5 about `at`.
    fn holed(at: [f64; 2], phase: f64) -> Shape {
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

    fn close(a: f64, b: f64) -> bool {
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
        shape.face(&[high.clone()]);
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
}
