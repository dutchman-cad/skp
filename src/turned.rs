//! Parts of balls and rings made by turning an arc about an axis: grids of soft or smooth facets
//! whose rims are the file's own arcs on one axis, one step along the profile apart. The profile is
//! an arc of the file too, or else every corner is on one circle. Its center may be beyond the axis,
//! as on a barrel. Nothing is fitted by trying, and the faces stay as they are.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::TAU;

use openskp::{Definition, EntityId};

use crate::cones::{self, Cone};
use crate::cylinders::{
    self, circle, covers, fits_beside, flat, pick, plus, spend, turn, unit, walk, Circle, Cylinder,
    Facet, Strip, ANGLE, AT_END, LEAST_TURN, MOST_TURN, NEAR, OFF_END,
};
use crate::map::{area_vector, cross, dot, length, minus, Bounded, Side};
use crate::Point;

/// Part of a sphere or a torus, or a whole one, in the coordinates of its part, in millimeters.
///
/// It is what an arc sweeps when it is turned about an axis: a ball, a dome, an O-ring, a barrel, or
/// the rounded rim of a turned part. The file states an arc or a circle about the axis for every
/// rim. It may state the profile, the arc across the rims, or not: see
/// [`Turned::profile_from_file`].
///
/// The faces it stands for stay in the body as they are, so it can be ignored. Surfaces with the
/// same [`Turned::set`] share a rim that no flat face lies along, so they are used together, or none
/// of them is. Each set can be used or left on its own, whatever is done with other sets, with
/// [`Body::cylinders`](crate::Body::cylinders), and with [`Body::cones`](crate::Body::cones).
///
/// To use a set, put each true surface in place of its faces, those in [`Turned::beside`] and
/// [`Turned::beside_cones`] included. Then change the straight sides in every other face of the body
/// that a surface of the set ends on:
///
/// - Between neighboring points of the first or the last of [`Turned::rims`], or of a rim of a
///   cylinder or a cone beside it, comes the arc about the axis.
/// - Where the sweep is not a full turn, between the first points of two neighboring rims, and
///   between the last points, comes the arc of the profile.
///
/// A hard line along a rim parts one ball into two surfaces of one set.
///
/// A cone is in a set only where it goes on from the ball or ring without a crease, or where the rim
/// between them is a hard edge. A soft crease says that one surface goes on over it, which these two
/// are not, and then all of them stay faceted. So do two cones, or a cone and a cylinder, with a soft
/// rim between them.
///
/// All of these faces lie in the plane of the arc they get, so they stay flat, and a closed body
/// stays watertight.
///
/// The corners lie on the true surface. The facets are off it by at most 3.4% of
/// [`Turned::profile_radius`] and 3.4% of the distance from the axis together, and a quarter of that
/// at SketchUp's usual 24 sides to a circle. See [`Turned::volume_change`] for the difference in
/// volume.
///
/// A placement scaled unevenly makes it neither a sphere nor a torus.
/// [`Document::with_rigid_placements`](crate::Document::with_rigid_placements) leaves out the sets
/// that stop being so. A mirrored placement turns both sweeps the other way.
#[derive(Debug, Clone, PartialEq)]
pub struct Turned {
    /// The center of the sphere, or of the whole torus.
    pub center: Point,
    /// Unit vector along the axis.
    pub axis: Point,
    /// How far the center of the profile is from the axis: 0 for a sphere, and the major radius of a
    /// torus. It can be less than [`Turned::profile_radius`]. The torus would then cross itself at
    /// the axis, but this part of it does not reach there.
    ///
    /// Below 0, the center is that far beyond the axis, seen from the surface, as on a barrel or a
    /// lemon. This is the inner part of a torus that crosses itself. It may end on the axis, in a
    /// point like the tip of a cone. A kernel that takes no such torus can turn the arc of the
    /// profile about the axis instead.
    pub ring_radius: f64,
    /// The radius of the profile: that of the sphere, or the minor radius of the torus.
    pub profile_radius: f64,
    /// Unit vector from the axis toward the first point of each rim.
    pub start: Point,
    /// The angle covered around the axis, in radians, counterclockwise about [`Turned::axis`] from
    /// [`Turned::start`]. A full turn has 2 pi.
    pub sweep: f64,
    /// Where the first rim is on the profile: the angle at the center of the profile, in radians,
    /// from the direction away from the axis toward [`Turned::axis`]. On a ball it is the latitude.
    pub profile_start: f64,
    /// The angle covered along the profile, in radians, from the first rim to the last. A whole ball
    /// has pi, and a whole torus 2 pi.
    pub profile_sweep: f64,
    /// The faces look away from the center of the profile, as on a ball. A hollow shaped as a ball
    /// has them look toward it, and so has a rounded inside corner.
    pub outward: bool,
    /// The file states the profile as well: every line across the rims is on an arc of the file with
    /// this center, radius, and angle.
    ///
    /// When it is false, the file states the arcs along the rims only. The profile is then worked
    /// out from the exact corners, and not stated in the file: the corners of at least four rims,
    /// poles not counted, are all on one circle, to a millionth of its radius. On a barrel that is a
    /// millionth of its widest rim, if that is less, and the rims are evenly spaced along the circle.
    /// It could still have been drawn as a line with corners there. Leave out sets with such a
    /// surface to use only what the file states.
    pub profile_from_file: bool,
    /// The flat faces on this surface, as positions in [`Body::all_faces`](crate::Body::all_faces):
    /// from the first rim to the last, and along the sweep between two rims. Two triangles that make
    /// up one facet come one after the other.
    pub faces: Vec<usize>,
    /// The corners on each rim, from one end of the profile to the other, exactly as the faces have
    /// them. Along a rim they go counterclockwise about the axis, and points with the same number
    /// are in one plane with it. A pole, where the profile meets the axis, is a rim of one point. On
    /// a full turn the last point of a rim joins the first, and on a whole torus the last rim joins
    /// the first.
    pub rims: Vec<Vec<Point>>,
    /// Which surfaces of the body have to be used together: those with the same number here.
    pub set: usize,
    /// Cylinders that belong to the set, each with one surface of it only. They are not in
    /// [`Body::cylinders`](crate::Body::cylinders), as they can't be used without the set.
    pub beside: Vec<Cylinder>,
    /// Cones that belong to the set, likewise. They are not in [`Body::cones`](crate::Body::cones).
    pub beside_cones: Vec<Cone>,
}

impl Turned {
    /// How much the volume of a closed body grows, in cubic millimeters, when this surface takes the
    /// place of its faces. It is negative for a hollow. The rest of the set is not in it: add that of
    /// every other surface with the same [`Turned::set`], and of the cylinders and cones beside them.
    pub fn volume_change(&self) -> f64 {
        // Cut across the axis, a facet is a straight line between two points at one distance r from
        // the axis, as its corners are at the same two angles on both rims. So for a facet that turns
        // by t, the area between the axis and the facet is r^2 sin(t) / 2, and that up to the true
        // surface is s^2 t / 2, with s its own distance from the axis at that height. What is left
        // is to add these up along the axis. A part of the profile that goes down counts below zero,
        // as the inner side of a ring does.
        let (ring, radius) = (self.ring_radius, self.profile_radius);
        // The integral of s^2 along the axis: s is ring + radius cos(a), and the height changes by
        // radius cos(a) for each radian of the angle a on the profile.
        let up_to = |a: f64| {
            let (sin, cos) = a.sin_cos();
            let ball = radius * radius * (sin - sin * sin * sin / 3.0);
            radius * (ring * ring * sin + ring * radius * (a + sin * cos) + ball)
        };
        let round = up_to(self.profile_start + self.profile_sweep) - up_to(self.profile_start);
        // Between two rims, r changes evenly with the height.
        let straight: f64 = self
            .profile_steps()
            .iter()
            .map(|&([x, low], [y, high])| {
                let (a, b) = (x + ring, y + ring);
                (high - low) * (a * a + a * b + b * b) / 3.0
            })
            .sum();
        let turns = self.turns().into_iter();
        let slivers = turns.map(|t| (t * round - t.sin() * straight) / 2.0);
        let sign = if self.outward { 1.0 } else { -1.0 };
        sign * slivers.sum::<f64>()
    }

    /// By how much each facet turns about the axis. That is the same on every rim but at a pole,
    /// which has none.
    fn turns(&self) -> Vec<f64> {
        let radial = |&point: &Point| flat(minus(point, self.center), self.axis);
        let Some(rim) = self.rims.iter().find(|rim| rim.len() > 1) else {
            return Vec::new();
        };
        let next = rim.iter().cycle().skip(1);
        let full = self.sweep >= TAU - ANGLE;
        let steps = rim.iter().zip(next).take(rim.len() - usize::from(!full));
        steps
            .map(|(a, b)| turn(radial(a), radial(b), self.axis).abs())
            .collect()
    }

    /// Where each rim and the next one are on the profile, as [`Turned::across`] has it.
    fn profile_steps(&self) -> Vec<([f64; 2], [f64; 2])> {
        let firsts = self.rims.iter().filter_map(|rim| rim.first());
        let firsts: Vec<[f64; 2]> = firsts.map(|&point| self.across(point)).collect();
        let next = firsts.iter().copied().cycle().skip(1);
        let whole = self.profile_sweep >= TAU - ANGLE;
        let count = firsts.len().saturating_sub(usize::from(!whole));
        firsts.iter().copied().zip(next).take(count).collect()
    }

    /// All corners on the rims, those of the cylinders and cones beside it included.
    pub(crate) fn points(&self) -> impl Iterator<Item = &Point> {
        let beside = self.beside.iter().flat_map(|cylinder| &cylinder.rims);
        let cones = self.beside_cones.iter().flat_map(|cone| &cone.rims);
        self.rims.iter().chain(beside).chain(cones).flatten()
    }

    /// The same surface moved by the linear map `apply`, which must not mirror, or nothing when that
    /// does not scale evenly.
    pub(crate) fn transformed(&self, apply: impl Fn(Point) -> Point) -> Option<Turned> {
        let [axis, x, y] = [self.axis, self.start, cross(self.axis, self.start)].map(&apply);
        let size = length(axis);
        let most = size * NEAR;
        let even = [x, y].iter().all(|&v| (length(v) - size).abs() <= most)
            && [(axis, x), (axis, y), (x, y)]
                .iter()
                .all(|&(a, b)| dot(a, b).abs() <= most * size);
        if !even || size <= 0.0 || !size.is_finite() {
            return None;
        }
        let beside = self.beside.iter().map(|c| c.transformed(&apply));
        let cones = self.beside_cones.iter().map(|c| c.transformed(&apply));
        let rims = self.rims.iter();
        Some(Turned {
            center: apply(self.center),
            axis: axis.map(|value| value / size),
            ring_radius: self.ring_radius * size,
            profile_radius: self.profile_radius * size,
            start: unit(x),
            faces: self.faces.clone(),
            rims: rims
                .map(|rim| rim.iter().map(|&point| apply(point)).collect())
                .collect(),
            beside: beside.collect::<Option<_>>()?,
            beside_cones: cones.collect::<Option<_>>()?,
            ..*self
        })
    }

    /// The same surface with its faces at the places that `place` gives, or nothing when one of them
    /// has none.
    pub(crate) fn moved(&self, place: impl Fn(usize) -> Option<usize>) -> Option<Turned> {
        let moved = |faces: &[usize]| -> Option<Vec<usize>> {
            faces.iter().map(|&face| place(face)).collect()
        };
        let beside = self.beside.iter().map(|cylinder| {
            Some(Cylinder {
                faces: moved(&cylinder.faces)?,
                ..cylinder.clone()
            })
        });
        let cones = self.beside_cones.iter().map(|cone| {
            Some(Cone {
                faces: moved(&cone.faces)?,
                ..cone.clone()
            })
        });
        Some(Turned {
            faces: moved(&self.faces)?,
            beside: beside.collect::<Option<_>>()?,
            beside_cones: cones.collect::<Option<_>>()?,
            ..self.clone()
        })
    }

    /// Has the faces look the other way.
    pub(crate) fn turn_over(&mut self) {
        self.outward = !self.outward;
        for cylinder in &mut self.beside {
            cylinder.outward = !cylinder.outward;
        }
        for cone in &mut self.beside_cones {
            cone.outward = !cone.outward;
        }
    }

    /// About how much memory a copy takes.
    pub(crate) fn bytes(&self) -> usize {
        let rims = self.rims.iter();
        let rims = rims.map(|rim| size_of::<Vec<Point>>() + size_of_val(rim.as_slice()));
        size_of::<Turned>()
            + size_of_val(self.faces.as_slice())
            + rims.sum::<usize>()
            + self.beside.iter().map(Cylinder::bytes).sum::<usize>()
            + self.beside_cones.iter().map(Cone::bytes).sum::<usize>()
    }

    /// Where a point is from the center of the profile, in the plane through it and the axis: away
    /// from the axis, and along it.
    fn across(&self, point: Point) -> [f64; 2] {
        let from = minus(point, self.center);
        let out = length(flat(from, self.axis)) - self.ring_radius;
        [out, dot(from, self.axis)]
    }

    /// How far a facet is from the true surface at most.
    fn gap(&self) -> f64 {
        let firsts = self.rims.iter().filter_map(|rim| rim.first());
        let widest = firsts
            .map(|&point| length(flat(minus(point, self.center), self.axis)))
            .fold(0.0, f64::max);
        let around = self.turns().into_iter().fold(0.0, f64::max);
        let steps = self.profile_steps().into_iter();
        let along = steps.map(|(a, b)| angle(a, b).abs()).fold(0.0, f64::max);
        let off = |radius: f64, step: f64| radius * (1.0 - (step / 2.0).cos());
        off(widest, around) + off(self.profile_radius, along)
    }

    /// No more than the distance from `point` to anything within `gap` of this surface, between its
    /// first and last rim and taken all the way around. A little less than that is taken at the two
    /// rims, where other faces touch it.
    fn away(&self, point: Point, gap: f64) -> f64 {
        let [x, y] = self.across(point);
        let (low, high) = (
            (self.profile_radius - gap).max(0.0),
            self.profile_radius + gap,
        );
        let from = self.profile_start + AT_END;
        let sweep = self.profile_sweep - 2.0 * AT_END;
        let whole = self.profile_sweep >= TAU - ANGLE;
        if whole || (y.atan2(x) - from).rem_euclid(TAU) <= sweep {
            let distance = x.hypot(y);
            return (low - distance).max(distance - high).max(0.0);
        }
        // Past the ends, the nearest place is on the line across one of them.
        let past = |at: f64| {
            let (sin, cos) = at.sin_cos();
            let along = (x * cos + y * sin).clamp(low, high);
            (x - along * cos).hypot(y - along * sin)
        };
        past(from).min(past(from + sweep))
    }

    /// Whether the line from `p` to `q` is on the axis, and passes no pole. It may end at one, as
    /// where a slice is cut out of a ball. The facets and the true surface are on the axis at their
    /// poles only.
    fn inside_on_axis(&self, p: Point, q: Point) -> bool {
        let near = self.profile_radius * NEAR;
        let along = |point: Point| dot(minus(point, self.center), self.axis);
        let off = |point: Point| length(flat(minus(point, self.center), self.axis)) > near;
        if off(p) || off(q) {
            return false;
        }
        let (low, high) = (along(p).min(along(q)), along(p).max(along(q)));
        let mut poles = self.rims.iter().filter(|rim| rim.len() == 1).flatten();
        poles.all(|&pole| along(pole) <= low + near || along(pole) >= high - near)
    }

    /// Whether the line from `p` to `q` surely stays out of the space within `gap` of this surface,
    /// where the facets and the true surface are.
    fn clear_of(&self, (p, q): (Point, Point), gap: f64, work: &mut usize) -> bool {
        if self.inside_on_axis(p, q) {
            return true;
        }
        let least = self.profile_radius * NEAR;
        let mut pieces = vec![(p, q)];
        while let Some((p, q)) = pieces.pop() {
            if !spend(work, 1) {
                return false;
            }
            let half = |v: Point| v.map(|value| value / 2.0);
            let middle = plus(half(p), half(q));
            let reach = length(half(minus(q, p)));
            if self.away(middle, gap) > reach {
                continue;
            }
            if reach < least {
                return false;
            }
            pieces.extend([(p, middle), (middle, q)]);
        }
        true
    }

    /// Whether this surface and another one are surely apart, each with all that is within its own
    /// part of `gaps`.
    fn apart(&self, other: Round, gaps: [f64; 2], work: &mut usize) -> bool {
        let [own, gap] = gaps;
        let least = ((own + gap) / 4.0).max(self.profile_radius.min(other.radius()) * 1e-4);
        let mut pieces = vec![([0.0; 2], other.extent())];
        while let Some(([u, v], [du, dv])) = pieces.pop() {
            if !spend(work, 1) {
                return false;
            }
            let [a, b] = other.reach([du / 2.0, dv / 2.0]);
            let middle = other.at([u + du / 2.0, v + dv / 2.0]);
            if self.away(middle, own) > a + b + gap {
                continue;
            }
            if a + b < least {
                return false;
            }
            let halves = if a > b {
                [
                    ([u, v], [du / 2.0, dv]),
                    ([u + du / 2.0, v], [du / 2.0, dv]),
                ]
            } else {
                [
                    ([u, v], [du, dv / 2.0]),
                    ([u, v + dv / 2.0], [du, dv / 2.0]),
                ]
            };
            pieces.extend(halves);
        }
        true
    }

    /// The low and high corners of a box around the whole sphere or torus, and its facets.
    fn bounds(&self) -> (Point, Point) {
        let gap = self.gap();
        let reach = self.axis.map(|along| {
            let across = (1.0 - along * along).max(0.0).sqrt();
            self.ring_radius * across + self.profile_radius * (1.0 + NEAR) + gap
        });
        (minus(self.center, reach), plus(self.center, reach))
    }
}

/// Changes each surface, and leaves out every set in which one can't be changed.
pub(crate) fn whole_sets(
    all: &[Turned],
    change: impl Fn(&Turned) -> Option<Turned>,
) -> Vec<Turned> {
    let changed: Vec<_> = all.iter().map(change).collect();
    let lost = all.iter().zip(&changed).filter(|(_, now)| now.is_none());
    let lost: HashSet<usize> = lost.map(|(was, _)| was.set).collect();
    let kept = changed.into_iter().flatten();
    kept.filter(|turned| !lost.contains(&turned.set)).collect()
}

/// A true surface, by two parameters that start at zero.
#[derive(Clone, Copy)]
enum Round<'a> {
    Turned(&'a Turned),
    Cylinder(&'a Cylinder),
    Cone(&'a Cone),
}

impl Round<'_> {
    /// How far the parameters go.
    fn extent(self) -> [f64; 2] {
        match self {
            Round::Turned(turned) => [turned.sweep, turned.profile_sweep],
            Round::Cylinder(cylinder) => [cylinder.sweep, cylinder.height()],
            Round::Cone(cone) => [cone.sweep, cone.height()],
        }
    }

    fn at(self, [u, v]: [f64; 2]) -> Point {
        let (axis, start) = match self {
            Round::Turned(turned) => (turned.axis, turned.start),
            Round::Cylinder(cylinder) => (cylinder.axis, cylinder.start),
            Round::Cone(cone) => (cone.axis, cone.start),
        };
        let (base, out, up) = match self {
            Round::Turned(turned) => {
                let (sin, cos) = (turned.profile_start + v).sin_cos();
                let radius = turned.profile_radius;
                let out = turned.ring_radius + radius * cos;
                (turned.center, out, radius * sin)
            }
            Round::Cylinder(cylinder) => {
                let [base, _] = cylinder.centers;
                (base, cylinder.radius, v)
            }
            Round::Cone(cone) => {
                let ([base, _], [from, to]) = (cone.centers, cone.radii);
                (base, from + (to - from) * v / cone.height(), v)
            }
        };
        let (sin, cos) = u.sin_cos();
        let side = cross(axis, start);
        let toward = plus(start.map(|x| x * cos), side.map(|y| y * sin));
        let across = plus(base, toward.map(|value| value * out));
        plus(across, axis.map(|value| value * up))
    }

    /// The most that a change of each parameter moves a point.
    fn reach(self, [u, v]: [f64; 2]) -> [f64; 2] {
        match self {
            Round::Turned(turned) => {
                let widest = turned.ring_radius + turned.profile_radius;
                [widest * u, turned.profile_radius * v]
            }
            Round::Cylinder(cylinder) => [cylinder.radius * u, v],
            Round::Cone(cone) => {
                let [from, to] = cone.radii;
                [
                    cone.widest().1 * u,
                    v * (1.0_f64).hypot((to - from) / cone.height()),
                ]
            }
        }
    }

    fn radius(self) -> f64 {
        match self {
            Round::Turned(turned) => turned.profile_radius,
            Round::Cylinder(cylinder) => cylinder.radius,
            Round::Cone(cone) => cone.widest().1,
        }
    }

    fn gap(self) -> f64 {
        match self {
            Round::Turned(turned) => turned.gap(),
            Round::Cylinder(cylinder) => cylinder.gap(),
            Round::Cone(cone) => cone.gap(),
        }
    }

    fn bounds(self) -> (Point, Point) {
        match self {
            Round::Turned(turned) => turned.bounds(),
            Round::Cylinder(cylinder) => cylinder.bounds(),
            Round::Cone(cone) => cone.bounds(),
        }
    }
}

/// The angle from one place in the plane of the profile to another, about the origin.
fn angle([a, b]: [f64; 2], [x, y]: [f64; 2]) -> f64 {
    (a * y - b * x).atan2(a * x + b * y)
}

/// What a strip of facets ends on: an arc of the file, or a corner on the axis.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum End {
    Arc(EntityId),
    Pole(EntityId),
}

/// One facet of a grid: a face with four sides, two triangles that share a diagonal, or a triangle
/// at a pole.
#[derive(Clone, Copy)]
struct Cell {
    face: usize,
    other: Option<usize>,
    ends: [End; 2],
    /// Its sides along the two ends. There is none at a pole.
    chords: [Option<Side>; 2],
    /// Its sides from one end to the other.
    generators: [EntityId; 2],
    /// For each end, the corners where the two generators meet it.
    corners: [[Point; 2]; 2],
}

impl Cell {
    /// With its ends the other way around.
    fn turned_over(mut self) -> Cell {
        self.ends.reverse();
        self.chords.reverse();
        self.corners.reverse();
        self
    }

    /// With its generators the other way around.
    fn backward(mut self) -> Cell {
        self.generators.reverse();
        self.corners.iter_mut().for_each(|pair| pair.reverse());
        self
    }

    /// The edge along one of its ends.
    fn chord(&self, end: usize) -> Option<EntityId> {
        self.chords.get(end)?.map(|side| side.edge)
    }

    /// Its faces, the same one twice when there is only one.
    fn both(&self) -> [usize; 2] {
        [self.face, self.other.unwrap_or(self.face)]
    }

    fn faces(&self) -> impl Iterator<Item = usize> {
        std::iter::once(self.face).chain(self.other)
    }
}

/// A triangle that may be half of a facet.
struct Half {
    face: usize,
    /// Its side on an arc, and the number and circle of that arc.
    side: Side,
    ring: (EntityId, Circle),
    generator: EntityId,
    diagonal: Side,
    /// The diagonal comes after the side on the arc, not before it.
    after: bool,
}

/// The faces of a body, with what the file says of their edges.
struct Faces<'a> {
    definition: &'a Definition,
    all: Vec<&'a Bounded>,
    uses: HashMap<EntityId, Vec<usize>>,
    /// The arcs that edges are on, with nothing for one that is not round.
    circles: HashMap<EntityId, Option<Circle>>,
    closed: bool,
}

impl<'a> Faces<'a> {
    /// Nothing when no edge is on a round arc.
    fn new(definition: &'a Definition, all: Vec<&'a Bounded>, closed: bool) -> Option<Self> {
        let mut circles = HashMap::new();
        for side in all.iter().flat_map(|face| &face.edges) {
            let edge = definition.edges.get(&side.edge);
            let Some(id) = edge.and_then(|edge| edge.curve_id) else {
                continue;
            };
            if let Some(arc) = definition.arcs.get(&id) {
                circles.entry(id).or_insert_with(|| circle(arc));
            }
        }
        if circles.values().all(Option::is_none) {
            return None;
        }
        let mut uses: HashMap<EntityId, Vec<usize>> = HashMap::new();
        for (index, face) in all.iter().enumerate() {
            for side in &face.edges {
                uses.entry(side.edge).or_default().push(index);
            }
        }
        Some(Faces {
            definition,
            all,
            uses,
            circles,
            closed,
        })
    }

    /// The number of the arc an edge is on, with its circle, or nothing for one that is not round.
    fn arc(&self, edge: EntityId) -> Option<(EntityId, Option<Circle>)> {
        let id = self.definition.edges.get(&edge)?.curve_id?;
        Some((id, *self.circles.get(&id)?))
    }

    fn ring(&self, side: Side) -> Option<(EntityId, Circle)> {
        let (id, circle) = self.arc(side.edge)?;
        Some((id, circle?))
    }

    fn at(&self, end: End) -> Option<Circle> {
        match end {
            End::Arc(id) => *self.circles.get(&id)?,
            End::Pole(_) => None,
        }
    }

    fn soft(&self, edge: EntityId) -> bool {
        let edge = self.definition.edges.get(&edge);
        edge.is_some_and(|edge| edge.soft || edge.smooth)
    }

    /// The facets that may be part of a grid, each face in one at most.
    fn cells(&self) -> Vec<Cell> {
        let mut out = Vec::new();
        let mut halves: BTreeMap<EntityId, Vec<Half>> = BTreeMap::new();
        for (index, face) in self.all.iter().enumerate() {
            if !face.face.holes.is_empty() {
                continue;
            }
            match *face.edges.as_slice() {
                [a, b, c, d] => {
                    let cell = self.four_sided(index, [a, b, c, d]);
                    out.extend(cell.or_else(|| self.four_sided(index, [b, c, d, a])));
                }
                [a, b, c] => {
                    let ways = [[a, b, c], [b, c, a], [c, a, b]];
                    if let Some(cell) = ways.iter().find_map(|&way| self.at_pole(index, way)) {
                        out.push(cell);
                        continue;
                    }
                    for half in ways.iter().filter_map(|&way| self.half(index, way)) {
                        halves.entry(half.diagonal.edge).or_default().push(half);
                    }
                }
                _ => {}
            }
        }
        let mut taken = HashSet::new();
        for (diagonal, halves) in &halves {
            // With two faces on the diagonal, there are few halves here.
            let two = self.uses.get(diagonal).is_some_and(|on| on.len() == 2);
            if !two || !self.soft(*diagonal) {
                continue;
            }
            let pairs = halves.iter().enumerate();
            let mut pairs =
                pairs.flat_map(|(at, one)| halves.iter().skip(at + 1).map(move |two| (one, two)));
            if let Some(cell) = pairs.find_map(|(one, two)| together(one, two)) {
                if cell.faces().all(|face| !taken.contains(&face)) {
                    taken.extend(cell.faces());
                    out.push(cell);
                }
            }
        }
        out
    }

    /// The facet with `one` and `two` on arcs, when these have one axis.
    fn four_sided(&self, face: usize, [one, g, two, h]: [Side; 4]) -> Option<Cell> {
        let ((first, a), (second, b)) = (self.ring(one)?, self.ring(two)?);
        (first != second && coaxial(&a, &b)).then_some(Cell {
            face,
            other: None,
            ends: [End::Arc(first), End::Arc(second)],
            chords: [Some(one), Some(two)],
            generators: [h.edge, g.edge],
            corners: [[one.from.1, one.to.1], [two.to.1, two.from.1]],
        })
    }

    /// The triangle with `side` on an arc, when its other corner is on the axis of that arc.
    fn at_pole(&self, face: usize, [side, g, h]: [Side; 3]) -> Option<Cell> {
        let (ring, circle) = self.ring(side)?;
        let (id, pole) = g.to;
        let radial = flat(minus(pole, circle.center), circle.normal);
        (length(radial) <= circle.radius * NEAR).then_some(Cell {
            face,
            other: None,
            ends: [End::Arc(ring), End::Pole(id)],
            chords: [Some(side), None],
            generators: [h.edge, g.edge],
            corners: [[side.from.1, side.to.1], [pole; 2]],
        })
    }

    /// The triangle with `side` on an arc, when exactly one of its other sides is in a plane with
    /// the axis of that arc. The third one is the diagonal.
    fn half(&self, face: usize, [side, g, h]: [Side; 3]) -> Option<Half> {
        let ring = self.ring(side)?;
        let (_, circle) = &ring;
        let level = |side: Side| {
            let ends = [side.from.1, side.to.1];
            let [u, v] = ends.map(|point| flat(minus(point, circle.center), circle.normal));
            turn(u, v, circle.normal).abs() <= AT_END
        };
        let (generator, diagonal, after) = match (level(g), level(h)) {
            (true, false) => (g.edge, h, false),
            (false, true) => (h.edge, g, true),
            _ => return None,
        };
        Some(Half {
            face,
            side,
            ring,
            generator,
            diagonal,
            after,
        })
    }

    /// The facets between two ends as one strip, when every one of them agrees.
    fn band(&self, cells: &[Cell]) -> Option<Band> {
        let &Cell { ends, corners, .. } = cells.first()?;
        let [low, high] = ends;
        let ring = self.at(low).or_else(|| self.at(high))?;
        let axis = ring.normal;
        let [[bottom, _], [top, _]] = corners;
        if dot(minus(top, bottom), axis).abs() <= OFF_END {
            // Flat, so it is no part of a round surface, and may be beside one.
            return None;
        }
        let generators: Vec<_> = cells.iter().map(|cell| cell.generators).collect();
        let (order, full) = walk(&generators, &self.uses)?;
        let ordered = order.iter().map(|&(at, entry, _)| {
            let cell = *cells.get(at)?;
            let [first, _] = cell.generators;
            Some(if first == entry {
                cell
            } else {
                cell.backward()
            })
        });
        let mut cells = ordered.collect::<Option<Vec<_>>>()?;
        // The two at the ends of a partial strip may be hard, as where a ball is cut.
        let mut inner = cells.iter().skip(usize::from(!full));
        if !inner.all(|cell| {
            let [entry, _] = cell.generators;
            self.soft(entry)
        }) {
            return None;
        }

        let radial = |point: Point| flat(minus(point, ring.center), axis);
        let on = |end: End, point: Point| match self.at(end) {
            Some(circle) => {
                let from = minus(point, circle.center);
                let tolerance = circle.radius * NEAR;
                dot(from, circle.normal).abs() <= tolerance
                    && (length(flat(from, circle.normal)) - circle.radius).abs() <= tolerance
            }
            None => length(radial(point)) <= ring.radius * NEAR,
        };
        let (mut covered, mut way) = (0.0, 0.0);
        for cell in &cells {
            let mut sides = cell.ends.into_iter().zip(cell.corners);
            if !sides.all(|(end, [a, b])| on(end, a) && on(end, b)) {
                return None;
            }
            let [[a, b], [c, d]] = cell.corners.map(|pair| pair.map(radial));
            let turn = if matches!(low, End::Pole(_)) {
                turn(c, d, axis)
            } else {
                turn(a, b, axis)
            };
            let pole = matches!(low, End::Pole(_)) || matches!(high, End::Pole(_));
            // Each generator is in a plane with the axis.
            let slanted = !pole && !(in_line(a, c) && in_line(b, d));
            let odd = !(LEAST_TURN..=MOST_TURN + ANGLE).contains(&turn.abs()) || turn * way < 0.0;
            if odd || slanted {
                return None;
            }
            way = turn;
            covered += turn.abs();
        }
        let turns = if full {
            (covered - TAU).abs() <= ANGLE
        } else {
            covered < TAU - ANGLE
        };
        let stated = |end: End| match end {
            End::Arc(id) => {
                let arc = self.definition.arcs.get(&id);
                arc.is_some_and(|arc| covers(arc, covered, full))
            }
            End::Pole(_) => true,
        };
        if !turns || !stated(low) || !stated(high) {
            return None;
        }
        if way < 0.0 {
            reverse(&mut cells);
        }
        Some(Band {
            cells,
            full,
            covered,
            axis,
            base: ring.center,
        })
    }
}

/// Whether two vectors across the axis point the same way, as well as corners are known.
fn in_line(u: Point, v: Point) -> bool {
    let (r, s) = (length(u), length(v));
    let scaled = u.map(|value| value * (s / r));
    length(minus(scaled, v)) <= r.max(s) * NEAR
}

/// Whether two circles have one axis.
fn coaxial(one: &Circle, two: &Circle) -> bool {
    let off = flat(minus(two.center, one.center), one.normal);
    length(cross(one.normal, two.normal)) <= ANGLE
        && length(off) <= one.radius.max(two.radius) * NEAR
}

/// The facet two triangles make, when their other sides fit.
fn together(one: &Half, two: &Half) -> Option<Cell> {
    let ((first, a), (second, b)) = (&one.ring, &two.ring);
    let fit = one.face != two.face
        && one.after == two.after
        && one.diagonal.forward != two.diagonal.forward
        && first != second
        && coaxial(a, b);
    // The generator at the start of the side of the first triangle comes first.
    let generators = if one.after {
        [one.generator, two.generator]
    } else {
        [two.generator, one.generator]
    };
    let (low, high) = (one.side, two.side);
    fit.then_some(Cell {
        face: one.face,
        other: Some(two.face),
        ends: [End::Arc(*first), End::Arc(*second)],
        chords: [Some(low), Some(high)],
        generators,
        corners: [[low.from.1, low.to.1], [high.to.1, high.from.1]],
    })
}

/// Has a strip go the other way around the axis.
fn reverse(cells: &mut [Cell]) {
    cells.reverse();
    for cell in cells {
        *cell = cell.backward();
    }
}

/// A strip of facets between two rims, or a rim and a pole.
struct Band {
    /// In order, counterclockwise about `axis`.
    cells: Vec<Cell>,
    full: bool,
    covered: f64,
    axis: Point,
    /// A point on the axis.
    base: Point,
}

/// An end of a strip: the place of the strip, and 0 or 1.
type Joint = (usize, usize);

/// Which ends of strips are on one rim, with nothing else on it.
fn links(faces: &Faces, bands: &[Band]) -> HashMap<Joint, Joint> {
    let mut on: BTreeMap<EntityId, Vec<Joint>> = BTreeMap::new();
    for (index, band) in bands.iter().enumerate() {
        let ends = band.cells.first().map(|cell| cell.ends);
        for (end, at) in ends.into_iter().flatten().zip(0..) {
            if let End::Arc(id) = end {
                on.entry(id).or_default().push((index, at));
            }
        }
    }
    let rim = |&(band, end): &Joint| -> Option<Vec<EntityId>> {
        let cells = bands.get(band)?.cells.iter();
        let mut edges = cells
            .map(|cell| cell.chord(end))
            .collect::<Option<Vec<_>>>()?;
        edges.sort_unstable();
        let two = |edge: &EntityId| faces.uses.get(edge).is_some_and(|on| on.len() == 2);
        edges.iter().all(two).then_some(edges)
    };
    let mut out = HashMap::new();
    for ends in on.values() {
        let [one, two] = ends.as_slice() else {
            continue;
        };
        if rim(one).is_some_and(|edges| rim(two).as_ref() == Some(&edges)) {
            out.insert(*one, *two);
            out.insert(*two, *one);
        }
    }
    out
}

/// Strips in the order they are linked in, each with whether its ends are the other way around.
type Chain = Vec<(usize, bool)>;

/// All strips as chains, each with whether its last strip is linked to its first.
fn chains(count: usize, links: &HashMap<Joint, Joint>) -> Vec<(Chain, bool)> {
    let ends = (0..count).flat_map(|band| [(band, 0), (band, 1)]);
    let loose = ends.filter(|end| !links.contains_key(end));
    // What is left after those that start at a loose end goes around.
    let starts: Vec<Joint> = loose.chain((0..count).map(|band| (band, 0))).collect();
    let mut seen = vec![false; count];
    let mut out = Vec::new();
    for start in starts {
        let (mut chain, mut at) = (Vec::new(), start);
        while let Some(seen) = seen.get_mut(at.0).filter(|seen| !**seen) {
            *seen = true;
            chain.push((at.0, at.1 == 1));
            match links.get(&(at.0, 1 - at.1)) {
                Some(&next) => at = next,
                None => break,
            }
        }
        if !chain.is_empty() {
            out.push((chain, links.contains_key(&start)));
        }
    }
    out
}

/// A circle in the plane of the profile, given by distance from the axis and place along it.
#[derive(Clone, Copy)]
struct Profile {
    center: [f64; 2],
    radius: f64,
}

impl Profile {
    /// The circle through three points, or nothing when they are nearly in line.
    fn through(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<Profile> {
        let ([ax, ay], [bx, by], [cx, cy]) = (a, b, c);
        let (bx, by, cx, cy) = (bx - ax, by - ay, cx - ax, cy - ay);
        let (b, c) = (bx.hypot(by), cx.hypot(cy));
        let twice = 2.0 * (bx * cy - by * cx);
        if twice.abs() <= b * c * NEAR {
            return None;
        }
        let x = (cy * b * b - by * c * c) / twice;
        let y = (bx * c * c - cx * b * b) / twice;
        let radius = x.hypot(y);
        (radius > 0.0 && radius.is_finite()).then_some(Profile {
            center: [ax + x, ay + y],
            radius,
        })
    }

    fn off_center(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let [cx, cy] = self.center;
        [x - cx, y - cy]
    }

    fn has(&self, point: [f64; 2]) -> bool {
        let [x, y] = self.off_center(point);
        (x.hypot(y) - self.radius).abs() <= self.radius * NEAR
    }

    fn step(&self, a: [f64; 2], b: [f64; 2]) -> f64 {
        angle(self.off_center(a), self.off_center(b))
    }
}

/// Which cell of a strip lies at one of its sides, looked at from there.
type Way<'a> = &'a dyn Fn(&[Cell]) -> Option<Cell>;

/// A piece of a chain that stands for one true surface.
enum Piece {
    Turned(Turned),
    Cylinder(Cylinder),
    Cone(Cone),
}

impl Piece {
    fn round(&self) -> Round<'_> {
        match self {
            Piece::Turned(turned) => Round::Turned(turned),
            Piece::Cylinder(cylinder) => Round::Cylinder(cylinder),
            Piece::Cone(cone) => Round::Cone(cone),
        }
    }

    fn faces(&self) -> &[usize] {
        match self {
            Piece::Turned(turned) => &turned.faces,
            Piece::Cylinder(cylinder) => &cylinder.faces,
            Piece::Cone(cone) => &cone.faces,
        }
    }
}

/// A chain of strips that go around one axis side by side.
struct Grid {
    axis: Point,
    base: Point,
    /// From one end to the other. The facets with the same number are in line.
    strips: Vec<Vec<Cell>>,
    /// Each rim as its distance from the axis and its place along it. A closed chain has as many as
    /// strips, and any other one more.
    rims: Vec<[f64; 2]>,
    /// By strip: whether every edge of the rim it starts from is soft or smooth.
    soft: Vec<bool>,
    /// Likewise, whether none is.
    hard: Vec<bool>,
    full: bool,
    covered: f64,
    closed: bool,
}

impl Grid {
    fn new(faces: &Faces, bands: &[Band], chain: &[(usize, bool)], closed: bool) -> Option<Grid> {
        let &(first, _) = chain.first()?;
        let first = bands.get(first)?;
        let (axis, base) = (first.axis, first.base);
        let mut strips: Vec<Vec<Cell>> = Vec::with_capacity(chain.len());
        for &(index, over) in chain {
            let band = bands.get(index)?;
            let cells = band.cells.iter();
            let mut cells: Vec<Cell> = cells
                .map(|&cell| if over { cell.turned_over() } else { cell })
                .collect();
            if dot(band.axis, axis) < 0.0 {
                reverse(&mut cells);
            }
            if let Some(below) = strips.last() {
                let start = below.first()?.chord(1)?;
                let at = cells.iter().position(|cell| cell.chord(0) == Some(start))?;
                cells.rotate_left(at);
                if band.full != first.full || !in_step(below, &cells) {
                    return None;
                }
            }
            strips.push(cells);
        }
        if closed && !in_step(strips.last()?, strips.first()?) {
            return None;
        }

        let place = |cell: &Cell, end: usize| -> Option<[f64; 2]> {
            match (cell.ends.get(end)?, cell.corners.get(end)?) {
                (&end @ End::Arc(_), _) => {
                    let circle = faces.at(end)?;
                    let from = minus(circle.center, base);
                    let off = length(flat(from, axis));
                    let sound =
                        off <= circle.radius * NEAR && length(cross(circle.normal, axis)) <= ANGLE;
                    sound.then_some([circle.radius, dot(from, axis)])
                }
                (End::Pole(_), &[pole, _]) => Some([0.0, dot(minus(pole, base), axis)]),
            }
        };
        let starts = strips.iter().map(|strip| place(strip.first()?, 0));
        let mut rims = starts.collect::<Option<Vec<_>>>()?;
        if !closed {
            rims.push(place(strips.last()?.first()?, 1)?);
        }
        let soft = strips.iter().map(|strip| {
            let mut chords = strip.iter().map(|cell| cell.chord(0));
            chords.all(|edge| edge.is_some_and(|edge| faces.soft(edge)))
        });
        let hard = strips.iter().map(|strip| {
            let mut chords = strip.iter().filter_map(|cell| cell.chord(0));
            !chords.any(|edge| faces.soft(edge))
        });
        Some(Grid {
            axis,
            base,
            soft: soft.collect(),
            hard: hard.collect(),
            strips,
            rims,
            full: first.full,
            covered: first.covered,
            closed,
        })
    }

    /// The strip at `index`, which goes on around a closed chain.
    fn strip(&self, index: usize) -> Option<&Vec<Cell>> {
        self.strips.get(index % self.strips.len().max(1))
    }

    fn rim(&self, index: usize) -> Option<[f64; 2]> {
        let around = if self.closed {
            self.rims.len().max(1)
        } else {
            usize::MAX
        };
        self.rims.get(index % around).copied()
    }

    /// Whether the rim at `index`, which is not the last of an open chain, has no hard edge.
    fn soft(&self, index: usize) -> bool {
        let soft = self.soft.get(index % self.soft.len().max(1));
        soft.copied().unwrap_or(false)
    }

    /// The farthest rim up to `last` that is on one circle with the one at `from` and all between.
    /// Nothing when there are fewer than two strips to it.
    fn reach(&self, from: usize, last: usize) -> Option<usize> {
        if from + 2 > last {
            return None;
        }
        let circle = Profile::through(self.rim(from)?, self.rim(from + 1)?, self.rim(from + 2)?)?;
        let (mut end, mut way, mut covered) = (from, 0.0, 0.0);
        while end < last {
            let next = self.rim(end + 1)?;
            let step = circle.step(self.rim(end)?, next);
            let odd = (end > from && !self.soft(end))
                || !circle.has(next)
                || !(LEAST_TURN..=MOST_TURN + ANGLE).contains(&step.abs())
                || step * way < 0.0
                || covered + step.abs() > TAU + ANGLE;
            if odd {
                break;
            }
            way = step;
            covered += step.abs();
            end += 1;
        }
        (end >= from + 2).then_some(end)
    }

    /// The true surfaces that all strips together stand for, in order, or nothing when one of them
    /// stands for none: it can't take the arc of a rim it shares, so the others can't be used.
    fn pieces(&self, faces: &Faces, work: &mut usize) -> Option<Vec<Piece>> {
        let count = self.strips.len();
        if !self.closed {
            return self.pieces_from(faces, 0, work);
        }
        for at in 0..count {
            let Some(end) = self.reach(at, at + count) else {
                continue;
            };
            match self.turned(faces, (at, end), work) {
                Some(turned) if end - at == count => return Some(vec![Piece::Turned(turned)]),
                // Wherever it starts, this surface really ends here.
                Some(_) => return self.pieces_from(faces, end, work),
                // Not tried again from each of many rims.
                None if end - at > 3 => return None,
                None => {}
            }
        }
        None
    }

    fn pieces_from(&self, faces: &Faces, first: usize, work: &mut usize) -> Option<Vec<Piece>> {
        let last = first + self.strips.len();
        let mut out: Vec<Piece> = Vec::new();
        let mut at = first;
        while at < last {
            let end = self.reach(at, last);
            let turned = end.and_then(|end| Some((end, self.turned(faces, (at, end), work)?)));
            let (end, piece) = match turned {
                Some((end, turned)) => (end, Piece::Turned(turned)),
                None => (at + 1, self.straight(faces, at, work)?),
            };
            // Asked at once, so that a long soft row that is no arc is not gone over from each rim.
            if out.last().is_some_and(|old| !self.joins(at, old, &piece)) {
                return None;
            }
            out.push(piece);
            at = end;
        }
        let around = out.last().zip(out.first()).filter(|_| self.closed);
        let joins = around.is_none_or(|(old, new)| self.joins(last, old, new));
        joins.then_some(out)
    }

    /// Whether what the file says of the rim at `index`, between two pieces, fits them. A soft or
    /// smooth edge says that one surface goes on over it, so there a cone may only go on from a ball
    /// or a ring, in the direction in which that ends.
    fn joins(&self, index: usize, before: &Piece, after: &Piece) -> bool {
        let hard = self.hard.get(index % self.hard.len().max(1));
        if hard.copied().unwrap_or(false) {
            return true;
        }
        let rims = [index.checked_sub(1), Some(index), Some(index + 1)];
        let [Some(low), Some(rim), Some(high)] = rims.map(|at| self.rim(at?)) else {
            return false;
        };
        match (before, after) {
            (Piece::Turned(turned), Piece::Cone(_)) => self.goes_on(turned, [low, rim, high]),
            (Piece::Cone(_), Piece::Turned(turned)) => self.goes_on(turned, [high, rim, low]),
            (Piece::Cone(_), _) | (_, Piece::Cone(_)) => false,
            _ => true,
        }
    }

    /// Whether the line from `rim`, the last one of `turned`, to `next` has the direction in which
    /// its profile ends there. `own` is the rim before that one. A turn that is too small to part two
    /// facets counts as none.
    fn goes_on(&self, turned: &Turned, [own, rim, next]: [[f64; 2]; 3]) -> bool {
        let up = dot(minus(turned.center, self.base), self.axis);
        let from = |[x, y]: [f64; 2], [a, b]: [f64; 2]| [x - a, y - b];
        let along = |[a, b]: [f64; 2], [x, y]: [f64; 2]| a * x + b * y;
        let (out, on) = (from(rim, [turned.ring_radius, up]), from(next, rim));
        let most = LEAST_TURN * along(out, out).sqrt() * along(on, on).sqrt();
        along(out, on).abs() <= most && along(from(own, rim), on) < 0.0
    }

    /// The cylinder or cone that one strip stands for.
    fn straight(&self, faces: &Faces, at: usize, work: &mut usize) -> Option<Piece> {
        let at = at % self.strips.len().max(1);
        let strip = self.strips.get(at)?;
        let joined = [
            self.closed || at > 0,
            self.closed || at + 1 < self.strips.len(),
        ];
        let first = strip.first()?;
        let ([low, high], [[from, _], [to, _]]) = (first.ends, first.corners);
        let end = |end: End, point: Point| match end {
            End::Arc(id) => cylinders::End::arc(faces.definition, id),
            End::Pole(_) => Some(cylinders::End::tip(point)),
        };
        let facets = strip.iter().map(|cell| {
            let soft = cell.generators.iter().all(|&edge| faces.soft(edge));
            soft.then_some(Facet {
                face: cell.face,
                second: cell.other,
                chords: cell.chords,
                generators: cell.generators,
            })
        });
        let facets = facets.collect::<Option<Vec<_>>>()?;
        let found = cylinders::strip(
            faces.definition,
            [end(low, from)?, end(high, to)?],
            &facets,
            &faces.all,
            &faces.uses,
            (faces.closed, joined),
            work,
        )?;
        Some(match found {
            Strip::Cylinder(cylinder) => Piece::Cylinder(cylinder),
            Strip::Cone(cone) => Piece::Cone(cone),
        })
    }

    /// The sphere or torus that the strips from the rim `from` to the rim `to` stand for, when every
    /// facet and every face at its ends agree.
    fn turned(
        &self,
        faces: &Faces,
        (from, to): (usize, usize),
        work: &mut usize,
    ) -> Option<Turned> {
        let count = to.checked_sub(from)?;
        let whole = self.closed && count == self.strips.len();
        if whole && !self.soft(from) {
            return None;
        }
        let rims = (from..=to).map(|index| self.rim(index));
        let rims = rims.collect::<Option<Vec<_>>>()?;
        let at = |index: usize| rims.get(index).copied();
        // Points far apart give the steadiest circle.
        let mut circle = if whole {
            Profile::through(at(0)?, at(count / 3)?, at(2 * count / 3)?)?
        } else {
            Profile::through(at(0)?, at(count / 2)?, at(count)?)?
        };
        let [out, up] = circle.center;
        let out = if out.abs() <= circle.radius * NEAR {
            0.0
        } else {
            out
        };
        circle.center = [out, up];
        let strips = (from..to).map(|index| self.strip(index));
        let strips = strips.collect::<Option<Vec<_>>>()?;
        let ends = [strips.first()?.first()?, strips.last()?.first()?];
        let [[low, _], [_, high]] = ends.map(|cell| cell.ends);
        let poles = [low, high];
        let poles = poles.iter().filter(|end| matches!(end, End::Pole(_)));
        let poles = poles.count();
        // Up to a point on the axis that is no pole of a sphere, it is a torus that crosses itself.
        // With the center beyond the axis, it is the inner part of one, which may end in a point.
        if poles > 0 && out > 0.0 {
            return None;
        }

        let steps = rims.windows(2).filter_map(|pair| match pair {
            &[a, b] => Some(circle.step(a, b)),
            _ => None,
        });
        let steps: Vec<f64> = steps.collect();
        let way = *steps.first()?;
        let even =
            |step: &f64| (LEAST_TURN..=MOST_TURN + ANGLE).contains(&step.abs()) && step * way > 0.0;
        let along: f64 = steps.iter().map(|step| step.abs()).sum();
        let turns = if whole {
            (along - TAU).abs() <= ANGLE
        } else {
            along < TAU - ANGLE
        };
        if !turns || !steps.iter().all(even) {
            return None;
        }

        let center = plus(self.base, self.axis.map(|value| value * up));
        // The circle of a barrel can be so much larger than the barrel that a millionth of its radius
        // says little.
        let widest = rims.iter().map(|&[radius, _]| radius);
        let size = if out < 0.0 {
            widest.fold(0.0_f64, f64::max).min(circle.radius)
        } else {
            circle.radius
        };
        let side = self.facing(faces, &strips, &circle, (center, size * NEAR), work)?;
        let stated = self.stated(faces, &strips, &steps, &circle, center)?;
        let arcs = rims.len() - poles - usize::from(whole);
        // An ellipse can have four points on a circle, but never five. Where it does, the steps
        // between them differ, unlike those of an arc drawn in SketchUp. A flat curve of another kind
        // can be near a circle beyond the axis all along, but then its steps differ as well.
        let sizes = steps.iter().map(|step| step.abs());
        let (least, most) = sizes.fold((f64::MAX, 0.0_f64), |(least, most), size| {
            (least.min(size), most.max(size))
        });
        let sure = (rims.len() > 4 && out >= 0.0) || most - least <= 4.0 * ANGLE;
        if !(stated || (arcs >= 4 && sure)) {
            return None;
        }
        if !self.fits(faces, &strips, (from, to), work) {
            return None;
        }

        let corners = strips.iter().map(|cells| self.rim_of(cells, 0));
        let mut corners: Vec<Vec<Point>> = corners.collect();
        if !whole {
            corners.push(self.rim_of(strips.last()?, 1));
        }
        let mut on: Vec<Vec<usize>> = strips
            .iter()
            .map(|cells| cells.iter().flat_map(Cell::faces).collect())
            .collect();
        let mut start = at(0)?;
        if way < 0.0 {
            corners.reverse();
            on.reverse();
            start = at(count)?;
            if whole {
                // The rim that both came first and closes the profile stays the first.
                corners.rotate_right(1);
            }
        }
        let [x, y] = circle.off_center(start);
        let widest = corners.iter().find(|rim| rim.len() > 1)?;
        let toward = flat(minus(*widest.first()?, center), self.axis);
        Some(Turned {
            center,
            axis: self.axis,
            ring_radius: out,
            profile_radius: circle.radius,
            start: unit(toward),
            sweep: if self.full { TAU } else { self.covered },
            profile_start: y.atan2(x),
            profile_sweep: if whole { TAU } else { along },
            outward: side > 0.0,
            profile_from_file: stated,
            faces: on.into_iter().flatten().collect(),
            rims: corners,
            set: 0,
            beside: Vec::new(),
            beside_cones: Vec::new(),
        })
    }

    /// The corners of a strip along one of its ends.
    fn rim_of(&self, cells: &[Cell], end: usize) -> Vec<Point> {
        let pair = |cell: &Cell| cell.corners.get(end).copied();
        let mut out: Vec<Point> = cells.iter().filter_map(pair).map(|[a, _]| a).collect();
        let pole = cells.first().and_then(|cell| cell.ends.get(end));
        if matches!(pole, Some(End::Pole(_))) {
            out.truncate(1);
        } else if !self.full {
            out.extend(cells.last().and_then(pair).map(|[_, b]| b));
        }
        out
    }

    /// Above zero when all facets look away from the center of the profile, and below when all look
    /// toward it. Nothing when they don't agree, look different, or have a corner off the surface by
    /// more than `near`.
    fn facing(
        &self,
        faces: &Faces,
        strips: &[&Vec<Cell>],
        circle: &Profile,
        (center, near): (Point, f64),
        work: &mut usize,
    ) -> Option<f64> {
        let [out, _] = circle.center;
        let look = faces.all.get(strips.first()?.first()?.face)?;
        let mut side = 0.0;
        for cell in strips.iter().copied().flatten() {
            if !spend(work, 1) {
                return None;
            }
            let from = cell
                .corners
                .map(|pair| pair.map(|point| minus(point, center)));
            let off = |&from: &Point| {
                let across = length(flat(from, self.axis)) - out;
                let distance = across.hypot(dot(from, self.axis));
                (distance - circle.radius).abs() > near
            };
            if from.iter().flatten().any(off) {
                return None;
            }
            let middle = from.into_iter().flatten().fold([0.0; 3], plus);
            let middle = middle.map(|value| value / 4.0);
            let toward = unit(flat(middle, self.axis));
            let away = minus(middle, toward.map(|value| value * out));
            for index in cell.faces() {
                let face = faces.all.get(index)?;
                let facing = dot(area_vector(&face.face.outer), away);
                if facing * side < 0.0 || facing == 0.0 || !face.looks_like(look, faces.closed) {
                    return None;
                }
                side = facing;
            }
        }
        Some(side)
    }

    /// Whether every line across the rims is on an arc of the file that states this profile. Nothing
    /// when one is on an arc that states another.
    fn stated(
        &self,
        faces: &Faces,
        strips: &[&Vec<Cell>],
        steps: &[f64],
        circle: &Profile,
        center: Point,
    ) -> Option<bool> {
        let [out, _] = circle.center;
        let near = (out.abs() + circle.radius) * NEAR;
        let mut every = true;
        // By arc: the angle covered on it. A circle through both poles of a ball has two lines.
        let mut covered: HashMap<EntityId, f64> = HashMap::new();
        for (cells, step) in strips.iter().zip(steps) {
            let first = |cell: &Cell| {
                let ([edge, _], [[low, _], [high, _]]) = (cell.generators, cell.corners);
                (edge, low, high)
            };
            let last = cells.last().filter(|_| !self.full);
            let last = last.map(|cell| first(&cell.backward()));
            for (edge, low, high) in cells.iter().map(first).chain(last) {
                let Some((id, arc)) = faces.arc(edge) else {
                    every = false;
                    continue;
                };
                let arc = arc?;
                let [low, high] = [low, high].map(|point| flat(minus(point, center), self.axis));
                let wide = if length(low) > length(high) {
                    low
                } else {
                    high
                };
                let toward = unit(wide);
                let middle = plus(center, toward.map(|value| value * out));
                let agrees = length(minus(arc.center, middle)) <= near
                    && (arc.radius - circle.radius).abs() <= near
                    && dot(arc.normal, toward).abs() <= ANGLE
                    && dot(arc.normal, self.axis).abs() <= ANGLE;
                if !agrees {
                    return None;
                }
                *covered.entry(id).or_insert(0.0) += step.abs();
            }
        }
        let complete = covered.iter().all(|(id, &angle)| {
            let arc = faces.definition.arcs.get(id);
            arc.is_some_and(|arc| covers(arc, angle, (angle - TAU).abs() <= ANGLE))
        });
        Some(every && complete)
    }

    /// Whether what is beside the grid is flat in the plane of the arc it shares: at the rims `from`
    /// and `to` where no other strip is linked, and at both ends of a partial turn.
    fn fits(
        &self,
        faces: &Faces,
        strips: &[&Vec<Cell>],
        (from, to): (usize, usize),
        work: &mut usize,
    ) -> bool {
        let on = (faces.all.as_slice(), &faces.uses);
        let along = |point: Point| dot(minus(point, self.base), self.axis);
        let first = (strips.first(), 0, self.rim(from), from == 0);
        let last = (strips.last(), 1, self.rim(to), to == self.strips.len());
        for (cells, end, rim, loose) in [first, last] {
            if self.closed || !loose {
                continue;
            }
            let (Some(cells), Some([_, height])) = (cells, rim) else {
                return false;
            };
            let off = |point| (along(point) - height).abs() > OFF_END;
            let mut checked = HashSet::new();
            for cell in cells.iter() {
                let Some(edge) = cell.chord(end) else {
                    continue; // A pole.
                };
                let side = (cell.both(), edge);
                if !fits_beside(on, side, faces.closed, off, &mut checked, work) {
                    return false;
                }
            }
        }
        if self.full {
            return true;
        }
        let start = |cells: &[Cell]| cells.first().copied();
        let end = |cells: &[Cell]| cells.last().map(|cell| cell.backward());
        let ways: [Way; 2] = [&start, &end];
        ways.iter().all(|way| {
            let mut checked = HashSet::new();
            strips.iter().all(|cells| {
                let Some(cell) = way(cells.as_slice()) else {
                    return false;
                };
                let ([edge, _], [[low, _], [high, _]]) = (cell.generators, cell.corners);
                let [low, high] = [low, high].map(|point| flat(minus(point, self.base), self.axis));
                let wide = if length(low) > length(high) {
                    low
                } else {
                    high
                };
                let across = cross(self.axis, unit(wide));
                let off = |point| dot(minus(point, self.base), across).abs() > OFF_END;
                let side = (cell.both(), edge);
                fits_beside(on, side, faces.closed, off, &mut checked, work)
            })
        })
    }
}

/// Whether the facets of two strips meet one by one on the rim between them.
fn in_step(below: &[Cell], above: &[Cell]) -> bool {
    let mut pairs = below.iter().zip(above);
    below.len() == above.len()
        && pairs.all(|(one, two)| one.chord(1).is_some() && one.chord(1) == two.chord(0))
}

/// The true surfaces of one chain, which are used together.
struct Set {
    pieces: Vec<Piece>,
    closed: bool,
}

impl Set {
    /// Whether two different pieces share a rim.
    fn adjacent(&self, one: usize, two: usize) -> bool {
        let apart = one.abs_diff(two);
        apart == 1 || (self.closed && apart + 1 == self.pieces.len())
    }

    /// Whether nothing else comes between the facets and the true surfaces, where it would cross
    /// them. Parts of the set that share no rim are held against each other elsewhere.
    fn clear(
        &self,
        faces: &Faces,
        edges: &[(EntityId, (Point, Point))],
        near: &[(Point, Point)],
        work: &mut usize,
    ) -> bool {
        let mut own: HashMap<EntityId, Vec<usize>> = HashMap::new();
        for (index, piece) in self.pieces.iter().enumerate() {
            let on = piece.faces().iter();
            let on = on.filter_map(|&face| faces.all.get(face));
            for side in on.flat_map(|face| &face.edges) {
                let pieces = own.entry(side.edge).or_default();
                if pieces.last() != Some(&index) {
                    pieces.push(index);
                }
            }
        }
        self.pieces.iter().enumerate().all(|(index, piece)| {
            let turned = match piece {
                Piece::Cylinder(cylinder) => return cylinder.clear_of(near, work),
                Piece::Cone(cone) => return cone.clear_of(near, work),
                Piece::Turned(turned) => turned,
            };
            let gap = turned.gap();
            edges.iter().all(|&(edge, ends)| {
                let mine = own.get(&edge).is_some_and(|pieces| {
                    pieces.contains(&index)
                        || !pieces.iter().any(|&other| self.adjacent(index, other))
                });
                mine || turned.clear_of(ends, gap, work)
            })
        })
    }
}

/// The parts of balls and rings among the faces of one body, whose cylinders and cones are already
/// found. A cylinder or cone that turns out to go with one of them is taken out of `cylinders` or
/// `cones`, as no face may be in two surfaces. `work` counts over the whole file.
pub(crate) fn find(
    definition: &Definition,
    faces: &[Bounded],
    cavities: &[Vec<Bounded>],
    closed: bool,
    (cylinders, cones): (&mut Vec<Cylinder>, &mut Vec<Cone>),
    work: &mut usize,
) -> Vec<Turned> {
    if definition.arcs.is_empty() {
        return Vec::new();
    }
    let all = faces.iter().chain(cavities.iter().flatten()).collect();
    let Some(faces) = Faces::new(definition, all, closed) else {
        return Vec::new();
    };
    let mut groups: BTreeMap<[End; 2], Vec<Cell>> = BTreeMap::new();
    for cell in faces.cells() {
        let [low, high] = cell.ends;
        let cell = if low > high { cell.turned_over() } else { cell };
        groups.entry(cell.ends).or_default().push(cell);
    }
    let bands = groups.values().filter_map(|cells| faces.band(cells));
    let bands: Vec<Band> = bands.collect();
    let links = links(&faces, &bands);
    if links.is_empty() {
        return Vec::new();
    }
    let mut sets = Vec::new();
    for (chain, closed) in chains(bands.len(), &links) {
        if chain.len() < 2 {
            continue;
        }
        let grid = Grid::new(&faces, &bands, &chain, closed);
        let Some(pieces) = grid.and_then(|grid| grid.pieces(&faces, work)) else {
            continue;
        };
        if pieces.iter().any(|piece| matches!(piece, Piece::Turned(_))) {
            sets.push(Set { pieces, closed });
        }
    }
    if sets.is_empty() {
        return Vec::new();
    }

    let mut edges: BTreeMap<EntityId, (Point, Point)> = BTreeMap::new();
    for side in faces.all.iter().flat_map(|face| &face.edges) {
        edges.insert(side.edge, (side.from.1, side.to.1));
    }
    let near: Vec<(Point, Point)> = edges.values().copied().collect();
    let edges: Vec<_> = edges.into_iter().collect();
    let Some(clashing) = clashing(&sets, (cylinders, cones), work) else {
        return Vec::new();
    };
    let mut out: Vec<Turned> = Vec::new();
    let mut number = 0;
    for (set, clashes) in sets.into_iter().zip(clashing) {
        if clashes || !set.clear(&faces, &edges, &near, work) {
            continue;
        }
        let first = out.len();
        // Those before the first part of a ball or a ring.
        let (mut waiting, mut pointed) = (Vec::new(), Vec::new());
        for piece in set.pieces {
            match piece {
                Piece::Turned(mut turned) => {
                    turned.set = number;
                    turned.beside.append(&mut waiting);
                    turned.beside_cones.append(&mut pointed);
                    out.push(turned);
                }
                Piece::Cylinder(cylinder) => match out.get_mut(first..).and_then(<[_]>::last_mut) {
                    Some(turned) => turned.beside.push(cylinder),
                    None => waiting.push(cylinder),
                },
                Piece::Cone(cone) => match out.get_mut(first..).and_then(<[_]>::last_mut) {
                    Some(turned) => turned.beside_cones.push(cone),
                    None => pointed.push(cone),
                },
            }
        }
        number += 1;
    }
    let mut taken: HashSet<usize> = HashSet::new();
    for turned in &out {
        taken.extend(turned.beside.iter().flat_map(|one| &one.faces));
        taken.extend(turned.beside_cones.iter().flat_map(|one| &one.faces));
    }
    cylinders.retain(|one| !one.faces.iter().any(|face| taken.contains(face)));
    cones.retain(|one| !one.faces.iter().any(|face| taken.contains(face)));
    out
}

/// A true surface to hold against others.
struct Item<'a> {
    /// The place of its set, and its place in there. A cylinder or cone that can be used on its own
    /// has none.
    at: Option<(usize, usize)>,
    round: Round<'a>,
    gap: f64,
    low: Point,
    high: Point,
}

impl<'a> Item<'a> {
    fn new(at: Option<(usize, usize)>, round: Round<'a>) -> Self {
        let (low, high) = round.bounds();
        let gap = round.gap();
        Item {
            at,
            round,
            gap,
            low,
            high,
        }
    }
}

/// Which sets may cross a cylinder or cone, another set, or themselves, or nothing when there is too
/// much to check.
fn clashing(
    sets: &[Set],
    (cylinders, cones): (&[Cylinder], &[Cone]),
    work: &mut usize,
) -> Option<Vec<bool>> {
    let mut items: Vec<Item> = Vec::new();
    for (index, set) in sets.iter().enumerate() {
        let pieces = set.pieces.iter().enumerate();
        items.extend(pieces.map(|(place, piece)| Item::new(Some((index, place)), piece.round())));
    }
    // One that is in a set as well, as the rim between them is a hard edge, can't cross that set. The
    // others are held against it there.
    let pieces = sets.iter().flat_map(|set| &set.pieces);
    let within = pieces.filter_map(|piece| match piece {
        Piece::Turned(_) => None,
        Piece::Cylinder(cylinder) => Some(&cylinder.faces),
        Piece::Cone(cone) => Some(&cone.faces),
    });
    let within: HashSet<usize> = within.flatten().copied().collect();
    let apart = |faces: &[usize]| !faces.iter().any(|face| within.contains(face));
    let alone = cylinders.iter().filter(|one| apart(&one.faces));
    items.extend(alone.map(|one| Item::new(None, Round::Cylinder(one))));
    let alone = cones.iter().filter(|one| apart(&one.faces));
    items.extend(alone.map(|one| Item::new(None, Round::Cone(one))));
    // Only those whose boxes meet can cross. In order of the low side along x, each needs to be held
    // against the ones that start before it ends.
    items.sort_by(|a, b| pick(a.low, 0).total_cmp(&pick(b.low, 0)));
    let mut out = vec![false; sets.len()];
    for (index, one) in items.iter().enumerate() {
        for two in items.iter().skip(index + 1) {
            if pick(two.low, 0) > pick(one.high, 0) {
                break;
            }
            if !spend(work, 1) {
                return None;
            }
            let apart = |axis| {
                pick(one.low, axis) > pick(two.high, axis)
                    || pick(two.low, axis) > pick(one.high, axis)
            };
            if apart(1) || apart(2) {
                continue;
            }
            let mut gaps = [one.gap, two.gap];
            match (one.at, two.at) {
                (None, None) => continue,
                (Some((set, a)), Some((other, b))) if set == other => {
                    if sets.get(set).is_some_and(|set| set.adjacent(a, b)) {
                        continue;
                    }
                    // They are only used together, so the facets of one are gone with those of the
                    // other.
                    gaps = [0.0; 2];
                }
                _ => {}
            }
            let [own, other] = gaps;
            let clash = match (one.round, two.round) {
                (Round::Turned(turned), round) => !turned.apart(round, [own, other], work),
                (round, Round::Turned(turned)) => !turned.apart(round, [other, own], work),
                (Round::Cylinder(a), Round::Cylinder(b)) => {
                    if !spend(work, a.faces.len().saturating_add(b.faces.len())) {
                        return None;
                    }
                    a.clashes(b)
                }
                (Round::Cylinder(a), Round::Cone(b)) | (Round::Cone(b), Round::Cylinder(a)) => {
                    if !spend(work, a.faces.len().saturating_add(b.faces.len())) {
                        return None;
                    }
                    cones::may_cross(a, b)
                }
                (Round::Cone(a), Round::Cone(b)) => {
                    if !spend(work, a.faces.len().saturating_add(b.faces.len())) {
                        return None;
                    }
                    cones::both_may_cross(a, b)
                }
            };
            for (set, _) in [one.at, two.at].into_iter().flatten().filter(|_| clash) {
                if let Some(slot) = out.get_mut(set) {
                    *slot = true;
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use std::f64::consts::PI;

    use openskp::ArcCurve;

    use super::*;
    use crate::cylinders::tests::{close, Shape};
    use crate::map::MM_PER_INCH;
    use crate::{Body, Document, Instance, Limits};

    /// A profile turned about the z axis, with every edge soft and every rim an arc.
    struct Lathe {
        shape: Shape,
        /// The corners of each rim, one for a pole.
        rims: Vec<Vec<usize>>,
        points: Vec<[f64; 2]>,
        /// The angle of each step around.
        step: f64,
        full: bool,
    }

    #[derive(Clone, Copy)]
    struct Way {
        /// Facets around, over this angle.
        around: usize,
        sweep: f64,
        /// The last point of the profile joins the first.
        closed: bool,
        /// Cuts the four-sided facets into triangles.
        cut: bool,
    }

    const USUAL: Way = Way {
        around: 24,
        sweep: TAU,
        closed: false,
        cut: false,
    };

    /// `points` are distances from the axis and heights, in order with the material on the left.
    fn lathe(points: &[[f64; 2]], way: Way) -> Lathe {
        let mut made = Lathe {
            shape: Shape::default(),
            rims: Vec::new(),
            points: points.to_vec(),
            step: way.sweep / way.around as f64,
            full: way.sweep == TAU,
        };
        made.add(points, way);
        made
    }

    impl Lathe {
        fn add(&mut self, points: &[[f64; 2]], way: Way) {
            let first = self.rims.len();
            let corners = way.around + usize::from(!self.full);
            for &[radius, z] in points {
                if radius == 0.0 {
                    let pole = self.shape.corner([0.0, 0.0, z]);
                    self.rims.push(vec![pole]);
                    continue;
                }
                let rim: Vec<usize> = (0..corners)
                    .map(|i| {
                        let (sin, cos) = (self.step * i as f64).sin_cos();
                        self.shape.corner([radius * cos, radius * sin, z])
                    })
                    .collect();
                self.rims.push(rim);
            }
            let steps = points.len() - usize::from(!way.closed);
            for step in 0..steps {
                let low = self.rims[first + step].clone();
                let high = self.rims[first + (step + 1) % points.len()].clone();
                for i in 0..way.around {
                    let j = (i + 1) % corners;
                    if low.len() == 1 {
                        self.shape.face(&[vec![low[0], high[j], high[i]]]);
                    } else if high.len() == 1 {
                        self.shape.face(&[vec![low[i], low[j], high[0]]]);
                    } else if way.cut {
                        self.shape.face(&[vec![low[i], low[j], high[j]]]);
                        self.shape.face(&[vec![low[i], high[j], high[i]]]);
                    } else {
                        self.shape.face(&[vec![low[i], low[j], high[j], high[i]]]);
                    }
                }
            }
            for edge in self.shape.definition.edges.values_mut() {
                edge.soft = true;
            }
            for (rim, &[radius, z]) in self.rims[first..].iter().zip(points) {
                if rim.len() == 1 {
                    continue;
                }
                if self.full {
                    self.shape.circle(rim, [0.0, 0.0, z], radius);
                } else {
                    let sweep = self.step * way.around as f64;
                    self.shape.arc(rim, [0.0, 0.0, z], radius, 0.0, sweep);
                }
            }
        }

        /// A flat face across the inside of a rim, looking up or down.
        fn cap(&mut self, rim: usize, up: bool) {
            let mut corners = self.rims[rim].clone();
            if !up {
                corners.reverse();
            }
            self.shape.face(&[corners]);
        }

        /// Makes each line across the rims from `from` to `to` an arc about `center`, which is given
        /// as the points of the profile are.
        fn profile_arcs(&mut self, (from, to): (usize, usize), center: [f64; 2]) {
            let [out, up] = center;
            let angle_of = |[x, z]: [f64; 2]| (z - up).atan2(x - out);
            let (start, end) = (self.points[from], self.points[to]);
            let radius = (start[0] - out).hypot(start[1] - up);
            let lines = self.rims.iter().map(Vec::len).max().unwrap();
            for line in 0..lines {
                let id = self.shape.definition.arcs.len() as EntityId + 1;
                for pair in self.rims[from..=to].windows(2) {
                    let at = |rim: &Vec<usize>| rim[line.min(rim.len() - 1)];
                    self.shape.edge(at(&pair[0]), at(&pair[1])).curve_id = Some(id);
                }
                let (sin, cos) = (self.step * line as f64).sin_cos();
                let inches = |value: f64| value / MM_PER_INCH;
                let arc = ArcCurve {
                    center: [out * cos, out * sin, up].map(inches),
                    normal: [sin, -cos, 0.0],
                    x_axis: [radius * cos, radius * sin, 0.0].map(inches),
                    y_axis: [0.0, 0.0, inches(radius)],
                    start_angle: angle_of(start),
                    end_angle: angle_of(end),
                };
                self.shape.definition.arcs.insert(id, arc);
            }
        }

        fn body(self) -> Body {
            self.shape.body()
        }
    }

    /// Points on a circle about `center`, from one angle in degrees to another.
    fn arc(center: [f64; 2], radius: f64, from: f64, to: f64, steps: usize) -> Vec<[f64; 2]> {
        let [out, up] = center;
        (0..=steps)
            .map(|i| {
                let degrees = from + (to - from) * i as f64 / steps as f64;
                let (sin, cos) = degrees.to_radians().sin_cos();
                // Exactly on the axis at a pole.
                let x = out + radius * cos;
                let x = if x.abs() < 1e-9 { 0.0 } else { x };
                [x, up + radius * sin]
            })
            .collect()
    }

    fn ball(radius: f64) -> Lathe {
        lathe(&arc([0.0; 2], radius, -90.0, 90.0, 12), USUAL)
    }

    /// The volume inside the faces of a closed body, cavities taken out.
    fn volume(body: &Body) -> f64 {
        let cone = |face: &crate::Face| -> f64 {
            let (first, rest) = face.outer.split_first().unwrap();
            let pairs = rest.windows(2);
            pairs
                .map(|pair| dot(*first, cross(pair[0], pair[1])) / 6.0)
                .sum()
        };
        body.all_faces().map(cone).sum()
    }

    /// How much a body without holes in its faces grows when all its sets are used.
    fn growth(body: &Body) -> f64 {
        let turned = body.turned.iter().map(|found| {
            let beside = found.beside.iter().map(Cylinder::volume_change);
            let cones = found.beside_cones.iter().map(Cone::volume_change);
            found.volume_change() + beside.sum::<f64>() + cones.sum::<f64>()
        });
        turned.sum()
    }

    /// Whether two volumes in the thousands are the same.
    fn same(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn the_change_in_volume_leads_to_that_of_the_true_shape() {
        let true_volume = |body: &Body| {
            assert!(body.closed && !body.turned.is_empty());
            volume(body) + growth(body)
        };
        let whole = 4.0 / 3.0 * PI * 1000.0;
        assert!(same(true_volume(&ball(10.0).body()), whole));
        let quarter = slice(-90.0, 12, PI / 2.0).body();
        assert!(same(true_volume(&quarter), whole / 4.0));
        let eighth = slice(0.0, 6, PI / 2.0).body();
        assert!(same(true_volume(&eighth), whole / 8.0));
        // The inner half of a ring takes volume away.
        let mut points = arc([20.0, 0.0], 3.0, 10.0, 370.0, 24);
        points.pop();
        let way = Way {
            closed: true,
            ..USUAL
        };
        let ring = 2.0 * PI * PI * 20.0 * 9.0;
        assert!(same(true_volume(&lathe(&points, way).body()), ring));
        // A rod with a rounded rim, whose radius is 7 + sqrt(9 - z^2) at the height z of the rim.
        let rounded = PI * (1500.0 + 147.0 + 31.5 * PI + 18.0);
        assert!(same(true_volume(&capped(&rod()).body()), rounded));
        // The taper below a rounded rim. Its cut-off cone is worked out from the two radii.
        let points = tapered(12.0);
        let ([a, low], [b, high]) = (points[0], points[1]);
        let taper = PI * (high - low) * (a * a + a * b + b * b) / 3.0;
        // The rim goes from 15 to 90 degrees.
        let (sin, cos) = 15_f64.to_radians().sin_cos();
        let from = 49.0 * 3.0 * sin + 21.0 * (PI / 12.0 + sin * cos) * 3.0;
        let from = from + 27.0 * (sin - sin.powi(3) / 3.0);
        let to = 147.0 + 63.0 * PI / 2.0 + 18.0;
        let wanted = taper + PI * (to - from);
        assert!(same(true_volume(&capped(&points).body()), wanted));
        // A hollow in a box grows, so the body shrinks.
        let mut made = ball(10.0);
        turn_over(&mut made.shape);
        made.add(&arc([0.0; 2], 20.0, -90.0, 90.0, 12), USUAL);
        assert!(same(true_volume(&made.body()), 7.0 * whole));
    }

    /// The volume in a profile that is turned about the axis, added up from thin disks. `wide` is its
    /// radius at a height.
    fn disks(wide: impl Fn(f64) -> f64, from: f64, to: f64) -> f64 {
        const STEPS: usize = 200_000;
        let thin = (to - from) / STEPS as f64;
        let radii = (0..STEPS).map(|i| wide(from + thin * (i as f64 + 0.5)));
        radii.map(|radius| PI * radius * radius * thin).sum()
    }

    #[test]
    fn a_barrel_has_the_center_of_its_profile_beyond_the_axis() {
        let points = arc([-20.0, 0.0], 30.0, -30.0, 30.0, 6);
        let body = capped(&points).body();
        assert!(body.closed && body.cones.is_empty());
        let found = only(&body);
        assert!(close(found.ring_radius, -20.0) && close(found.profile_radius, 30.0));
        assert!(close(found.profile_sweep, PI / 3.0) && found.sweep == TAU);
        assert_eq!((found.rims.len(), found.faces.len()), (7, 6 * 24));
        assert!(found.outward && !found.profile_from_file);
        let wide = |z: f64| (900.0 - z * z).sqrt() - 20.0;
        let whole = disks(wide, -15.0, 15.0);
        assert!(same(volume(&body) + found.volume_change(), whole));
        // With a waist in place of the belly, the center is outside, and it is part of a ring.
        let mut points = arc([30.0, 0.0], 20.0, 150.0, 210.0, 6);
        points.reverse();
        let body = capped(&points).body();
        assert!(body.closed);
        let waist = only(&body);
        assert!(close(waist.ring_radius, 30.0) && !waist.outward);
        let wide = |z: f64| 30.0 - (400.0 - z * z).sqrt();
        let whole = disks(wide, -10.0, 10.0);
        assert!(same(volume(&body) + waist.volume_change(), whole));
    }

    #[test]
    fn a_lemon_ends_in_a_point_at_both_ends() {
        // The arc meets the axis at a height of 12.
        let end = (5_f64 / 13.0).acos().to_degrees();
        let body = lathe(&arc([-5.0, 0.0], 13.0, -end, end, 9), USUAL).body();
        assert!(body.closed);
        let found = only(&body);
        assert!(close(found.ring_radius, -5.0) && close(found.profile_radius, 13.0));
        assert_eq!((found.rims[0].len(), found.rims[9].len()), (1, 1));
        assert_eq!(found.faces.len(), 9 * 24);
        let whole = disks(|z| (169.0 - z * z).sqrt() - 5.0, -12.0, 12.0);
        assert!(same(volume(&body) + found.volume_change(), whole));
    }

    #[test]
    fn a_bulge_that_is_no_arc_stays_faceted() {
        // Part of an ellipse, which is near a circle at its flat side.
        for scale in [1.3, 0.8, 1.001] {
            let points = arc([-20.0, 0.0], 30.0, -30.0, 30.0, 6).into_iter();
            let points: Vec<_> = points.map(|[x, z]| [x, z * scale]).collect();
            let body = capped(&points).body();
            assert!(body.closed && body.turned.is_empty(), "{scale}");
        }
        // Uneven steps are not what SketchUp draws, unless the file states the arc.
        let made = || {
            let mut points = arc([-20.0, 0.0], 30.0, -30.0, 0.0, 3);
            points.extend(arc([-20.0, 0.0], 30.0, 0.0, 30.0, 4).into_iter().skip(1));
            capped(&points)
        };
        assert!(made().body().turned.is_empty());
        let mut stated = made();
        stated.profile_arcs((0, 7), [-20.0, 0.0]);
        let body = stated.body();
        let found = only(&body);
        assert!(found.profile_from_file && close(found.ring_radius, -20.0));
    }

    /// The only surface of a body, after checks that hold for any.
    fn only(body: &Body) -> &Turned {
        let [found] = body.turned.as_slice() else {
            panic!("{:?}", body.turned);
        };
        sound(body, found);
        found
    }

    /// Checks the rims against what the surface says, and against its faces.
    fn sound(body: &Body, found: &Turned) {
        let all: Vec<_> = body.all_faces().collect();
        let side = cross(found.axis, found.start);
        let whole = found.profile_sweep == TAU;
        for (index, rim) in found.rims.iter().enumerate() {
            for &point in rim {
                let distance = found.across(point);
                assert!(close(distance[0].hypot(distance[1]), found.profile_radius));
            }
            let at = found.across(rim[0]);
            let along = (at[1].atan2(at[0]) - found.profile_start).rem_euclid(TAU);
            assert!(index > 0 || along < 1e-6 || along > TAU - 1e-6);
            assert!(index == 0 || (along > 0.0 && along < found.profile_sweep + 1e-6));
            if rim.len() == 1 {
                continue;
            }
            // Counterclockwise from the start.
            let radial = |point: Point| flat(minus(point, found.center), found.axis);
            assert!(close(dot(unit(radial(rim[0])), found.start), 1.0));
            assert!(dot(radial(rim[1]), side) > 0.0);
        }
        let strips = found.rims.len() - usize::from(!whole);
        assert!(found.faces.len() >= strips);
        let corners: Vec<Point> = found.rims.iter().flatten().copied().collect();
        for &face in &found.faces {
            assert!(all[face].outer.iter().all(|point| corners.contains(point)));
        }
    }

    #[test]
    fn a_ball_with_poles_is_a_whole_sphere_and_keeps_its_faces() {
        let body = ball(10.0).body();
        let plain = ball(10.0)
            .shape
            .read(false)
            .parts
            .remove(0)
            .bodies
            .remove(0);
        assert!(plain.turned.is_empty());
        assert_eq!(body.faces, plain.faces);
        assert!(body.closed && body.cylinders.is_empty());
        let found = only(&body);
        assert_eq!((found.ring_radius, found.sweep), (0.0, TAU));
        assert!(close(found.profile_radius, 10.0) && close(found.profile_sweep, PI));
        assert!(close(found.profile_start, -PI / 2.0));
        assert!(length(found.center) < 1e-6);
        assert_eq!((found.faces.len(), found.rims.len()), (12 * 24, 13));
        assert_eq!((found.rims[0].len(), found.rims[1].len()), (1, 24));
        assert!(found.outward && found.beside.is_empty());
        // The file states the rims only.
        assert!(!found.profile_from_file);
    }

    #[test]
    fn a_profile_that_the_file_states_is_said_to_be_so() {
        let mut stated = ball(10.0);
        stated.profile_arcs((0, 12), [0.0; 2]);
        assert!(only(&stated.body()).profile_from_file);
        // One line without an arc is enough to say that it isn't.
        let mut partly = ball(10.0);
        partly.profile_arcs((0, 12), [0.0; 2]);
        let edge = partly.shape.edge(partly.rims[3][5], partly.rims[4][5]);
        edge.curve_id = None;
        assert!(!only(&partly.body()).profile_from_file);
        // Lines on arcs that state another radius keep the faces flat.
        let mut other = ball(10.0);
        other.profile_arcs((0, 12), [0.0; 2]);
        for arc in other.shape.definition.arcs.values_mut().skip(11) {
            arc.x_axis = arc.x_axis.map(|value| value * 1.1);
            arc.y_axis = arc.y_axis.map(|value| value * 1.1);
        }
        assert!(other.body().turned.is_empty());
    }

    #[test]
    fn a_ball_made_of_rings_alone_ends_on_two_flat_faces() {
        let mut made = lathe(&arc([0.0; 2], 10.0, -82.5, 82.5, 11), USUAL);
        made.cap(0, false);
        made.cap(11, true);
        let body = made.body();
        assert!(body.closed);
        let found = only(&body);
        assert_eq!((found.ring_radius, found.faces.len()), (0.0, 11 * 24));
        assert!(close(found.profile_sweep, 165_f64.to_radians()));
        assert!(found.rims.iter().all(|rim| rim.len() == 24));
    }

    #[test]
    fn a_dome_is_half_a_sphere() {
        let mut made = lathe(&arc([0.0, 5.0], 10.0, 0.0, 90.0, 6), USUAL);
        made.cap(0, false);
        let body = made.body();
        assert!(body.closed);
        let found = only(&body);
        assert!(close(found.center[2], 5.0) && close(found.profile_sweep, PI / 2.0));
        assert_eq!((found.rims.len(), found.faces.len()), (7, 6 * 24));
        assert!(found.outward);
    }

    #[test]
    fn an_o_ring_is_a_whole_torus() {
        let mut points = arc([20.0, 0.0], 3.0, 10.0, 370.0, 24);
        points.pop();
        let way = Way {
            closed: true,
            ..USUAL
        };
        let body = lathe(&points, way).body();
        assert!(body.closed);
        let found = only(&body);
        assert!(close(found.ring_radius, 20.0) && close(found.profile_radius, 3.0));
        assert_eq!((found.sweep, found.profile_sweep), (TAU, TAU));
        assert_eq!((found.rims.len(), found.faces.len()), (24, 24 * 24));
        assert!(found.outward);
        // Each strip is between its own rim and the next, and the last one joins the first.
        for (strip, faces) in found.faces.chunks(24).enumerate() {
            let (low, high) = (&found.rims[strip], &found.rims[(strip + 1) % 24]);
            for &face in faces {
                let mut outer = body.faces[face].outer.iter();
                assert!(outer.all(|point| low.contains(point) || high.contains(point)));
            }
        }
    }

    #[test]
    fn a_bent_bar_is_part_of_a_torus() {
        let mut points = arc([20.0, 0.0], 3.0, 0.0, 360.0, 12);
        points.pop();
        let way = Way {
            around: 6,
            sweep: PI / 2.0,
            closed: true,
            cut: false,
        };
        let mut made = lathe(&points, way);
        let end = |rims: &[Vec<usize>], at: usize| rims.iter().map(|rim| rim[at]).collect();
        let (start, mut last): (Vec<usize>, Vec<usize>) = (end(&made.rims, 0), end(&made.rims, 6));
        last.reverse();
        made.shape.face(&[start]);
        made.shape.face(&[last]);
        // The ends may be hard, as they are where a bar is cut.
        let (low, high) = (made.rims[0][0], made.rims[1][0]);
        made.shape.edge(low, high).soft = false;
        let body = made.body();
        assert!(body.closed);
        let found = only(&body);
        assert!(close(found.sweep, PI / 2.0) && found.profile_sweep == TAU);
        assert_eq!((found.rims.len(), found.rims[0].len()), (12, 7));
        assert_eq!(found.faces.len(), 12 * 6);
    }

    /// The profile of a rod of radius 10 and height 18 whose top rim is rounded by 3.
    fn rod() -> Vec<[f64; 2]> {
        let mut points = vec![[10.0, 0.0]];
        points.extend(arc([7.0, 15.0], 3.0, 0.0, 90.0, 6));
        points
    }

    #[test]
    fn a_rounded_rim_comes_with_the_cylinder_it_shares_a_rim_with() {
        let mut made = lathe(&rod(), USUAL);
        made.cap(0, false);
        made.cap(7, true);
        let body = made.body();
        assert!(body.closed);
        let found = only(&body);
        assert!(close(found.ring_radius, 7.0) && close(found.profile_radius, 3.0));
        assert!(close(found.profile_start, 0.0) || close(found.profile_start, -PI / 2.0));
        assert!(close(found.profile_sweep, PI / 2.0) && found.outward);
        assert_eq!((found.rims.len(), found.faces.len()), (7, 6 * 24));
        // It can't be used without the rim, so it is not among those that stand alone.
        assert!(body.cylinders.is_empty());
        let [beside] = found.beside.as_slice() else {
            panic!("{:?}", found.beside);
        };
        assert!(close(beside.radius, 10.0) && close(beside.height(), 15.0));
        assert_eq!(beside.faces.len(), 24);
        assert!(beside.faces.iter().all(|face| !found.faces.contains(face)));
    }

    #[test]
    fn a_hard_edge_at_the_cylinder_changes_nothing() {
        let made = |hard: bool| {
            let mut made = lathe(&rod(), USUAL);
            made.cap(0, false);
            made.cap(7, true);
            let rim = made.rims[1].clone();
            for (i, &low) in rim.iter().enumerate() {
                made.shape.edge(low, rim[(i + 1) % rim.len()]).soft = !hard;
            }
            made.body()
        };
        let (soft, hard) = (made(false), made(true));
        assert_eq!(soft.turned.len(), 1);
        assert_eq!(soft.turned, hard.turned);
        // It could stand alone there, but no face may be in two surfaces.
        assert!(hard.cylinders.is_empty() && soft.cylinders.is_empty());
    }

    #[test]
    fn a_rod_rounded_at_both_ends_is_one_set() {
        let mut points = arc([7.0, 3.0], 3.0, -90.0, 0.0, 6);
        points.extend(arc([7.0, 15.0], 3.0, 0.0, 90.0, 6));
        let mut made = lathe(&points, USUAL);
        made.cap(0, false);
        made.cap(13, true);
        let body = made.body();
        assert!(body.closed && body.cylinders.is_empty());
        let [one, two] = body.turned.as_slice() else {
            panic!("{:?}", body.turned);
        };
        sound(&body, one);
        sound(&body, two);
        assert_eq!(one.set, two.set);
        assert_eq!(one.beside.len() + two.beside.len(), 1);
    }

    #[test]
    fn a_ring_with_straight_sides_is_found_wherever_the_file_starts() {
        // Two half circles and two straight lines, all the way around.
        let mut points = arc([20.0, 5.0], 2.0, 0.0, 180.0, 8);
        points.extend(arc([20.0, 0.0], 2.0, 180.0, 360.0, 8));
        let way = Way {
            closed: true,
            ..USUAL
        };
        for first in 0..points.len() {
            points.rotate_left(1);
            let body = lathe(&points, way).body();
            assert_eq!(body.turned.len(), 2, "{first}");
            let beside: usize = body.turned.iter().map(|found| found.beside.len()).sum();
            assert_eq!((beside, body.turned[0].set), (2, body.turned[1].set));
            body.turned.iter().for_each(|found| sound(&body, found));
        }
    }

    #[test]
    fn a_rim_beside_a_slope_can_not_take_its_arc() {
        // With a soft crease, the file has one surface go on over the rim.
        let made = |hard: bool| {
            let mut points = rod();
            points[0] = [12.0, 0.0];
            let mut made = lathe(&points, USUAL);
            made.cap(0, false);
            made.cap(7, true);
            let rim = made.rims[1].clone();
            for (i, &low) in rim.iter().enumerate() {
                made.shape.edge(low, rim[(i + 1) % rim.len()]).soft = !hard;
            }
            made
        };
        let body = made(false).body();
        assert!(body.closed);
        assert!(body.turned.is_empty() && body.cylinders.is_empty() && body.cones.is_empty());
        // A hard one parts a true cone from the ring.
        let body = made(true).body();
        assert!(body.closed && body.cones.is_empty());
        let [cone] = only(&body).beside_cones.as_slice() else {
            panic!("{:?}", body.turned);
        };
        assert!(cone.outward && close(cone.widest().1, 12.0) && close(cone.height(), 15.0));
        // One hard side is not enough.
        let mut partly = made(false);
        let (low, high) = (partly.rims[1][4], partly.rims[1][5]);
        partly.shape.edge(low, high).soft = false;
        assert!(partly.body().turned.is_empty());
    }

    /// The profile of a pin of radius 10 at the top, whose side leans out by 15 degrees and goes on
    /// into a rim rounded by 3. The side is `long` along the slope.
    fn tapered(long: f64) -> Vec<[f64; 2]> {
        let rounded = arc([7.0, 15.0], 3.0, 15.0, 90.0, 5);
        let (sin, cos) = 15_f64.to_radians().sin_cos();
        let [x, z] = rounded[0];
        let mut points = vec![[x + long * sin, z - long * cos]];
        points.extend(rounded);
        points
    }

    fn capped(points: &[[f64; 2]]) -> Lathe {
        let mut made = lathe(points, USUAL);
        made.cap(0, false);
        made.cap(points.len() - 1, true);
        made
    }

    #[test]
    fn a_rounded_rim_may_go_on_into_a_taper() {
        let body = capped(&tapered(12.0)).body();
        assert!(body.closed && body.cones.is_empty() && body.cylinders.is_empty());
        let found = only(&body);
        assert!(close(found.ring_radius, 7.0) && close(found.profile_radius, 3.0));
        assert_eq!((found.rims.len(), found.faces.len()), (6, 5 * 24));
        assert!(found.outward && found.beside.is_empty());
        let [cone] = found.beside_cones.as_slice() else {
            panic!("{:?}", found.beside_cones);
        };
        assert!(cone.outward && close(cone.height(), 12.0 * 15_f64.to_radians().cos()));
        assert_eq!((cone.faces.len(), cone.shared), (24, [false; 2]));
        assert!(cone.faces.iter().all(|face| !found.faces.contains(face)));
        // Both have the same corners on the rim between them.
        let corners: Vec<Point> = found.rims.iter().flatten().copied().collect();
        let ends = cone.rims.iter().flatten();
        assert_eq!(ends.filter(|point| corners.contains(point)).count(), 24);
    }

    #[test]
    fn a_taper_that_misses_the_direction_of_the_rim_stays_faceted() {
        // Half a degree off, over a soft edge.
        let mut points = tapered(12.0);
        points[0][0] += 0.1;
        let body = capped(&points).body();
        assert!(body.closed);
        assert!(body.turned.is_empty() && body.cones.is_empty());
        // And so do two tapers with a soft crease, though one of them goes on into the rim.
        let mut points = tapered(12.0);
        let [x, z] = points[0];
        points.insert(0, [x + 5.0, z - 8.0]);
        let body = capped(&points).body();
        assert!(body.closed);
        assert!(body.turned.is_empty() && body.cones.is_empty());
    }

    #[test]
    fn a_rounded_plumb_bob_has_a_cone_with_its_tip() {
        // The cone opens by 45 degrees to each side, and the arc starts in that direction.
        let half = 45_f64.to_radians().sin();
        let center = [(14.0 - 3.0) * half, (14.0 + 3.0) * half];
        let mut points = vec![[0.0; 2]];
        points.extend(arc(center, 3.0, -45.0, 90.0, 9));
        let mut made = lathe(&points, USUAL);
        made.cap(points.len() - 1, true);
        let body = made.body();
        assert!(body.closed && body.cones.is_empty());
        let found = only(&body);
        let [cone] = found.beside_cones.as_slice() else {
            panic!("{:?}", found.beside_cones);
        };
        assert!(cone.radii.contains(&0.0) && close(cone.height(), 14.0 * half));
        assert_eq!((cone.faces.len(), found.faces.len()), (24, 9 * 24));
    }

    #[test]
    fn a_ring_with_slanted_sides_is_found_wherever_the_file_starts() {
        // As the ring with straight sides below, but turned by 30 degrees in its own plane.
        let mut points = arc([20.0, 5.0], 2.0, 0.0, 180.0, 8);
        points.extend(arc([20.0, 0.0], 2.0, 180.0, 360.0, 8));
        let (sin, cos) = 30_f64.to_radians().sin_cos();
        for point in &mut points {
            let [x, z] = [point[0] - 20.0, point[1]];
            *point = [20.0 + x * cos - z * sin, x * sin + z * cos];
        }
        let way = Way {
            closed: true,
            ..USUAL
        };
        for first in 0..points.len() {
            points.rotate_left(1);
            let body = lathe(&points, way).body();
            assert_eq!(body.turned.len(), 2, "{first}");
            let beside = body.turned.iter().map(|found| found.beside_cones.len());
            assert_eq!(beside.sum::<usize>(), 2, "{first}");
            assert!(body.cones.is_empty());
            assert_eq!(body.turned[0].set, body.turned[1].set);
            body.turned.iter().for_each(|found| sound(&body, found));
        }
    }

    /// A slice of a ball of radius 10, from the angle `from` of the profile up to the pole, that goes
    /// `sweep` radians around.
    fn slice(from: f64, steps: usize, sweep: f64) -> Lathe {
        let way = Way {
            around: (sweep / (PI / 12.0)).round() as usize,
            sweep,
            ..USUAL
        };
        let mut made = lathe(&arc([0.0; 2], 10.0, from, 90.0, steps), way);
        let mut start: Vec<usize> = made.rims.iter().map(|rim| rim[0]).collect();
        let mut end: Vec<usize> = made.rims.iter().map(|rim| rim[rim.len() - 1]).collect();
        if made.rims[0].len() > 1 {
            let center = made.shape.corner([0.0; 3]);
            let mut bottom: Vec<usize> = made.rims[0].iter().rev().copied().collect();
            bottom.push(center);
            made.shape.face(&[bottom]);
            start.push(center);
            end.push(center);
        }
        end.reverse();
        made.shape.face(&[start]);
        made.shape.face(&[end]);
        made
    }

    #[test]
    fn slices_of_a_ball_may_meet_at_its_axis() {
        // Whole slices from pole to pole, one of them all but a slice, and an eighth of the ball.
        for (from, steps, sweep) in [
            (-90.0, 12, PI / 2.0),
            (-90.0, 12, 1.5 * PI),
            (0.0, 6, PI / 2.0),
        ] {
            let body = slice(from, steps, sweep).body();
            assert!(body.closed);
            let found = only(&body);
            assert_eq!(found.ring_radius, 0.0);
            assert!(close(found.sweep, sweep) && close(found.profile_radius, 10.0));
            assert_eq!(found.rims.len(), steps + 1);
            assert!(found.outward);
        }
    }

    #[test]
    fn eggs_and_cones_are_none() {
        let egg = |from: f64, to: f64, steps: usize| -> Vec<[f64; 2]> {
            let points = arc([0.0; 2], 10.0, from, to, steps).into_iter();
            points.map(|[x, z]| [x, z * 1.3]).collect()
        };
        let body = lathe(&egg(-90.0, 90.0, 12), USUAL).body();
        assert!(body.closed && body.turned.is_empty());
        // These four rims are on one circle, as the four corners of any such belt are.
        for scale in [1.3, 0.8] {
            let points = arc([0.0; 2], 10.0, -45.0, 45.0, 3).into_iter();
            let points: Vec<_> = points.map(|[x, z]| [x, z * scale]).collect();
            let mut belt = lathe(&points, USUAL);
            belt.cap(0, false);
            belt.cap(3, true);
            assert!(belt.body().turned.is_empty());
        }
        let points: Vec<_> = (0..5)
            .map(|i| [10.0 - f64::from(i), 4.0 * f64::from(i)])
            .collect();
        let mut cone = lathe(&points, USUAL);
        cone.cap(0, false);
        cone.cap(4, true);
        let body = cone.body();
        assert!(body.closed && body.turned.is_empty());
    }

    #[test]
    fn a_missing_or_holed_facet_keeps_the_ball_faceted() {
        // The strip next to the pole, and one in the middle.
        for face in [0, 6 * 24 + 5] {
            let mut made = ball(10.0);
            made.shape.definition.faces.remove(&face);
            let body = made.body();
            assert!(!body.closed && body.turned.is_empty());
        }
        let mut made = ball(10.0);
        let id = 6 * 24 + 5;
        let around = made.shape.definition.faces[&id].loops[0].clone();
        let corners: Vec<Point> = around
            .iter()
            .map(|used| {
                let edge = &made.shape.definition.edges[&used.edge_id];
                let id = if used.orientation < 0 {
                    edge.v2_id
                } else {
                    edge.v1_id
                };
                let vertex = &made.shape.definition.vertices[&id];
                [vertex.x, vertex.y, vertex.z].map(|value| value * MM_PER_INCH)
            })
            .collect();
        let middle = corners.iter().copied().fold([0.0; 3], plus);
        let middle = middle.map(|value| value / 4.0);
        let hole: Vec<usize> = corners
            .iter()
            .rev()
            .map(|&corner| {
                let half = plus(corner, middle).map(|value| value / 2.0);
                made.shape.corner(half)
            })
            .collect();
        // The new face is there only for its loop.
        made.shape.face(&[hole]);
        let last = *made.shape.definition.faces.keys().next_back().unwrap();
        let hole = made.shape.definition.faces.remove(&last).unwrap();
        let holed = made.shape.definition.faces.get_mut(&id).unwrap();
        holed.loops.extend(hole.loops);
        assert!(made.body().turned.is_empty());
    }

    #[test]
    fn three_rims_are_enough_only_with_an_arc_across_them() {
        let made = || {
            let mut made = lathe(&arc([0.0; 2], 10.0, 0.0, 30.0, 2), USUAL);
            made.cap(0, false);
            made.cap(2, true);
            made
        };
        let body = made().body();
        assert!(body.closed && body.turned.is_empty());
        let mut stated = made();
        stated.profile_arcs((0, 2), [0.0; 2]);
        let body = stated.body();
        let found = only(&body);
        assert!(found.profile_from_file && close(found.profile_radius, 10.0));
    }

    #[test]
    fn hard_edges_and_coarse_steps_stay_flat() {
        let mut hard = ball(10.0);
        let (low, high) = (hard.rims[4][2], hard.rims[5][2]);
        hard.shape.edge(low, high).soft = false;
        assert!(hard.body().turned.is_empty());
        let around = Way {
            around: 10,
            ..USUAL
        };
        let points = arc([0.0; 2], 10.0, -90.0, 90.0, 12);
        assert!(lathe(&points, around).body().turned.is_empty());
        let points = arc([0.0; 2], 10.0, -90.0, 90.0, 5);
        assert!(lathe(&points, USUAL).body().turned.is_empty());
    }

    #[test]
    fn a_hard_rim_parts_a_ball_into_two_that_go_together() {
        let mut made = ball(10.0);
        let (low, high) = (made.rims[6][2], made.rims[6][3]);
        made.shape.edge(low, high).soft = false;
        let body = made.body();
        let [one, two] = body.turned.as_slice() else {
            panic!("{:?}", body.turned);
        };
        sound(&body, one);
        sound(&body, two);
        assert_eq!((one.set, one.faces.len()), (two.set, two.faces.len()));
        assert!(close(one.profile_sweep, PI / 2.0));
    }

    #[test]
    fn facets_cut_along_a_diagonal_are_the_same_ball() {
        let way = Way { cut: true, ..USUAL };
        // The two triangles of a facet are in one plane, and come as one face.
        let body = lathe(&arc([0.0; 2], 10.0, -90.0, 90.0, 12), way).body();
        assert_eq!(only(&body).faces.len(), 12 * 24);
        // On a large ball, corners can be off by enough to keep them apart, and still be near.
        let mut made = lathe(&arc([0.0; 2], 2000.0, -90.0, 90.0, 12), way);
        for (level, rim) in made
            .rims
            .iter()
            .enumerate()
            .filter(|(_, rim)| rim.len() > 1)
        {
            for (i, &corner) in rim.iter().enumerate() {
                let id = corner as EntityId + 1;
                let vertex = made.shape.definition.vertices.get_mut(&id).unwrap();
                let off = if (level + i) % 2 == 0 { 2e-4 } else { -2e-4 };
                vertex.z += off / MM_PER_INCH;
            }
        }
        let body = made.body();
        assert!(body.closed);
        let found = only_near(&body);
        assert_eq!(found.faces.len(), body.faces.len());
        assert!(found.faces.len() > 12 * 24);
        let different: HashSet<_> = found.faces.iter().collect();
        assert_eq!(different.len(), found.faces.len());
    }

    /// The only surface of a body whose corners are less exact than [`only`] wants.
    fn only_near(body: &Body) -> &Turned {
        let [found] = body.turned.as_slice() else {
            panic!("{:?}", body.turned);
        };
        assert!((found.profile_radius - 2000.0).abs() < 1e-2);
        found
    }

    /// Has every face so far look the other way.
    fn turn_over(shape: &mut Shape) {
        for face in shape.definition.faces.values_mut() {
            for around in &mut face.loops {
                around.reverse();
                around.iter_mut().for_each(|used| used.orientation *= -1);
            }
        }
    }

    #[test]
    fn a_hollow_shaped_as_a_ball_looks_inward() {
        let mut made = ball(10.0);
        turn_over(&mut made.shape);
        let corners: Vec<usize> = (0..8)
            .map(|i| {
                let at = |bit: usize| if i & bit == 0 { -20.0 } else { 20.0 };
                made.shape.corner([at(1), at(2), at(4)])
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
            made.shape.face(&[face.map(|i| corners[i]).to_vec()]);
        }
        let body = made.body();
        assert_eq!((body.faces.len(), body.cavities.len()), (6, 1));
        let found = only(&body);
        assert!(!found.outward);
        assert!(found.faces.iter().all(|&face| face >= 6));
    }

    #[test]
    fn a_hollow_ball_needs_a_wall_thicker_than_the_gap() {
        let hollow = |inner: f64| {
            let mut made = ball(inner);
            turn_over(&mut made.shape);
            made.add(&arc([0.0; 2], 10.0, -90.0, 90.0, 12), USUAL);
            made.body()
        };
        let thick = hollow(8.0);
        assert_eq!((thick.cavities.len(), thick.turned.len()), (1, 2));
        assert_ne!(thick.turned[0].set, thick.turned[1].set);
        assert_ne!(thick.turned[0].outward, thick.turned[1].outward);
        let thin = hollow(9.9);
        assert_eq!((thin.cavities.len(), thin.turned.len()), (1, 0));
    }

    /// A document with one copy of the shape for each scale along the three axes.
    fn placed(made: Lathe, scales: &[[f64; 3]]) -> Document {
        let mut doc = made.shape.read(true);
        doc.root = None;
        for &[x, y, z] in scales {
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
        doc.with_rigid_placements(&Limits::default()).unwrap()
    }

    #[test]
    fn scaled_copies_keep_only_what_is_still_round() {
        let rounded = || {
            let mut made = lathe(&rod(), USUAL);
            made.cap(0, false);
            made.cap(7, true);
            made
        };
        let scales = [
            [1.0, 1.0, 1.0],
            [-1.0, 1.0, 1.0],
            [2.0, 2.0, 2.0],
            [-2.0, 2.0, 2.0],
            [1.0, 1.0, 3.0],
            [2.0, 1.0, 1.0],
        ];
        let doc = placed(rounded(), &scales);
        let body = |i: usize| &doc.parts[doc.instances[i].part].bodies[0];
        // A mirrored copy shares its part, and the placement mirrors it.
        assert_eq!(doc.instances[0].part, doc.instances[1].part);
        assert_eq!(doc.instances[2].part, doc.instances[3].part);
        for (copy, size) in [(1, 1.0), (3, 2.0)] {
            let found = only(body(copy));
            assert!(close(found.ring_radius, 7.0 * size));
            assert!(close(found.profile_radius, 3.0 * size));
            assert!(close(found.beside[0].radius, 10.0 * size));
            assert!(close(length(found.start), 1.0) && close(length(found.axis), 1.0));
        }
        for copy in [4, 5] {
            assert!(body(copy).turned.is_empty() && body(copy).cylinders.is_empty());
            assert_eq!(body(copy).faces.len(), body(0).faces.len());
        }
    }

    #[test]
    fn scaled_copies_keep_a_cone_with_its_rim_and_a_barrel() {
        let scales = [
            [2.0, 2.0, 2.0],
            [-2.0, 2.0, 2.0],
            [1.0, 1.0, 3.0],
            [2.0, 1.0, 1.0],
        ];
        let doc = placed(capped(&tapered(12.0)), &scales);
        let body = |i: usize| &doc.parts[doc.instances[i].part].bodies[0];
        let long = 12.0 * 15_f64.to_radians().cos();
        for copy in [0, 1] {
            let found = only(body(copy));
            let cone = &found.beside_cones[0];
            assert!(close(found.ring_radius, 14.0) && close(cone.height(), 2.0 * long));
            assert!(body(copy).cones.is_empty());
        }
        // A cone scaled along its axis is still one, but it can't be used without the rim.
        for copy in [2, 3] {
            assert!(body(copy).turned.is_empty() && body(copy).cones.is_empty());
        }
        let barrel = capped(&arc([-20.0, 0.0], 30.0, -30.0, 30.0, 6));
        let doc = placed(barrel, &scales);
        let found = only(&doc.parts[doc.instances[1].part].bodies[0]);
        assert!(close(found.ring_radius, -40.0) && close(found.profile_radius, 60.0));
    }

    #[test]
    fn a_set_is_kept_whole_or_not_at_all() {
        let mut points = arc([7.0, 3.0], 3.0, -90.0, 0.0, 6);
        points.extend(arc([7.0, 15.0], 3.0, 0.0, 90.0, 6));
        let mut made = lathe(&points, USUAL);
        made.cap(0, false);
        made.cap(13, true);
        let turned = made.body().turned;
        let lost = turned[1].faces[0];
        let kept = whole_sets(&turned, |found| {
            found.moved(|face| (face != lost).then_some(face + 1))
        });
        assert!(kept.is_empty());
        let kept = whole_sets(&turned, |found| found.moved(|face| Some(face + 1)));
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[1].faces[0], lost + 1);
    }

    #[test]
    fn a_line_through_the_gap_is_seen_and_one_beside_it_is_not() {
        let body = ball(10.0).body();
        let found = only(&body);
        let gap = found.gap();
        assert!(gap > 0.0 && gap < 0.2);
        let clear = |p, q| found.clear_of((p, q), gap, &mut 0);
        assert!(clear([0.0; 3], [5.0, 5.0, 5.0]));
        assert!(clear([20.0, -50.0, 0.0], [20.0, 50.0, 0.0]));
        assert!(!clear([10.0, -50.0, 0.0], [10.0, 50.0, 0.0]));
        assert!(!clear([0.0; 3], [50.0, 1.0, 2.0]));
        // On the axis there is nothing but the poles.
        assert!(clear([0.0, 0.0, -10.0], [0.0, 0.0, 10.0]));
        assert!(clear([0.0, 0.0, 10.0], [0.0, 0.0, 30.0]));
        assert!(!clear([0.0, 0.0, -10.0], [0.0, 0.0, 10.1]));
        // Not when there is no work left.
        let mut spent = usize::MAX;
        assert!(!found.clear_of(([0.0; 3], [1.0; 3]), gap, &mut spent));
    }
}
