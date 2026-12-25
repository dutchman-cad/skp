//! Bodies that are outlines pushed along one direction, in one or more levels. The file has no such
//! history, but the faces of a closed body say it exactly. Nothing is fitted, and the faces stay as
//! they are.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

use openskp::{Definition, EntityId};

use crate::cylinders::{circle, covers, ANGLE, LEAST_TURN, MOST_TURN, NEAR};
use crate::flat::{direction, full_size, limit};
use crate::loops::{self, inside, Check, MOST_COMPARED, SHORT};
use crate::map::{area_vector, cross, dot, length, minus, Bounded, Groups, Side};
use crate::Point;

/// The most levels a body may have.
const MOST_LEVELS: usize = 50;

/// Bounds the steps for a whole file. Past it, the rest of the bodies have no slabs, and count as
/// unchecked.
const MOST_WORK: usize = 200_000_000;

/// What a corner of an outline costs beside a step, as each one is kept in memory.
const CORNER: usize = 32;

/// Faces across the axis whose heights are this near, in millimeters, are at one height.
const ONE_HEIGHT: f64 = 0.001;

/// How far a corner may be from the line between its neighbors to be left out, in millimeters.
const STRAIGHT: f64 = 1e-5;

/// A corner this near to the height of its outline, in millimeters, stays as the file has it.
const AT_HEIGHT: f64 = 1e-6;

/// How far the faces may be off the levels on average, in millimeters, and beside the whole.
const OFF: f64 = 1e-4;

/// How near an axis of the part must be to be taken as the direction, in radians.
const SNAP: f64 = 1e-9;

/// The most arcs of the file looked at for one side of an outline: one below it, one above it, and
/// some to spare.
const MOST_ARCS: usize = 4;

type Flat = [f64; 2];

/// A closed body as outlines pushed along one direction. Together, the levels fill the body: their
/// volumes add up to its volume, and each of its faces is part of a side or a cap of them.
///
/// Often more than one direction would do. The one with the fewest levels is taken, and among those
/// the one with the longest edge along it. A box has one level along its longest side.
#[derive(Debug, Clone, PartialEq)]
pub struct Slabs {
    /// Unit vector along which the levels are stacked. Its last coordinate that isn't zero is
    /// positive.
    pub axis: Point,
    /// The levels from the lowest up, each starting where the one before ends. There are 50 at
    /// most, and one for a plain extrusion.
    pub levels: Vec<Slab>,
}

/// The part of a body between two heights, where its outlines stay the same.
#[derive(Debug, Clone, PartialEq)]
pub struct Slab {
    /// Where the level starts and ends along [`Slabs::axis`], in millimeters from the origin of
    /// the part.
    pub from: f64,
    pub to: f64,
    /// The outlines of the level, which don't touch. One may lie in a hole of another.
    pub outlines: Vec<Outline>,
}

/// One closed outline of a level, with its holes.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    /// The corners at the height [`Slab::from`], counterclockwise about [`Slabs::axis`]. They are
    /// the file's own, moved along the axis where the file has them at another height.
    pub outer: Vec<Point>,
    /// Likewise, each running clockwise.
    pub holes: Vec<Vec<Point>>,
    /// Which corners lie on an arc the file states. All arcs of a body can take the place of
    /// their straight sides together, without the outlines of a level touching. Using only some of
    /// them may not be sound. A wall that goes on through several levels is on an arc in all of
    /// them or in none, so that no ledge comes between two levels.
    pub arcs: Vec<OutlineArc>,
}

/// Corners of an [`Outline`] that the file states to be on one arc.
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineArc {
    /// Which ring the corners are in: 0 is [`Outline::outer`], and 1 the first of
    /// [`Outline::holes`].
    pub ring: usize,
    /// The first corner on the arc.
    pub first: usize,
    /// How many corners are on it, going on from the start of the ring after its end. A full
    /// circle has every corner of its ring, and its last side leads back to the first corner.
    pub count: usize,
    /// The center, at the height [`Slab::from`].
    pub center: Point,
    pub radius: f64,
    /// The angle from the first corner to the last, in radians, above zero when it is
    /// counterclockwise about [`Slabs::axis`]. A full circle has 2 pi or -2 pi.
    pub sweep: f64,
}

impl Outline {
    fn rings(&self) -> impl Iterator<Item = &Vec<Point>> {
        std::iter::once(&self.outer).chain(&self.holes)
    }

    /// The rings with the lines that touch each arc at the corners in place of its sides. The true
    /// arc is between the two, so where neither touches anything, the arcs don't.
    fn bulged(&self) -> Vec<Vec<Point>> {
        let mut on: Vec<Vec<&OutlineArc>> = vec![Vec::new(); 1 + self.holes.len()];
        for arc in &self.arcs {
            if let Some(on) = on.get_mut(arc.ring) {
                on.push(arc);
            }
        }
        let rings = self.rings().zip(on);
        rings.map(|(ring, arcs)| bulged(ring, &arcs)).collect()
    }
}

impl OutlineArc {
    /// How many sides of its ring are on it.
    fn sides(&self) -> usize {
        let full = self.sweep.abs() == TAU;
        self.count.saturating_sub(usize::from(!full))
    }
}

impl Slabs {
    /// The levels moved by the linear map `apply`, which must not mirror. `Invalid` when the
    /// outlines are then not across the axis, or come to touch, and `Unchecked` when `left`, which
    /// bounds the comparing, is not enough to tell. Arcs that are no longer round, or come to touch
    /// something, are left out.
    pub(crate) fn transformed(
        &self,
        apply: impl Fn(Point) -> Point,
        left: &Cell<usize>,
    ) -> Result<Slabs, Check> {
        let view = View::along(self.axis);
        let (x, y, up) = (apply(view.x), apply(view.y), apply(self.axis));
        let (size, along) = (length(x), length(up));
        let square = |a: Point, b: Point| dot(a, b).abs() <= NEAR * length(a) * length(b);
        let upright = square(x, up) && square(y, up);
        if !upright || size <= 0.0 || along <= 0.0 || !(size + along).is_finite() {
            return Err(Check::Invalid);
        }
        let round = square(x, y) && (length(y) - size).abs() <= NEAR * size;
        let moved = |ring: &Vec<Point>| ring.iter().map(|&p| apply(p)).collect::<Vec<_>>();
        let outline = |outline: &Outline| Outline {
            outer: moved(&outline.outer),
            holes: outline.holes.iter().map(moved).collect(),
            arcs: outline
                .arcs
                .iter()
                .filter(|_| round)
                .map(|arc| OutlineArc {
                    center: apply(arc.center),
                    radius: arc.radius * size,
                    ..*arc
                })
                .collect(),
        };
        let levels = self.levels.iter().map(|level| Slab {
            from: level.from * along,
            to: level.to * along,
            outlines: level.outlines.iter().map(outline).collect(),
        });
        let mut out = Slabs {
            axis: up.map(|value| value / along),
            levels: levels.collect(),
        };
        let mut fit = true;
        for level in &out.levels {
            if level.to - level.from < SHORT {
                return Err(Check::Invalid);
            }
            let rings = level.outlines.iter().flat_map(Outline::rings);
            let rings: Vec<&[Point]> = rings.map(Vec::as_slice).collect();
            match loops::apart(&rings, SHORT, left) {
                Check::Valid => {}
                check => return Err(check),
            }
            if !fit || level.outlines.iter().all(|outline| outline.arcs.is_empty()) {
                continue;
            }
            // At a smaller size, an arc can come too near to a side that the outline is clear of.
            let around: Vec<Vec<Point>> = level.outlines.iter().flat_map(Outline::bulged).collect();
            let around: Vec<&[Point]> = around.iter().map(Vec::as_slice).collect();
            match loops::apart(&around, SHORT, left) {
                Check::Valid => {}
                Check::Invalid => fit = false,
                Check::Unchecked => return Err(Check::Unchecked),
            }
        }
        if !fit {
            // Some walls on them can go on in the other levels.
            let outlines = out.levels.iter_mut().flat_map(|level| &mut level.outlines);
            outlines.for_each(|outline| outline.arcs.clear());
        }
        Ok(out)
    }

    /// About how much memory a copy takes.
    pub(crate) fn bytes(&self) -> usize {
        let outlines = self.levels.iter().flat_map(|level| &level.outlines);
        let outlines = outlines.map(|outline| {
            let rings = outline
                .rings()
                .map(|ring| 64 + size_of_val(ring.as_slice()));
            size_of::<Outline>() + size_of_val(outline.arcs.as_slice()) + rings.sum::<usize>()
        });
        size_of_val(self.levels.as_slice()) + outlines.sum::<usize>()
    }
}

/// What is left of the limits for a whole file.
pub(crate) struct Work {
    steps: usize,
    compare: Cell<usize>,
    /// Some answer about the body at hand is only that there was not enough left to tell.
    ran_out: Cell<bool>,
    /// The bodies without slabs for that reason.
    unchecked: usize,
}

impl Work {
    pub(crate) fn new() -> Self {
        Work {
            steps: 0,
            compare: Cell::new(MOST_COMPARED),
            ran_out: Cell::new(false),
            unchecked: 0,
        }
    }

    /// With only so much left.
    #[cfg(test)]
    pub(crate) fn with(steps: usize, compare: usize) -> Self {
        Work {
            steps: MOST_WORK - steps,
            compare: Cell::new(compare),
            ..Work::new()
        }
    }

    /// How many bodies may be made of slabs, but were not looked at to the end.
    pub(crate) fn unchecked(&self) -> usize {
        self.unchecked
    }

    fn spend(&mut self, steps: usize) -> Option<()> {
        self.steps = self.steps.saturating_add(steps);
        if self.steps > MOST_WORK {
            self.ran_out.set(true);
            return None;
        }
        Some(())
    }

    /// Whether these rings are known to stay clear of themselves and of one another.
    fn clear(&self, rings: &[Vec<Point>]) -> bool {
        let rings: Vec<&[Point]> = rings.iter().map(Vec::as_slice).collect();
        let check = loops::apart(&rings, SHORT, &self.compare);
        if check == Check::Unchecked {
            self.ran_out.set(true);
        }
        check == Check::Valid
    }
}

/// The levels of a closed body without cavities, whose faces look outward, or nothing when it is
/// not surely made of any. One that was not looked at to the end is counted, and has none: a
/// direction with fewer levels, or an arc, could have been missed.
pub(crate) fn find(definition: &Definition, faces: &[Bounded], work: &mut Work) -> Option<Slabs> {
    work.ran_out.set(false);
    let found = best(definition, faces, work);
    if work.ran_out.get() {
        work.unchecked += 1;
        return None;
    }
    found
}

fn best(definition: &Definition, faces: &[Bounded], work: &mut Work) -> Option<Slabs> {
    let sides = faces.iter().map(|face| face.edges.len());
    work.spend(sides.sum())?;
    let areas: Vec<Point> = faces.iter().map(|f| area_vector(&f.face.outer)).collect();
    let mut best: Option<Found> = None;
    for axis in axes(&areas) {
        let found = levels(definition, faces, &areas, View::along(axis), work);
        if work.ran_out.get() {
            return None;
        }
        let Some(found) = found else {
            continue;
        };
        let better = best.as_ref().is_none_or(|best| {
            let (one, two) = (found.slabs.levels.len(), best.slabs.levels.len());
            one < two || (one == two && found.longest > best.longest * (1.0 + SNAP))
        });
        if better {
            best = Some(found);
        }
    }
    best.map(|found| found.slabs)
}

struct Found {
    slabs: Slabs,
    /// The longest edge along the axis.
    longest: f64,
}

/// The directions along which every face may be parallel or perpendicular. There are three at most:
/// a closed body has faces across its direction, so that is the normal of some face. Take any two
/// faces that are not parallel. The direction is the normal of one of them, or it is across both.
fn axes(areas: &[Point]) -> Vec<Point> {
    let largest = areas
        .iter()
        .max_by(|a, b| length(**a).total_cmp(&length(**b)));
    let Some(first) = largest.map(|&area| direction(area)) else {
        return Vec::new();
    };
    let aside = |area: Point| length(cross(direction(area), first));
    let second = areas
        .iter()
        .max_by(|a, b| aside(**a).total_cmp(&aside(**b)));
    let second = second.map_or(first, |&area| direction(area));
    let mut out: Vec<Point> = Vec::new();
    for toward in [first, second, direction(cross(first, second))] {
        // The largest face that looks this way gives the steadiest direction.
        let along = areas
            .iter()
            .filter(|&&area| length(cross(direction(area), toward)) < 0.01)
            .max_by(|a, b| length(**a).total_cmp(&length(**b)));
        let Some(axis) = along.map(|&area| tidy(direction(area))) else {
            continue;
        };
        if out.iter().all(|&known| length(cross(known, axis)) > ANGLE) {
            out.push(axis);
        }
    }
    // So that the order of the faces does not decide between equals.
    out.sort_by(|[_, a, b], [_, c, d]| d.total_cmp(b).then(c.total_cmp(a)));
    out
}

/// The same direction or the opposite one, with its last coordinate that isn't zero positive, and
/// exactly along an axis of the part when it is only off by rounding.
fn tidy(axis: Point) -> Point {
    let last = axis.iter().rev().find(|value| value.abs() > ANGLE);
    let sign = last.map_or(1.0, |value| value.signum());
    let axis = axis.map(|value| value * sign);
    // Adding zero makes the two zeros one.
    let whole = axis.map(|value| value.round() + 0.0);
    if length(minus(whole, axis)) <= SNAP {
        whole
    } else {
        axis
    }
}

/// The part as seen along a direction.
struct View {
    axis: Point,
    /// Two directions across the axis, which run counterclockwise about it.
    x: Point,
    y: Point,
}

impl View {
    fn along(axis: Point) -> View {
        let [a, b, _] = axis;
        let aside = if a.abs() < 0.6 {
            [1.0, 0.0, 0.0]
        } else if b.abs() < 0.6 {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let y = direction(cross(axis, aside));
        View {
            axis,
            x: cross(y, axis),
            y,
        }
    }

    fn height(&self, point: Point) -> f64 {
        dot(point, self.axis)
    }

    fn flat(&self, point: Point) -> Flat {
        [dot(point, self.x), dot(point, self.y)]
    }

    /// The point moved along the axis to a height.
    fn at(&self, point: Point, height: f64) -> Point {
        let off = height - self.height(point);
        if off.abs() <= AT_HEIGHT {
            return point;
        }
        ahead(point, self.axis, off)
    }

    /// Whether an edge runs along the axis.
    fn upright(&self, from: Point, to: Point) -> bool {
        let aside = distance(self.flat(from), self.flat(to));
        let rise = (self.height(to) - self.height(from)).abs();
        aside <= limit(length(minus(to, from))) && rise > aside
    }

    /// Where an edge passes the height `at`, whether it goes up there, and the corner it makes in
    /// an outline at the height `from`. Nothing when it doesn't pass it. `wall` is the place of the
    /// wall it is an edge of.
    fn crossing(&self, side: &Side, wall: usize, (from, at): (f64, f64)) -> Option<Crossing> {
        let (a, b) = (self.height(side.from.1), self.height(side.to.1));
        let rising = b > at;
        if (a > at) == rising {
            return None;
        }
        let (low, high) = (a.min(b), a.max(b));
        let (base, tip) = if rising {
            (side.from.1, side.to.1)
        } else {
            (side.to.1, side.from.1)
        };
        let there = ahead(base, minus(tip, base), (at - low) / (high - low));
        let upright = self.upright(base, tip);
        let corner = self.at(if upright { base } else { there }, from);
        Some(Crossing {
            there,
            rising,
            node: Node {
                wall,
                edge: side.edge,
                at: corner,
                flat: self.flat(corner),
                upright,
                arcs: Vec::new(),
            },
        })
    }
}

struct Crossing {
    there: Point,
    rising: bool,
    node: Node,
}

/// A corner of an outline, and the side that starts there.
struct Node {
    /// The place of the wall that the side is on.
    wall: usize,
    /// The edge that passes through the level here.
    edge: EntityId,
    at: Point,
    flat: Flat,
    /// The edge runs along the axis, so that this is a corner of the file.
    upright: bool,
    /// The file's arcs that the side is a straight piece of.
    arcs: Vec<EntityId>,
}

/// A face along the axis.
struct Wall<'a> {
    face: &'a Bounded,
    /// Across the axis, with the body on the left.
    toward: Point,
    low: f64,
    high: f64,
    /// The edges across the axis that are on an arc, by their ends.
    chords: Vec<(EntityId, Flat, Flat)>,
}

fn ahead([a, b, c]: Point, [x, y, z]: Point, by: f64) -> Point {
    [a + x * by, b + y * by, c + z * by]
}

fn away([a, b]: Flat, [x, y]: Flat) -> Flat {
    [x - a, y - b]
}

fn distance(a: Flat, b: Flat) -> f64 {
    let [x, y] = away(a, b);
    x.hypot(y)
}

/// The angle from `u` to `v`, counterclockwise.
fn turn([a, b]: Flat, [x, y]: Flat) -> f64 {
    (a * y - b * x).atan2(a * x + b * y)
}

/// The area of a ring, below zero when it runs clockwise.
fn area(ring: &[Flat]) -> f64 {
    let Some(&base) = ring.first() else {
        return 0.0;
    };
    let pairs = ring.iter().zip(ring.iter().skip(1));
    let twice = pairs.map(|(&a, &b)| {
        let ([a, b], [x, y]) = (away(base, a), away(base, b));
        a * y - b * x
    });
    twice.sum::<f64>() / 2.0
}

/// The levels of a body along one direction, or nothing when some face is slanted to it, or the
/// levels don't add up to the body.
fn levels(
    definition: &Definition,
    faces: &[Bounded],
    areas: &[Point],
    view: View,
    work: &mut Work,
) -> Option<Found> {
    let mut walls: Vec<Wall> = Vec::new();
    let mut caps: Vec<(f64, f64)> = Vec::new();
    let mut most = 0.0_f64;
    for (face, &area) in faces.iter().zip(areas) {
        work.spend(face.edges.len())?;
        let normal = direction(area);
        let along = dot(normal, view.axis).abs();
        let heights = face.loops().flatten().map(|&point| view.height(point));
        let start = (f64::INFINITY, f64::NEG_INFINITY);
        let (low, high) = heights.fold(start, |(low, high), h| (low.min(h), high.max(h)));
        let allowed = limit(full_size(&face.face));
        most = most.max(allowed);
        let across = along > 0.5;
        // How far corners are from a plane that is exactly across the axis, or along it.
        let off = (high - low) * if across { 1.0 } else { along };
        let near = off <= allowed;
        if !near {
            return None;
        }
        if across {
            caps.push((low, high));
            continue;
        }
        let chords = face.edges.iter().filter_map(|side| {
            let curve = definition.edges.get(&side.edge)?.curve_id?;
            let (from, to) = (side.from.1, side.to.1);
            let stated = definition.arcs.contains_key(&curve) && !view.upright(from, to);
            stated.then(|| (curve, view.flat(from), view.flat(to)))
        });
        walls.push(Wall {
            face,
            toward: cross(view.axis, normal),
            low,
            high,
            chords: chords.collect(),
        });
    }
    let longest = longest_edge(faces, areas, &view)?;

    // The heights of the faces across the axis, as the lowest and highest corner at each.
    caps.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut heights: Vec<(f64, f64)> = Vec::new();
    for (low, high) in caps {
        match heights.last_mut() {
            Some(last) if low <= last.1 + ONE_HEIGHT => last.1 = last.1.max(high),
            _ => heights.push((low, high)),
        }
    }
    let few = (2..=MOST_LEVELS + 1).contains(&heights.len());
    if !few || heights.iter().any(|(low, high)| high - low > most) {
        return None;
    }
    // A face along the axis that is all at one height would be part of no level.
    let flat = |wall: &Wall| {
        let mut within = heights.iter();
        within.any(|&(low, high)| wall.low >= low && wall.high <= high)
    };
    if walls.iter().any(flat) {
        return None;
    }

    // Every change of the outline has a face across the axis there, so no two neighboring levels
    // are the same, and there is nothing to join.
    let middle = |(low, high): (f64, f64)| low + (high - low) / 2.0;
    let mut strips = strips(&walls, &view, work)?;
    let mut levels = Vec::with_capacity(heights.len());
    let (mut rounds, mut straight) = (Vec::with_capacity(heights.len()), Vec::new());
    let (mut volume, mut around) = (0.0_f64, 0.0_f64);
    for pair in heights.windows(2) {
        let &[low, high] = pair else {
            return None;
        };
        let (from, to) = (middle(low), middle(high));
        let level = level(
            definition,
            &view,
            &walls,
            (from, middle((low.1, high.0))),
            &mut strips,
            work,
        )?;
        volume += level.area * (to - from);
        around += level.around * (to - from);
        levels.push(Slab {
            from,
            to,
            outlines: level.outlines,
        });
        rounds.push(level.rounds);
        straight.extend(level.straight);
    }

    let sides: f64 = walls.iter().map(|wall| whole_area(wall.face)).sum();
    let surface: f64 = faces.iter().map(whole_area).sum();
    let whole = volume_of(faces);
    let filled = (volume - whole).abs() <= (surface * OFF).min(whole * OFF);
    let covered = (around - sides).abs() <= sides * OFF;
    if !filled || !covered {
        return None;
    }
    give_arcs(&view, &mut levels, rounds, (&mut strips, &straight), work);
    Some(Found {
        slabs: Slabs {
            axis: view.axis,
            levels,
        },
        longest,
    })
}

/// The walls in groups that go on from one another along the axis. Two walls that share an edge
/// which doesn't run along the axis are in one plane.
fn strips(walls: &[Wall], view: &View, work: &mut Work) -> Option<Groups> {
    let mut strips = Groups::new(walls.len());
    let mut on: HashMap<EntityId, usize> = HashMap::new();
    for (index, wall) in walls.iter().enumerate() {
        work.spend(wall.face.edges.len())?;
        for side in &wall.face.edges {
            if view.upright(side.from.1, side.to.1) {
                continue;
            }
            if let Some(other) = on.insert(side.edge, index) {
                strips.join(index, other);
            }
        }
    }
    Some(strips)
}

/// Gives the outlines the arcs found in each level. An arc is left out when a wall on it is
/// straight in another level, or one on another arc that is left out, as there would be a ledge
/// between the two. When the arcs of a level can't be used together, all of them are left out.
///
/// The walls of each arc must be one group of `strips`. `straight` has walls with a side that is on
/// no arc.
fn give_arcs(
    view: &View,
    levels: &mut [Slab],
    mut rounds: Vec<Vec<Round>>,
    (strips, straight): (&mut Groups, &[usize]),
    work: &mut Work,
) {
    let mut straight: HashSet<usize> = straight.iter().map(|&wall| strips.first(wall)).collect();
    // Every time around but the last leaves out all arcs of some level, so there are few.
    loop {
        let before = straight.len();
        for (level, rounds) in levels.iter_mut().zip(&mut rounds) {
            rounds.retain(|round| !straight.contains(&strips.first(round.wall)));
            let given = level.outlines.iter().map(|outline| outline.arcs.len());
            if given.sum::<usize>() == rounds.len() {
                continue; // The same as when they were checked.
            }
            for outline in &mut level.outlines {
                outline.arcs.clear();
            }
            for round in rounds.iter() {
                if let Some(outline) = level.outlines.get_mut(round.outline) {
                    outline.arcs.push(round.arc.clone());
                }
            }
            if !rounds.is_empty() && !fit_together(view, &level.outlines, work) {
                straight.extend(rounds.iter().map(|round| strips.first(round.wall)));
            }
        }
        if straight.len() == before {
            return;
        }
    }
}

/// Whether all arcs of a level can take the place of their straight sides together.
fn fit_together(view: &View, outlines: &[Outline], work: &mut Work) -> bool {
    let flat = |ring: &Vec<Point>| ring.iter().map(|&p| view.flat(p)).collect::<Vec<_>>();
    let rings: Vec<Vec<Flat>> = outlines.iter().flat_map(Outline::rings).map(flat).collect();
    let around: Vec<Vec<Point>> = outlines.iter().flat_map(Outline::bulged).collect();
    if !work.clear(&around) {
        return false;
    }
    let areas: Vec<f64> = rings.iter().map(|ring| area(ring)).collect();
    let around: Vec<Vec<Flat>> = around.iter().map(flat).collect();
    let within = nesting(&rings, &areas, work);
    within.is_some() && within == nesting(&around, &areas, work)
}

/// The area of a face without its holes.
fn whole_area(face: &Bounded) -> f64 {
    let holes = face.face.holes.iter().map(|hole| length(area_vector(hole)));
    length(area_vector(&face.face.outer)) - holes.sum::<f64>()
}

/// The volume inside faces that look outward.
fn volume_of(faces: &[Bounded]) -> f64 {
    let first = faces.first().and_then(|face| face.face.outer.first());
    let base = first.copied().unwrap_or_default();
    let rings = faces.iter().flat_map(Bounded::loops);
    let parts = rings.filter_map(|ring| {
        let &on_plane = ring.first()?;
        Some(dot(area_vector(ring), minus(on_plane, base)) / 3.0)
    });
    parts.sum()
}

/// The longest edge along the axis, or nothing when the surface folds back over itself at an edge
/// across it: there it would enclose nothing, and no level would show it.
fn longest_edge(faces: &[Bounded], areas: &[Point], view: &View) -> Option<f64> {
    let mut longest = 0.0_f64;
    let mut seen: HashMap<EntityId, Point> = HashMap::new();
    for (face, &area) in faces.iter().zip(areas) {
        for side in &face.edges {
            let Some(other) = seen.insert(side.edge, area) else {
                continue;
            };
            let (from, to) = (side.from.1, side.to.1);
            if view.upright(from, to) {
                longest = longest.max((view.height(to) - view.height(from)).abs());
                continue;
            }
            let across = |area: Point| dot(direction(area), view.axis).abs() > 0.5;
            if across(area) == across(other) && dot(area, other) <= 0.0 {
                return None;
            }
        }
    }
    Some(longest)
}

/// An arc of a level that its outline may be given.
struct Round {
    /// The place of the outline in its level.
    outline: usize,
    /// One of the walls on it. All of them are in one group.
    wall: usize,
    arc: OutlineArc,
}

struct Level {
    /// Without their arcs.
    outlines: Vec<Outline>,
    rounds: Vec<Round>,
    /// The walls with a side that is on none of these arcs.
    straight: Vec<usize>,
    area: f64,
    /// The length of all rings.
    around: f64,
}

/// The outlines at the height `at`, with their corners at `from`. Joins the walls of each arc in
/// `strips`.
fn level(
    definition: &Definition,
    view: &View,
    walls: &[Wall],
    (from, at): (f64, f64),
    strips: &mut Groups,
    work: &mut Work,
) -> Option<Level> {
    let rings = section(view, walls, (from, at), work)?;
    // How many sides each wall has here. A tall one can have several.
    let mut sides: HashMap<usize, usize> = HashMap::new();
    for node in rings.iter().flatten() {
        *sides.entry(node.wall).or_default() += 1;
    }
    let rings: Vec<Vec<Node>> = rings.into_iter().map(straighten).collect::<Option<_>>()?;
    let points = |ring: &Vec<Node>| ring.iter().map(|node| node.at).collect::<Vec<_>>();
    let flat = |ring: &Vec<Point>| ring.iter().map(|&p| view.flat(p)).collect::<Vec<_>>();
    let mut corners: Vec<Vec<Point>> = rings.iter().map(points).collect();
    if !work.clear(&corners) {
        return None;
    }
    let flats: Vec<Vec<Flat>> = corners.iter().map(flat).collect();
    let areas: Vec<f64> = flats.iter().map(|ring| area(ring)).collect();
    let within = nesting(&flats, &areas, work)?;
    let mut found: Vec<Vec<(usize, OutlineArc)>> = Vec::with_capacity(rings.len());
    for ring in &rings {
        let mut on_ring = Vec::new();
        for arc in arcs(definition, view, ring, from) {
            let nodes = ring.iter().cycle().skip(arc.first).take(arc.sides());
            let mut first = None;
            for node in nodes {
                strips.join(*first.get_or_insert(node.wall), node.wall);
                // A side on an arc was not joined to another, so it is one of those counted.
                if let Some(count) = sides.get_mut(&node.wall) {
                    *count = count.saturating_sub(1);
                }
            }
            on_ring.extend(first.map(|wall| (wall, arc)));
        }
        found.push(on_ring);
    }
    let straight = sides.into_iter().filter(|&(_, count)| count > 0);
    let straight = straight.map(|(wall, _)| wall).collect();

    let length = |ring: &Vec<Flat>| -> f64 {
        let next = ring.iter().cycle().skip(1);
        ring.iter().zip(next).map(|(&a, &b)| distance(a, b)).sum()
    };
    let around = flats.iter().map(length).sum();
    let mut outlines: Vec<Outline> = Vec::new();
    let mut rounds: Vec<Round> = Vec::new();
    let mut places: HashMap<usize, usize> = HashMap::new();
    let mut take = |ring: usize| {
        let corners = std::mem::take(corners.get_mut(ring)?);
        Some((corners, std::mem::take(found.get_mut(ring)?)))
    };
    let kinds = || areas.iter().map(|&area| area > 0.0).enumerate();
    for (ring, _) in kinds().filter(|&(_, outer)| outer) {
        let (outer, arcs) = take(ring)?;
        let outline = outlines.len();
        places.insert(ring, outline);
        rounds.extend(
            arcs.into_iter()
                .map(|(wall, arc)| Round { outline, wall, arc }),
        );
        outlines.push(Outline {
            outer,
            holes: Vec::new(),
            arcs: Vec::new(),
        });
    }
    for (ring, _) in kinds().filter(|&(_, outer)| !outer) {
        let (hole, arcs) = take(ring)?;
        let around = within.get(ring).copied().flatten()?;
        let place = *places.get(&around)?;
        let outline = outlines.get_mut(place)?;
        outline.holes.push(hole);
        let ring = outline.holes.len();
        rounds.extend(arcs.into_iter().map(|(wall, arc)| Round {
            outline: place,
            wall,
            arc: OutlineArc { ring, ..arc },
        }));
    }
    Some(Level {
        outlines,
        rounds,
        straight,
        area: areas.iter().sum(),
        around,
    })
}

/// The rings the walls make at the height `at`, with their corners at `from`.
fn section(
    view: &View,
    walls: &[Wall],
    (from, at): (f64, f64),
    work: &mut Work,
) -> Option<Vec<Vec<Node>>> {
    work.spend(walls.len())?;
    // By the edge a side starts at: the edge it ends at.
    let mut links: HashMap<EntityId, (EntityId, Node)> = HashMap::new();
    let mut order = Vec::new();
    let there = |wall: &Wall| wall.low <= at && wall.high > at;
    for (index, wall) in walls.iter().enumerate().filter(|&(_, wall)| there(wall)) {
        work.spend(wall.face.edges.len())?;
        let crossings = wall.face.edges.iter();
        let crossings = crossings.filter_map(|side| view.crossing(side, index, (from, at)));
        let mut crossings: Vec<Crossing> = crossings.collect();
        let place = |crossing: &Crossing| dot(crossing.there, wall.toward);
        crossings.sort_by(|a, b| place(a).total_cmp(&place(b)));
        let mut crossings = crossings.into_iter();
        // Seen from outside, a face goes down on its left and up on its right.
        while let Some(left) = crossings.next() {
            let right = crossings.next()?;
            if left.rising || !right.rising {
                return None;
            }
            work.spend(CORNER.saturating_add(wall.chords.len()))?;
            let (mut node, end) = (left.node, right.node);
            if node.upright && end.upright {
                let near = |a, b| distance(a, b) <= SHORT;
                let on = wall.chords.iter().filter(|&&(_, a, b)| {
                    (near(a, node.flat) && near(b, end.flat))
                        || (near(b, node.flat) && near(a, end.flat))
                });
                let on = on.map(|&(arc, ..)| arc).take(MOST_ARCS);
                node.arcs = on.collect();
            }
            let edge = node.edge;
            order.push(edge);
            if links.insert(edge, (end.edge, node)).is_some() {
                return None;
            }
        }
    }
    let mut rings = Vec::new();
    for start in order {
        let mut ring = Vec::new();
        let mut edge = start;
        while let Some((next, node)) = links.remove(&edge) {
            edge = next;
            ring.push(node);
        }
        if ring.is_empty() {
            continue; // Walked already, as part of an earlier ring.
        }
        if edge != start {
            return None;
        }
        rings.push(ring);
    }
    Some(rings)
}

/// The directions from a corner that pass within [`STRAIGHT`] of all the corners after it so far.
struct Cone {
    from: Flat,
    ahead: Flat,
    /// The angles from `ahead`.
    low: f64,
    high: f64,
    reach: f64,
}

impl Cone {
    fn new(from: Flat, to: Flat) -> Cone {
        let reach = distance(from, to);
        let room = Cone::room(reach);
        Cone {
            from,
            ahead: away(from, to),
            low: -room,
            high: room,
            reach,
        }
    }

    fn room(reach: f64) -> f64 {
        (STRAIGHT / reach).min(1.0).asin()
    }

    /// With one more corner, or nothing when the line to it leaves another one aside.
    fn with(&self, to: Flat) -> Option<Cone> {
        let (way, reach) = (away(self.from, to), distance(self.from, to));
        let angle = turn(self.ahead, way);
        let on = (self.low..=self.high).contains(&angle) && reach > self.reach;
        let room = Cone::room(reach);
        on.then(|| Cone {
            low: self.low.max(angle - room),
            high: self.high.min(angle + room),
            reach,
            ..*self
        })
    }
}

/// The ring without the corners on a straight side, as where a line is drawn up a wall. Nothing
/// when a corner that stays is not one of the file's, or fewer than three stay.
fn straighten(mut ring: Vec<Node>) -> Option<Vec<Node>> {
    let flats: Vec<Flat> = ring.iter().map(|node| node.flat).collect();
    let before = flats.iter().cycle().skip(flats.len().checked_sub(1)?);
    let after = flats.iter().cycle().skip(1);
    let turns = flats.iter().zip(before.zip(after));
    let turns = turns.map(|(&at, (&a, &b))| turn(away(a, at), away(at, b)).abs());
    // The sharpest corner surely stays.
    let sharp = turns.zip(&ring).enumerate();
    let sharp = sharp.filter(|(_, (_, node))| node.upright);
    let (first, _) = sharp.max_by(|(_, (a, _)), (_, (b, _))| a.total_cmp(b))?;
    ring.rotate_left(first);

    let mut out = Vec::with_capacity(ring.len());
    let mut nodes = ring.into_iter();
    // The last corner that stays, and the newest one after it with what is known of the line.
    let mut last = nodes.next()?;
    let start = last.flat;
    let next = nodes.next()?;
    let mut cone = Cone::new(last.flat, next.flat);
    let mut newest = next;
    for node in nodes {
        if let Some(wider) = cone.with(node.flat) {
            last.arcs.clear();
            cone = wider;
        } else if newest.upright {
            cone = Cone::new(newest.flat, node.flat);
            out.push(std::mem::replace(&mut last, newest));
        } else {
            return None;
        }
        newest = node;
    }
    if cone.with(start).is_some() {
        last.arcs.clear();
    } else if newest.upright {
        out.push(std::mem::replace(&mut last, newest));
    } else {
        return None;
    }
    out.push(last);
    (out.len() >= 3).then_some(out)
}

/// For each ring, the smallest one around it. The rings must not touch. Nothing when a hole is not
/// in an outline, or an outline is in another one and not in a hole of it.
fn nesting(rings: &[Vec<Flat>], areas: &[f64], work: &mut Work) -> Option<Vec<Option<usize>>> {
    let mut boxes: Vec<(usize, Flat, Flat)> = Vec::with_capacity(rings.len());
    for (index, ring) in rings.iter().enumerate() {
        work.spend(ring.len())?;
        let start = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        let (low, high) = ring.iter().fold(start, |([a, b], [c, d]), &[x, y]| {
            ([a.min(x), b.min(y)], [c.max(x), d.max(y)])
        });
        boxes.push((index, low, high));
    }
    boxes.sort_by(|(_, [a, _], _), (_, [b, _], _)| a.total_cmp(b));
    let size = |ring: usize| areas.get(ring).map_or(0.0, |area| area.abs());
    let mut within: Vec<Option<usize>> = vec![None; rings.len()];
    for (at, &one) in boxes.iter().enumerate() {
        let (_, _, [right, _]) = one;
        for &two in boxes.iter().skip(at + 1) {
            let (_, [from, _], _) = two;
            if from > right {
                break;
            }
            work.spend(1)?;
            for ((small, [a, b], [c, d]), (big, [e, f], [g, h])) in [(one, two), (two, one)] {
                if a < e || b < f || c > g || d > h {
                    continue;
                }
                let around = rings.get(big)?;
                work.spend(around.len())?;
                let slot = within.get_mut(small)?;
                let nearer = slot.is_none_or(|other| size(big) < size(other));
                if nearer && inside(*rings.get(small)?.first()?, around) {
                    *slot = Some(big);
                }
            }
        }
    }
    let sound = areas.iter().zip(&within).all(|(&area, &around)| {
        let around = around.and_then(|ring| areas.get(ring));
        match around {
            None => area > 0.0,
            Some(around) => area * around < 0.0,
        }
    });
    sound.then_some(within)
}

/// The arcs of the file along a ring whose corners are at the height `from`. They are for ring 0.
fn arcs(definition: &Definition, view: &View, ring: &[Node], from: f64) -> Vec<OutlineArc> {
    let count = ring.len();
    let shared = |ids: &[EntityId], node: &Node| -> Vec<EntityId> {
        let on = ids.iter().filter(|id| node.arcs.contains(id));
        on.copied().collect()
    };
    // Starting where no arc goes on. When there is no such place, one goes all the way around.
    let before = ring.iter().cycle().skip(count.saturating_sub(1));
    let breaks = |(node, before): (&Node, &Node)| shared(&before.arcs, node).is_empty();
    let start = ring.iter().zip(before).position(breaks);
    let first = start.unwrap_or(0);
    let mut runs: Vec<(usize, usize, Vec<EntityId>)> = Vec::new();
    for (step, node) in ring.iter().cycle().skip(first).take(count).enumerate() {
        if let Some((_, sides, ids)) = runs.last_mut() {
            let both = shared(ids, node);
            if !both.is_empty() {
                (*sides, *ids) = (*sides + 1, both);
                continue;
            }
        }
        runs.push(((first + step) % count, 1, node.arcs.clone()));
    }
    let arc = |(first, sides, ids): (usize, usize, Vec<EntityId>)| {
        let full = start.is_none() && sides == count;
        ids.iter()
            .find_map(|&id| arc(definition, view, ring, (first, sides, full), (id, from)))
    };
    runs.into_iter().filter_map(arc).collect()
}

/// The arc `id` along some sides of a ring, checked as for a cylinder: the corners are on it, each
/// side turns the same way and by little, the edges between them are soft or smooth, and the arc
/// says it covers just that angle.
fn arc(
    definition: &Definition,
    view: &View,
    ring: &[Node],
    (first, sides, full): (usize, usize, bool),
    (id, from): (EntityId, f64),
) -> Option<OutlineArc> {
    let stated = definition.arcs.get(&id)?;
    let circle = circle(stated)?;
    if sides < 2 || length(cross(circle.normal, view.axis)) > ANGLE {
        return None;
    }
    let center = view.at(circle.center, from);
    let middle = view.flat(center);
    let on = || ring.iter().cycle().skip(first).take(sides + 1);
    let off =
        |node: &Node| (distance(middle, node.flat) - circle.radius).abs() > circle.radius * NEAR;
    // The corners between two sides. A full circle has one where it starts, too.
    let hard = |node: &Node| {
        let edge = definition.edges.get(&node.edge);
        !edge.is_some_and(|edge| edge.soft || edge.smooth)
    };
    let mut between = on().skip(1).take(if full { sides } else { sides - 1 });
    if on().any(off) || between.any(hard) {
        return None;
    }
    let mut sweep = 0.0_f64;
    for (a, b) in on().zip(on().skip(1)) {
        let turn = turn(away(middle, a.flat), away(middle, b.flat));
        let steady = (LEAST_TURN..=MOST_TURN + ANGLE).contains(&turn.abs()) && turn * sweep >= 0.0;
        if !steady {
            return None;
        }
        sweep += turn;
    }
    let whole = (sweep.abs() - TAU).abs() <= ANGLE;
    let fits = if full {
        whole
    } else {
        sweep.abs() < TAU - ANGLE
    };
    if !fits || !covers(stated, sweep.abs(), full) {
        return None;
    }
    Some(OutlineArc {
        ring: 0,
        first,
        count: if full { sides } else { sides + 1 },
        center,
        radius: circle.radius,
        sweep: if full { TAU.copysign(sweep) } else { sweep },
    })
}

/// A ring with each side on an arc replaced by the two lines that touch the arc at its ends.
/// The arcs of a document that a caller made can say anything.
fn bulged(ring: &[Point], arcs: &[&OutlineArc]) -> Vec<Point> {
    let mut centers: Vec<Option<Point>> = vec![None; ring.len()];
    for arc in arcs {
        let Some(first) = arc.first.checked_rem(ring.len()) else {
            continue;
        };
        for side in 0..arc.sides().min(ring.len()) {
            if let Some(slot) = centers.get_mut((first + side) % ring.len()) {
                *slot = Some(arc.center);
            }
        }
    }
    let next = ring.iter().cycle().skip(1);
    let mut out = Vec::with_capacity(ring.len() * 2);
    for ((&a, &b), center) in ring.iter().zip(next).zip(centers) {
        out.push(a);
        if let Some(center) = center {
            let (u, v) = (minus(a, center), minus(b, center));
            let cos = dot(u, v) / (length(u) * length(v));
            out.push(ahead(
                ahead(center, u, 1.0 / (1.0 + cos)),
                v,
                1.0 / (1.0 + cos),
            ));
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use std::f64::consts::PI;

    use super::*;
    use crate::cylinders::tests::{bar, crossing_holes, holed, quarter, Shape};
    use crate::{Document, Instance, Limits, Options};

    const UP: Point = [0.0, 0.0, 1.0];

    fn document(shape: Shape) -> Document {
        shape.read_with(Options {
            slabs: true,
            ..Options::default()
        })
    }

    /// The slabs of the only body, which must be closed.
    fn slabs(shape: Shape) -> Option<Slabs> {
        let mut doc = document(shape);
        assert_eq!(doc.parts[0].bodies.len(), 1);
        let body = doc.parts[0].bodies.remove(0);
        assert!(body.closed);
        body.slabs
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6 * b.abs().max(1.0)
    }

    fn near(a: Point, b: Point) -> bool {
        length(minus(a, b)) < 1e-6
    }

    fn volume(slabs: &Slabs) -> f64 {
        let mut sum = 0.0;
        for level in &slabs.levels {
            for ring in level.outlines.iter().flat_map(Outline::rings) {
                sum += dot(area_vector(ring), slabs.axis) * (level.to - level.from);
            }
        }
        sum
    }

    /// Where the levels are, and how many outlines and holes each has.
    fn layout(slabs: &Slabs) -> Vec<(f64, f64, usize, usize)> {
        let tenths = |value: f64| (value * 10.0).round() / 10.0;
        let levels = slabs.levels.iter().map(|level| {
            let holes = level.outlines.iter().map(|outline| outline.holes.len());
            let holes = holes.sum();
            let (from, to) = (tenths(level.from), tenths(level.to));
            (from, to, level.outlines.len(), holes)
        });
        levels.collect()
    }

    fn reversed(ring: &[usize]) -> Vec<usize> {
        ring.iter().rev().copied().collect()
    }

    /// A ring of corners at one height, in the order given.
    fn outline(shape: &mut Shape, ring: &[Flat], z: f64) -> Vec<usize> {
        ring.iter().map(|&[x, y]| shape.corner([x, y, z])).collect()
    }

    fn rectangle([a, b]: Flat, [c, d]: Flat) -> [Flat; 4] {
        [[a, b], [c, b], [c, d], [a, d]]
    }

    /// An outline pushed up, open at both ends.
    fn tower(shape: &mut Shape, ring: &[Flat], (from, to): (f64, f64)) -> [Vec<usize>; 2] {
        let (low, high) = (outline(shape, ring, from), outline(shape, ring, to));
        shape.sides(&low, &high);
        [low, high]
    }

    /// A hole pushed up, open at both ends. The ring goes counterclockwise.
    fn hole(shape: &mut Shape, ring: &[Flat], (from, to): (f64, f64)) -> [Vec<usize>; 2] {
        let (low, high) = (outline(shape, ring, from), outline(shape, ring, to));
        shape.sides(&reversed(&low), &reversed(&high));
        [low, high]
    }

    fn prism(ring: &[Flat], height: f64) -> Shape {
        let mut shape = Shape::default();
        let [low, high] = tower(&mut shape, ring, (0.0, height));
        shape.face(&[reversed(&low)]);
        shape.face(&[high]);
        shape
    }

    /// Turns the shape so that no side of it is along an axis of the part, and says how.
    fn turned(shape: &mut Shape) -> impl Fn(Point) -> Point {
        let ((s, c), (t, d)) = (0.6_f64.sin_cos(), 0.7_f64.sin_cos());
        let turn = move |[x, y, z]: Point| {
            let [x, y] = [c * x - s * y, s * x + c * y];
            [x, d * y - t * z, t * y + d * z]
        };
        shape.rotate(turn);
        turn
    }

    /// A 40 x 30 x 10 mm plate with a round hole of radius 5 and a square one.
    fn plate() -> Shape {
        let mut shape = Shape::default();
        let heights = (0.0, 10.0);
        let [low, high] = tower(&mut shape, &rectangle([0.0; 2], [40.0, 30.0]), heights);
        let square = rectangle([25.0, 10.0], [35.0, 20.0]);
        let [square_low, square_high] = hole(&mut shape, &square, heights);
        let round_low = shape.ring([10.0, 15.0, 0.0], 5.0, 24, 0.0);
        let round_high = shape.ring([10.0, 15.0, 10.0], 5.0, 24, 0.0);
        shape.sides(&reversed(&round_low), &reversed(&round_high));
        shape.soften(&round_low, &round_high);
        shape.circle(&round_low, [10.0, 15.0, 0.0], 5.0);
        shape.circle(&round_high, [10.0, 15.0, 10.0], 5.0);
        shape.face(&[reversed(&low), square_low, round_low]);
        shape.face(&[high, reversed(&square_high), reversed(&round_high)]);
        shape
    }

    /// The area of a polygon with 24 corners on a circle.
    fn round(radius: f64) -> f64 {
        12.0 * radius * radius * (PI / 12.0).sin()
    }

    #[test]
    fn a_box_is_one_level_along_its_longest_side() {
        for (size, axis) in [
            ([40.0, 30.0, 10.0], [1.0, 0.0, 0.0]),
            ([10.0, 30.0, 20.0], [0.0, 1.0, 0.0]),
            ([10.0, 30.0, 50.0], UP),
            // Of equal ones, the last.
            ([20.0, 20.0, 20.0], UP),
        ] {
            let [x, y, z] = size;
            let found = slabs(prism(&rectangle([0.0; 2], [x, y]), z)).unwrap();
            assert_eq!(found.axis, axis);
            let [level] = found.levels.as_slice() else {
                panic!("{found:?}");
            };
            let long = x.max(y).max(z);
            assert!(close(level.from, 0.0) && close(level.to, long));
            assert_eq!(level.outlines.len(), 1);
            assert_eq!(level.outlines[0].outer.len(), 4);
            assert!(level.outlines[0].holes.is_empty() && level.outlines[0].arcs.is_empty());
            assert!(close(volume(&found), x * y * z));
        }
    }

    #[test]
    fn slabs_come_only_when_asked_for_and_change_no_face() {
        let plain = plate().read_with(Options::default());
        let mut asked = document(plate());
        assert!(plain.parts[0].bodies[0].slabs.is_none());
        assert!(asked.parts[0].bodies[0].slabs.take().is_some());
        assert_eq!(plain, asked);
    }

    #[test]
    fn a_copy_says_whether_its_slabs_are_wrong_or_not_checked() {
        let found = slabs(prism(&rectangle([0.0; 2], [40.0, 30.0]), 50.0)).unwrap();
        let moved = |apply: fn(Point) -> Point, left: usize| {
            let copy = found.transformed(apply, &Cell::new(left));
            copy.map(|copy| copy == found)
        };
        assert_eq!(moved(|p| p, MOST_COMPARED), Ok(true));
        assert_eq!(moved(|p| p, 3), Err(Check::Unchecked));
        let leaning = |[x, y, z]: Point| [x + z / 2.0, y, z];
        assert_eq!(moved(leaning, MOST_COMPARED), Err(Check::Invalid));
        // Its sides would be too near to one another.
        let thin = |[x, y, z]: Point| [x * 1e-6, y, z];
        assert_eq!(moved(thin, MOST_COMPARED), Err(Check::Invalid));
    }

    #[test]
    fn a_plate_with_a_round_and_a_square_hole_is_one_level() {
        let found = slabs(plate()).unwrap();
        assert_eq!(found.axis, UP);
        assert_eq!(layout(&found), [(0.0, 10.0, 1, 2)]);
        let outline = &found.levels[0].outlines[0];
        let [arc] = outline.arcs.as_slice() else {
            panic!("{:?}", outline.arcs);
        };
        assert_eq!(outline.holes[arc.ring - 1].len(), 24);
        assert_eq!((arc.first, arc.count, arc.sweep), (0, 24, -TAU));
        assert!(close(arc.radius, 5.0) && near(arc.center, [10.0, 15.0, 0.0]));
        let area = 1200.0 - 100.0 - round(5.0);
        assert!(close(volume(&found), area * 10.0));
    }

    #[test]
    fn a_pocket_is_a_second_level() {
        let mut shape = Shape::default();
        let around = rectangle([0.0; 2], [40.0, 30.0]);
        let [low, high] = tower(&mut shape, &around, (0.0, 10.0));
        let pocket = rectangle([10.0, 10.0], [30.0, 20.0]);
        let [floor, rim] = hole(&mut shape, &pocket, (6.0, 10.0));
        shape.face(&[reversed(&low)]);
        shape.face(&[high, reversed(&rim)]);
        shape.face(&[floor]);
        let found = slabs(shape).unwrap();
        assert_eq!(found.axis, UP);
        assert_eq!(layout(&found), [(0.0, 6.0, 1, 0), (6.0, 10.0, 1, 1)]);
        assert!(close(volume(&found), 12000.0 - 800.0));
        // The walls outside start below the second level, so its corners are moved up.
        let upper = &found.levels[1].outlines[0];
        assert!(upper.outer.iter().all(|&[_, _, z]| close(z, 6.0)));
    }

    /// Boxes on one another, `count` of them, each smaller on every side.
    fn stack(count: usize) -> Shape {
        let mut shape = Shape::default();
        let ring = |step: usize| {
            let (inset, size) = (step as f64, 2.0 * count as f64 + 10.0);
            rectangle([inset; 2], [size - inset; 2])
        };
        let mut top: Option<Vec<usize>> = None;
        for step in 0..count {
            let from = step as f64;
            let [low, high] = tower(&mut shape, &ring(step), (from, from + 1.0));
            match top.replace(high) {
                Some(below) => shape.face(&[below, reversed(&low)]),
                None => shape.face(&[reversed(&low)]),
            }
        }
        shape.face(&[top.unwrap()]);
        shape
    }

    #[test]
    fn a_step_is_a_second_level_and_there_are_fifty_at_most() {
        let found = slabs(stack(2)).unwrap();
        assert_eq!(found.axis, UP);
        assert_eq!(layout(&found), [(0.0, 1.0, 1, 0), (1.0, 2.0, 1, 0)]);
        assert!(close(volume(&found), 14.0 * 14.0 + 12.0 * 12.0));
        assert_eq!(slabs(stack(50)).unwrap().levels.len(), 50);
        assert_eq!(slabs(stack(51)), None);
    }

    #[test]
    fn a_t_slot_profile_is_one_level_along_its_length() {
        let profile = [
            [0.0, 0.0],
            [20.0, 0.0],
            [20.0, 20.0],
            [13.0, 20.0],
            [13.0, 17.0],
            [16.0, 17.0],
            [16.0, 12.0],
            [4.0, 12.0],
            [4.0, 17.0],
            [7.0, 17.0],
            [7.0, 20.0],
            [0.0, 20.0],
        ];
        // Shorter than it is wide, so that only the number of levels decides.
        let found = slabs(prism(&profile, 5.0)).unwrap();
        assert_eq!(found.axis, UP);
        assert_eq!(layout(&found), [(0.0, 5.0, 1, 0)]);
        assert_eq!(found.levels[0].outlines[0].outer.len(), 12);
        assert!(close(volume(&found), (400.0 - 60.0 - 18.0) * 5.0));
    }

    /// A round tube of outer radius 10 and height 20.
    fn tube(inner: f64) -> Shape {
        let mut shape = Shape::default();
        let mut rings = |radius| {
            let low = shape.ring([0.0; 3], radius, 24, 0.0);
            let high = shape.ring([0.0, 0.0, 20.0], radius, 24, 0.0);
            shape.soften(&low, &high);
            shape.circle(&low, [0.0; 3], radius);
            shape.circle(&high, [0.0, 0.0, 20.0], radius);
            (low, high)
        };
        let ((low, high), (inner_low, inner_high)) = (rings(10.0), rings(inner));
        shape.sides(&low, &high);
        shape.sides(&reversed(&inner_low), &reversed(&inner_high));
        shape.face(&[reversed(&low), inner_low]);
        shape.face(&[high, reversed(&inner_high)]);
        shape
    }

    #[test]
    fn a_tube_has_an_arc_on_both_rings_however_thin_it_is() {
        for inner in [5.0, 9.95] {
            let found = slabs(tube(inner)).unwrap();
            assert_eq!(layout(&found), [(0.0, 20.0, 1, 1)]);
            let arcs = &found.levels[0].outlines[0].arcs;
            let seen: Vec<_> = arcs.iter().map(|a| (a.ring, a.count, a.sweep)).collect();
            assert_eq!(seen, [(0, 24, TAU), (1, 24, -TAU)]);
            assert!(close(arcs[0].radius, 10.0) && close(arcs[1].radius, inner));
            assert!(close(volume(&found), (round(10.0) - round(inner)) * 20.0));
        }
    }

    #[test]
    fn two_towers_on_a_plate_share_a_level() {
        let mut shape = Shape::default();
        let around = rectangle([0.0; 2], [40.0, 30.0]);
        let [low, high] = tower(&mut shape, &around, (0.0, 5.0));
        let one = rectangle([5.0, 5.0], [10.0, 25.0]);
        let two = rectangle([25.0, 10.0], [35.0, 20.0]);
        let [one_root, one_top] = tower(&mut shape, &one, (5.0, 15.0));
        let [two_root, two_top] = tower(&mut shape, &two, (5.0, 25.0));
        shape.face(&[reversed(&low)]);
        shape.face(&[high, reversed(&one_root), reversed(&two_root)]);
        shape.face(&[one_top]);
        shape.face(&[two_top]);
        let found = slabs(shape).unwrap();
        assert_eq!(found.axis, UP);
        let levels = [(0.0, 5.0, 1, 0), (5.0, 15.0, 2, 0), (15.0, 25.0, 1, 0)];
        assert_eq!(layout(&found), levels);
        assert!(close(volume(&found), 6000.0 + 1000.0 + 2000.0));
    }

    #[test]
    fn a_bridge_is_one_outline_over_two() {
        let mut shape = Shape::default();
        // Legs set in on every side, so that only the way up gives two levels.
        let one = rectangle([5.0, 5.0], [10.0, 25.0]);
        let two = rectangle([30.0, 5.0], [35.0, 25.0]);
        let [one_foot, one_root] = tower(&mut shape, &one, (0.0, 20.0));
        let [two_foot, two_root] = tower(&mut shape, &two, (0.0, 20.0));
        let around = rectangle([0.0; 2], [40.0, 30.0]);
        let [low, high] = tower(&mut shape, &around, (20.0, 25.0));
        shape.face(&[reversed(&one_foot)]);
        shape.face(&[reversed(&two_foot)]);
        shape.face(&[reversed(&low), one_root, two_root]);
        shape.face(&[high]);
        let found = slabs(shape).unwrap();
        assert_eq!(found.axis, UP);
        assert_eq!(layout(&found), [(0.0, 20.0, 2, 0), (20.0, 25.0, 1, 0)]);
        assert!(close(volume(&found), 4000.0 + 6000.0));
    }

    #[test]
    fn a_boss_inside_a_ring_is_an_outline_in_a_hole() {
        let mut shape = Shape::default();
        let around = rectangle([0.0; 2], [40.0, 30.0]);
        let [low, high] = tower(&mut shape, &around, (0.0, 10.0));
        let inner = rectangle([5.0, 5.0], [35.0, 25.0]);
        let [floor, rim] = hole(&mut shape, &inner, (4.0, 10.0));
        let boss = rectangle([15.0, 10.0], [25.0, 20.0]);
        let [root, top] = tower(&mut shape, &boss, (4.0, 10.0));
        shape.face(&[reversed(&low)]);
        shape.face(&[high, reversed(&rim)]);
        shape.face(&[floor, reversed(&root)]);
        shape.face(&[top]);
        let found = slabs(shape).unwrap();
        assert_eq!(layout(&found), [(0.0, 4.0, 1, 0), (4.0, 10.0, 2, 1)]);
        assert!(close(
            volume(&found),
            4800.0 + (1200.0 - 600.0 + 100.0) * 6.0
        ));
    }

    #[test]
    fn a_part_turned_in_space_has_the_same_levels() {
        let mut shape = plate();
        let turn = turned(&mut shape);
        let mut doc = document(shape);
        let body = doc.parts[0].bodies.remove(0);
        let found = body.slabs.unwrap();
        assert!(near(found.axis, turn(UP)));
        assert_eq!(layout(&found), [(0.0, 10.0, 1, 2)]);
        let outline = &found.levels[0].outlines[0];
        assert_eq!(outline.arcs.len(), 1);
        assert!(near(outline.arcs[0].center, turn([10.0, 15.0, 0.0])));
        // The corners are the file's own, to the last bit.
        let loops = |face: &crate::Face| [face.outer.clone(), face.holes.concat()].concat();
        let corners: Vec<Point> = body.faces.iter().flat_map(loops).collect();
        assert!(outline.rings().flatten().all(|own| corners.contains(own)));
    }

    #[test]
    fn scaled_copies_keep_what_is_still_pushed_straight() {
        let mut doc = document(plate());
        doc.root = None;
        // By columns: mirrored, longer along the axis, wider, leaning in the plane, and leaning
        // along the axis.
        let maps = [
            [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], UP],
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 3.0]],
            [[2.0, 0.0, 0.0], [0.0, 1.0, 0.0], UP],
            [[1.0, 0.0, 0.0], [0.5, 1.0, 0.0], UP],
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.5, 0.0, 1.0]],
            [[-2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]],
        ];
        for [[a, b, c], [d, e, f], [g, h, i]] in maps {
            doc.instances.push(Instance {
                part: 0,
                parent: None,
                name: None,
                transform: [a, b, c, 0.0, d, e, f, 0.0, g, h, i, 0.0, 0.0, 0.0, 0.0, 1.0],
                layer: None,
                hidden: false,
                color: None,
                material: None,
                attributes: Vec::new(),
            });
        }
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        let of = |i: usize| {
            rigid.parts[rigid.instances[i].part].bodies[0]
                .slabs
                .as_ref()
        };
        let whole = volume(doc.parts[0].bodies[0].slabs.as_ref().unwrap());
        let seen = |i: usize| {
            let found = of(i).unwrap();
            let arcs = found.levels[0].outlines[0].arcs.len();
            (
                layout(found)[0],
                (volume(found) / whole * 1e6).round() / 1e6,
                arcs,
            )
        };
        assert_eq!(seen(0), ((0.0, 10.0, 1, 2), 1.0, 1));
        assert_eq!(seen(1), ((0.0, 30.0, 1, 2), 3.0, 1));
        // The round hole is no circle in these two.
        assert_eq!(seen(2), ((0.0, 10.0, 1, 2), 2.0, 0));
        assert_eq!(seen(3), ((0.0, 10.0, 1, 2), 1.0, 0));
        assert_eq!(of(4), None);
        assert_eq!(seen(5), ((0.0, 20.0, 1, 2), 8.0, 1));
        assert!(close(
            of(5).unwrap().levels[0].outlines[0].arcs[0].radius,
            10.0
        ));
    }

    /// A round bar of radius 10 and height 20. Its upper half is cut flat from the corner at 45
    /// degrees to the one at 315. Its upper edge is on an arc if `stated`.
    fn half_flat(stated: bool) -> Shape {
        let mut shape = Shape::default();
        let low = shape.ring([0.0; 3], 10.0, 24, 0.0);
        let mid = shape.ring([0.0, 0.0, 10.0], 10.0, 24, 0.0);
        let high = shape.ring([0.0, 0.0, 20.0], 10.0, 24, 0.0);
        for i in 0..24 {
            let j = (i + 1) % 24;
            // The faces beside the cut have a corner of it on their side.
            let mut wall = vec![low[i], low[j]];
            match i {
                3 => wall.extend([high[j], high[i], mid[i]]),
                20 => wall.extend([mid[j], high[j], high[i]]),
                4..20 => wall.extend([high[j], high[i]]),
                _ => wall.extend([mid[j], mid[i]]),
            }
            shape.face(&[wall]);
        }
        shape.face(&[vec![mid[21], mid[3], high[3], high[21]]]);
        shape.face(&[reversed(&low)]);
        shape.face(&[[21, 22, 23, 0, 1, 2, 3].map(|i| mid[i]).to_vec()]);
        shape.face(&[high[3..=21].to_vec()]);
        for i in 0..24 {
            match i {
                3 | 21 => {
                    shape.edge(low[i], mid[i]).soft = true;
                    shape.edge(mid[i], high[i]).soft = true;
                }
                4..21 => shape.edge(low[i], high[i]).soft = true,
                _ => shape.edge(low[i], mid[i]).soft = true,
            }
        }
        shape.circle(&low, [0.0; 3], 10.0);
        if stated {
            let center = [0.0, 0.0, 20.0];
            shape.arc(&high[3..=21], center, 10.0, PI / 4.0, 1.5 * PI);
        }
        shape
    }

    /// How many corners are on each arc of each level.
    fn arc_counts(slabs: &Slabs) -> Vec<Vec<usize>> {
        let levels = slabs.levels.iter().map(|level| {
            let arcs = level.outlines.iter().flat_map(|outline| &outline.arcs);
            arcs.map(|arc| arc.count).collect()
        });
        levels.collect()
    }

    #[test]
    fn a_wall_through_two_levels_is_on_an_arc_in_both_or_in_none() {
        for (stated, arcs) in [(true, [vec![24], vec![19]]), (false, [vec![], vec![]])] {
            let found = slabs(half_flat(stated)).unwrap();
            assert_eq!(layout(&found), [(0.0, 10.0, 1, 0), (10.0, 20.0, 1, 0)]);
            assert_eq!(arc_counts(&found), arcs);
        }
    }

    #[test]
    fn walls_that_share_an_edge_across_the_axis_are_on_arcs_together() {
        for (stated, arcs) in [(true, [vec![24], vec![24]]), (false, [vec![], vec![]])] {
            // A round bar with a square pocket down to a line drawn around it. The faces below the
            // line are hidden, so they are not joined to those above.
            let mut shape = Shape::default();
            let rings = [0.0, 10.0, 20.0].map(|z| shape.ring([0.0, 0.0, z], 10.0, 24, 0.0));
            let [low, line, high] = &rings;
            shape.sides(low, line);
            for face in shape.definition.faces.values_mut() {
                face.hidden = true;
            }
            shape.sides(line, high);
            shape.soften(low, line);
            shape.soften(line, high);
            let pocket = rectangle([-3.0; 2], [3.0; 2]);
            let [floor, rim] = hole(&mut shape, &pocket, (10.0, 20.0));
            shape.face(&[reversed(low)]);
            shape.face(&[high.clone(), reversed(&rim)]);
            shape.face(&[floor]);
            shape.circle(low, [0.0; 3], 10.0);
            if stated {
                shape.circle(high, [0.0, 0.0, 20.0], 10.0);
            }
            let found = slabs(shape).unwrap();
            assert_eq!(layout(&found), [(0.0, 10.0, 1, 0), (10.0, 20.0, 1, 1)]);
            assert_eq!(arc_counts(&found), arcs);
        }
    }

    #[test]
    fn arcs_that_come_too_near_to_a_side_in_a_small_copy_are_left_out() {
        // The middle of a facet looks at the side of the box, 5.05 mm from the center of the hole.
        let found = slabs(holed([40.0 - 5.05, 15.0], 0.5)).unwrap();
        assert_eq!(arc_counts(&found), [[24]]);
        let sized = |size: f64| {
            let apply = |p: Point| p.map(|value| value * size);
            found.transformed(apply, &Cell::new(MOST_COMPARED)).unwrap()
        };
        assert_eq!(arc_counts(&sized(0.1)), [[24]]);
        let small = sized(0.01);
        assert_eq!(layout(&small), [(0.0, 0.1, 1, 1)]);
        assert_eq!(arc_counts(&small), [[0_usize; 0]]);
    }

    #[test]
    fn arcs_that_say_nothing_sensible_are_passed_over() {
        let ring = vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let arc = |ring, first, count| OutlineArc {
            ring,
            first,
            count,
            center: [0.5, 0.5, 0.0],
            radius: 1.0,
            sweep: 1.0,
        };
        let outline = Outline {
            outer: ring.clone(),
            holes: vec![Vec::new()],
            arcs: vec![arc(0, 5, 0), arc(1, 0, 3), arc(7, 0, 3)],
        };
        assert_eq!(outline.bulged(), [ring.clone(), Vec::new()]);
        let far = Outline {
            arcs: vec![arc(0, usize::MAX, usize::MAX)],
            ..outline
        };
        assert_eq!(far.bulged()[0].len(), 6);
    }

    /// A closed body between a ring and a smaller one above it.
    fn tapered(low: &[Flat], high: &[Flat]) -> Shape {
        let mut shape = Shape::default();
        let low = outline(&mut shape, low, 0.0);
        let high = outline(&mut shape, high, 10.0);
        shape.sides(&low, &high);
        shape.face(&[reversed(&low)]);
        shape.face(&[high]);
        shape
    }

    #[test]
    fn a_wedge_is_a_level_only_when_its_ends_are_square() {
        // One slanted side: pushed along y, its outline has four corners.
        let low = rectangle([0.0; 2], [40.0, 30.0]);
        let found = slabs(tapered(&low, &rectangle([0.0; 2], [20.0, 30.0]))).unwrap();
        assert_eq!(found.axis, [0.0, 1.0, 0.0]);
        assert_eq!(layout(&found), [(0.0, 30.0, 1, 0)]);
        // Two of them, one across the other.
        let both = rectangle([0.0; 2], [20.0, 15.0]);
        assert_eq!(slabs(tapered(&low, &both)), None);
    }

    #[test]
    fn a_cone_has_no_slabs() {
        // Cut off below its tip, with two radii.
        assert_eq!(slabs(bar(24, true, 4.0).0), None);
        assert!(slabs(bar(24, true, 10.0).0).is_some());
    }

    #[test]
    fn a_hole_from_the_side_leaves_no_slabs() {
        assert_eq!(slabs(crossing_holes(20.0)), None);
    }

    #[test]
    fn open_bodies_and_cavities_have_no_slabs() {
        let ring = rectangle([0.0; 2], [40.0, 30.0]);
        let mut shape = Shape::default();
        let [low, _] = tower(&mut shape, &ring, (0.0, 10.0));
        shape.face(&[reversed(&low)]);
        let open = document(shape);
        assert!(!open.parts[0].bodies[0].closed);
        assert!(open.parts[0].bodies[0].slabs.is_none());

        let mut shape = prism(&ring, 10.0);
        // Its faces look into it.
        let inner = rectangle([10.0, 10.0], [20.0, 20.0]);
        let [low, high] = hole(&mut shape, &inner, (3.0, 7.0));
        shape.face(&[low]);
        shape.face(&[reversed(&high)]);
        let hollow = document(shape);
        assert_eq!(hollow.parts[0].bodies[0].cavities.len(), 1);
        assert!(hollow.parts[0].bodies[0].slabs.is_none());
    }

    #[test]
    fn lines_drawn_on_the_sides_make_no_level_and_no_corner() {
        // Around the bottom half, the faces are hidden, so they are not joined to those above.
        let mut shape = Shape::default();
        let profile = [
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 10.0],
            [10.0, 10.0],
            [10.0, 30.0],
            [0.0, 30.0],
        ];
        let [low, line] = tower(&mut shape, &profile, (0.0, 2.0));
        for face in shape.definition.faces.values_mut() {
            face.hidden = true;
        }
        let high = outline(&mut shape, &profile, 5.0);
        // The first side is split from corner to corner, and its hidden half joins the one below.
        shape.face(&[vec![line[0], line[1], high[1]]]);
        shape.definition.faces.get_mut(&6).unwrap().hidden = true;
        shape.face(&[vec![line[0], high[1], high[0]]]);
        for (i, j) in [(1, 2), (2, 3), (3, 4), (4, 5), (5, 0)] {
            shape.face(&[vec![line[i], line[j], high[j], high[i]]]);
        }
        shape.face(&[reversed(&low)]);
        shape.face(&[high]);
        let doc = document(shape);
        let body = &doc.parts[0].bodies[0];
        assert!(body.closed);
        assert_eq!(body.faces.len(), 6 + 6 + 2);
        let found = body.slabs.as_ref().unwrap();
        assert_eq!(found.axis, UP);
        assert_eq!(layout(found), [(0.0, 5.0, 1, 0)]);
        assert_eq!(found.levels[0].outlines[0].outer.len(), 6);
        assert!(close(volume(found), 600.0 * 5.0));
    }

    #[test]
    fn part_of_an_outline_on_an_arc_is_stated_as_that_arc() {
        let found = slabs(quarter(false)).unwrap();
        assert_eq!(layout(&found), [(0.0, 20.0, 1, 0)]);
        let outline = &found.levels[0].outlines[0];
        assert_eq!(outline.outer.len(), 8);
        let [arc] = outline.arcs.as_slice() else {
            panic!("{:?}", outline.arcs);
        };
        assert_eq!((arc.ring, arc.count), (0, 7));
        assert!(close(arc.sweep, PI / 2.0) && close(arc.radius, 10.0));
        assert!(near(arc.center, [0.0; 3]));
        let at = |i: usize| outline.outer[(arc.first + i) % 8];
        assert!(near(at(0), [10.0, 0.0, 0.0]) && near(at(6), [0.0, 10.0, 0.0]));
    }

    #[test]
    fn hard_edges_and_coarse_circles_have_no_arcs() {
        for (corners, soft, arcs) in [(24, true, 1), (24, false, 0), (6, true, 0)] {
            let found = slabs(bar(corners, soft, 10.0).0).unwrap();
            assert_eq!(found.levels[0].outlines[0].arcs.len(), arcs);
            assert_eq!(found.levels[0].outlines[0].outer.len(), corners);
        }
    }

    #[test]
    fn a_corner_on_a_straight_side_is_left_out_and_a_slight_bend_stays() {
        let node = |edge: EntityId, [x, y]: Flat| Node {
            wall: 0,
            edge,
            at: [x, y, 0.0],
            flat: [x, y],
            upright: true,
            arcs: Vec::new(),
        };
        let count = |ring: &[Flat]| {
            let nodes = ring.iter().zip(1..).map(|(&at, edge)| node(edge, at));
            straighten(nodes.collect()).map(|ring| ring.len())
        };
        let mut ring = [
            [20.0, 0.0],
            [40.0, 0.0],
            [40.0, 30.0],
            [0.0, 30.0],
            [0.0, 0.0],
            [10.0, 0.0],
        ];
        assert_eq!(count(&ring), Some(4));
        ring[0] = [20.0, -0.001];
        assert_eq!(count(&ring), Some(6));
        // Many slight bends add up, so they are not lost one by one.
        let arc = (0..=1000).map(|i| {
            let x = f64::from(i) / 1000.0;
            [x, -1e-3 * x * (1.0 - x)]
        });
        let mut ring: Vec<Flat> = arc.collect();
        ring.extend([[1.0, 1.0], [0.0, 1.0]]);
        assert!(count(&ring).unwrap() > 6);
        assert_eq!(count(&[[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]]), None);
    }
}
