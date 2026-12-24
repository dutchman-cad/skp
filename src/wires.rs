//! Drawn lines: the edges that no face uses, joined end to end, with the arcs the file states for
//! them. Nothing is fitted to points, and no point is moved.

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::TAU;
use std::ops::Range;

use openskp::{ArcCurve, Definition, Edge, EntityId};

use crate::cylinders::{
    circle, covers, flat, turn, unit, Circle, ANGLE, LEAST_TURN, MOST_TURN, NEAR,
};
use crate::left_out::in_faces;
use crate::map::{cross, dot, length, minus, MM_PER_INCH};
use crate::tags::{Budget, Tags};
use crate::{Error, Point};

/// Edges that no face uses, joined end to end into one line without a branch.
///
/// Two edges are in one wire when they share a corner where no other such edge ends, have the same
/// tag, and are both hidden or both not. So a wire ends where three or more of them meet, and where
/// the tag changes. Edges of faces count for none of this: a line that touches a box is a wire of
/// its own.
///
/// Soft and smooth edges are in wires like any others, and are not marked: both say how the faces
/// beside an edge are shaded, and these have none. Hidden ones are kept, in wires marked
/// [`Wire::hidden`].
///
/// An edge with both ends in one place, or without a usable end, is in no wire.
/// [`LeftOut::edges`](crate::LeftOut::edges) counts it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wire {
    /// The corners in order: at least two, or three when it is closed. The first is not repeated
    /// at the end of a closed wire. The corners of arcs are here too, so that a caller can take the
    /// points alone.
    pub points: Vec<Point>,
    /// The last point is joined to the first. Other edges may still end at one of the points, as in
    /// a closed outline that one more line touches. That is not always the first point, as no
    /// arc runs on past the last one.
    pub closed: bool,
    /// The parts that are arcs or circles, in order along the wire. The rest is straight.
    pub arcs: Vec<WireArc>,
    /// The SketchUp tag (layer) of all these edges, or `None` when they are untagged.
    /// [`Document::unnamed_wires`](crate::Document::unnamed_wires) counts the wires with a tag that
    /// has no known name.
    pub layer: Option<String>,
    /// These edges are hidden in SketchUp, directly, through their tag, or through a folder it is
    /// in, as [`Body::hidden`](crate::Body::hidden).
    pub hidden: bool,
}

/// An arc, or a full circle, that the file states for some edges of a [`Wire`].
///
/// It is reported only when each corner is on the circle to a millionth of the radius, each edge
/// turns the same way by 0.001 radians to 30 degrees, and the angle is the one the file states. When
/// other edges of the same arc are not in this run, it is the part that is here. Edges that turn
/// further stay straight, so that a hexagon stays a hexagon.
///
/// A placement scaled unevenly makes it no arc.
/// [`Document::with_rigid_placements`](crate::Document::with_rigid_placements) then leaves its
/// straight edges. A mirrored placement turns the sweep the other way.
#[derive(Debug, Clone, PartialEq)]
pub struct WireArc {
    pub center: Point,
    pub radius: f64,
    /// Unit vector along the axis.
    pub axis: Point,
    /// Unit vector from the center toward the first point.
    pub start: Point,
    /// The angle covered, in radians, counterclockwise about [`WireArc::axis`] from
    /// [`WireArc::start`]. A full circle has 2 pi.
    pub sweep: f64,
    /// The straight segments it stands for. Segment `i` runs from point `i` of the wire to point
    /// `i + 1`, and the last one of a closed wire back to point 0. So the arc runs from point
    /// `segments.start` to point `segments.end`, which is point 0 when a closed wire has no such
    /// point.
    pub segments: Range<usize>,
}

impl Wire {
    /// The wire moved by the linear map `apply`. An arc that is then none is left to its straight
    /// edges. Nothing when a point ends up too large to be a number.
    pub(crate) fn transformed(self, apply: impl Fn(Point) -> Point) -> Option<Wire> {
        let points: Vec<Point> = self.points.into_iter().map(&apply).collect();
        if !points.iter().flatten().all(|value| value.is_finite()) {
            return None;
        }
        let arcs = self.arcs.iter().filter_map(|arc| arc.transformed(&apply));
        Some(Wire {
            arcs: arcs.collect(),
            points,
            ..self
        })
    }

    /// About how much memory a copy takes.
    pub(crate) fn bytes(&self) -> usize {
        size_of::<Wire>()
            + size_of_val(self.points.as_slice())
            + size_of_val(self.arcs.as_slice())
            + self.layer.as_ref().map_or(0, String::len)
    }
}

impl WireArc {
    /// The arc the file states for these corners in a row, or nothing when they don't fit it. A
    /// `full` circle has its first corner again at the end. `whole` says that no other edges are on
    /// the same arc.
    fn new(
        stated: &ArcCurve,
        corners: &[Point],
        segments: Range<usize>,
        (full, whole): (bool, bool),
    ) -> Option<WireArc> {
        let Circle {
            center,
            normal,
            radius,
        } = circle(stated)?;
        let axis = unit(normal);
        let tolerance = radius * NEAR;
        let off = |&point: &Point| {
            let from = minus(point, center);
            dot(from, axis).abs() > tolerance
                || (length(flat(from, axis)) - radius).abs() > tolerance
        };
        if corners.iter().any(off) {
            return None;
        }
        let radial = |point| flat(minus(point, center), axis);
        let (mut covered, mut way) = (0.0_f64, 0.0_f64);
        for pair in corners.windows(2) {
            let &[a, b] = pair else { continue };
            let turn = turn(radial(a), radial(b), axis);
            let step = LEAST_TURN..=MOST_TURN + ANGLE;
            if !step.contains(&turn.abs()) || turn * way < 0.0 {
                return None;
            }
            way = turn;
            covered += turn.abs();
        }
        let fits = if full {
            whole && (covered - TAU).abs() <= ANGLE && covers(stated, covered, true)
        } else if whole {
            covered < TAU - ANGLE && covers(stated, covered, false)
        } else {
            // Part of what is stated, which for a full circle in older files is no angle at all.
            let angle = (stated.end_angle - stated.start_angle).abs();
            let most = if angle <= ANGLE { TAU } else { angle.min(TAU) };
            covered < most - ANGLE
        };
        if !fits {
            return None;
        }
        // Counterclockwise about the axis, so it is turned when the corners go the other way.
        let sign = if way < 0.0 { -1.0 } else { 1.0 };
        Some(WireArc {
            center,
            radius,
            axis: axis.map(|value| value * sign),
            start: unit(radial(*corners.first()?)),
            sweep: if full { TAU } else { covered },
            segments,
        })
    }

    /// The arc moved by the linear map `apply`, which must not mirror, or nothing when it is then
    /// no part of a circle.
    fn transformed(&self, apply: impl Fn(Point) -> Point) -> Option<WireArc> {
        let (x, y) = (apply(self.start), apply(cross(self.axis, self.start)));
        let size = length(x);
        let round = (length(y) - size).abs() <= NEAR * size;
        let round = round && dot(x, y).abs() <= NEAR * size * size;
        let (center, radius) = (apply(self.center), self.radius * size);
        let sound = center.iter().all(|value| value.is_finite()) && radius.is_finite();
        if !round || !sound || size <= 0.0 || radius <= 0.0 {
            return None;
        }
        Some(WireArc {
            center,
            radius,
            axis: unit(cross(unit(x), unit(y))),
            start: unit(x),
            sweep: self.sweep,
            segments: self.segments.clone(),
        })
    }
}

/// An edge that no face uses, with two ends in two places.
struct Loose<'a> {
    ends: [(EntityId, Point); 2],
    /// The arc the file has it on.
    arc: Option<EntityId>,
    tag: Option<usize>,
    /// What the file gives for a tag without a known name.
    unnamed: Option<&'a str>,
    hidden: bool,
}

impl<'a> Loose<'a> {
    fn new(definition: &Definition, edge: &'a Edge, tags: &Tags) -> Option<Self> {
        let end = |id: EntityId| {
            let vertex = definition.vertices.get(&id)?;
            let point = [vertex.x, vertex.y, vertex.z].map(|value| value * MM_PER_INCH);
            let usable = point.iter().all(|value| value.is_finite());
            usable.then_some((id, point))
        };
        let ends = [end(edge.v1_id)?, end(edge.v2_id)?];
        let [(_, from), (_, to)] = ends;
        // The same corner twice, or two corners in one place.
        if from == to {
            return None;
        }
        let tag = tags.named(&edge.layer);
        let unnamed = tag.is_none() && !edge.layer.is_empty();
        Some(Loose {
            ends,
            arc: edge.curve_id.filter(|id| definition.arcs.contains_key(id)),
            tag,
            unnamed: unnamed.then_some(edge.layer.as_str()),
            hidden: edge.hidden || tags.hidden(tag),
        })
    }

    fn looks_like(&self, other: &Loose) -> bool {
        (self.tag, self.unnamed, self.hidden) == (other.tag, other.unnamed, other.hidden)
    }

    /// Its ends, in the direction it is walked in.
    fn walked(&self, forward: bool) -> [(EntityId, Point); 2] {
        let [from, to] = self.ends;
        if forward {
            [from, to]
        } else {
            [to, from]
        }
    }
}

/// The loose edges that end at one corner: how many, and the first and the last of them.
struct Meeting {
    count: usize,
    edges: [usize; 2],
}

/// One edge of a chain, and whether it is walked from its first end to its second.
type Step = (usize, bool);

/// The loose edges of one definition, and which of them are in a chain by now.
struct Chains<'a> {
    loose: Vec<Loose<'a>>,
    meetings: HashMap<EntityId, Meeting>,
    taken: Vec<bool>,
}

impl<'a> Chains<'a> {
    fn new(loose: Vec<Loose<'a>>) -> Self {
        let mut meetings: HashMap<EntityId, Meeting> = HashMap::new();
        for (index, edge) in loose.iter().enumerate() {
            for (corner, _) in edge.ends {
                let meeting = meetings.entry(corner).or_insert(Meeting {
                    count: 0,
                    edges: [index; 2],
                });
                meeting.count += 1;
                let [_, last] = &mut meeting.edges;
                *last = index;
            }
        }
        Chains {
            taken: vec![false; loose.len()],
            loose,
            meetings,
        }
    }

    /// The step that goes on after this one, if the chain does not end there.
    fn after(&self, (at, forward): Step) -> Option<Step> {
        let edge = self.loose.get(at)?;
        let [_, (corner, _)] = edge.walked(forward);
        let meeting = self.meetings.get(&corner)?;
        if meeting.count != 2 {
            return None;
        }
        let [one, two] = meeting.edges;
        let next = if one == at { two } else { one };
        let other = self.loose.get(next)?;
        let [(start, _), _] = other.ends;
        edge.looks_like(other).then_some((next, start == corner))
    }

    /// The chain from this step on, up to its end, or all the way around.
    fn walk(&mut self, first: Step) -> Vec<Step> {
        let mut steps = Vec::new();
        let mut next = Some(first);
        while let Some(step) = next {
            match self.taken.get_mut(step.0) {
                Some(taken) if !*taken => *taken = true,
                _ => break,
            }
            steps.push(step);
            next = self.after(step);
        }
        steps
    }

    /// Every edge in one chain. Each is walked once, so this takes linear time.
    fn all(&mut self) -> Vec<Vec<Step>> {
        let mut out = Vec::new();
        for at in 0..self.loose.len() {
            // Only from an end: nothing goes on the other way.
            let ends = |forward: &bool| self.after((at, !*forward)).is_none();
            let Some(forward) = [true, false].into_iter().find(ends) else {
                continue;
            };
            let steps = self.walk((at, forward));
            // Empty when it was walked from its other end.
            if !steps.is_empty() {
                out.push(steps);
            }
        }
        // What is left goes around.
        for at in 0..self.loose.len() {
            let steps = self.walk((at, true));
            if !steps.is_empty() {
                out.push(steps);
            }
        }
        out
    }

    /// The first and the last corner of a chain are one.
    fn goes_around(&self, steps: &[Step]) -> bool {
        let ends = |step: Option<&Step>| {
            let &(at, forward) = step?;
            Some(self.loose.get(at)?.walked(forward))
        };
        match (ends(steps.first()), ends(steps.last())) {
            (Some([(from, _), _]), Some([_, (to, _)])) => from == to,
            _ => false,
        }
    }

    fn arc(&self, step: Option<&Step>) -> Option<EntityId> {
        self.loose.get(step?.0)?.arc
    }
}

/// The wires of a definition, when they are asked for.
pub(crate) fn find(
    definition: &Definition,
    tags: &Tags,
    budget: &mut Budget,
) -> Result<Vec<Wire>, Error> {
    if !budget.wires {
        return Ok(Vec::new());
    }
    let used = in_faces(definition);
    let edges = definition.edges.iter();
    let edges = edges.filter(|(id, _)| !used.contains(*id));
    let loose: Vec<Loose> = edges
        .filter_map(|(_, edge)| Loose::new(definition, edge, tags))
        .collect();
    if loose.is_empty() {
        return Ok(Vec::new());
    }
    budget.wire_edges += loose.len();
    // How many edges the file has on each arc, those of faces included.
    let mut on_arcs: HashMap<EntityId, usize> = HashMap::new();
    if !definition.arcs.is_empty() {
        for id in definition.edges.values().filter_map(|edge| edge.curve_id) {
            *on_arcs.entry(id).or_default() += 1;
        }
    }
    let mut chains = Chains::new(loose);
    let mut out = Vec::new();
    for steps in chains.all() {
        let around = chains.goes_around(&steps);
        let closed = around && steps.len() >= 3;
        // Two edges between the same two corners enclose nothing.
        let pieces: Vec<Vec<Step>> = if around && !closed {
            steps.into_iter().map(|step| vec![step]).collect()
        } else {
            vec![steps]
        };
        for steps in pieces {
            let arcs = (&definition.arcs, &on_arcs);
            out.extend(wire(&chains, arcs, steps, closed, tags, budget)?);
        }
    }
    Ok(out)
}

/// One chain as a wire. `on_arcs` has the number of edges on each of the arcs.
fn wire(
    chains: &Chains,
    (arcs_stated, on_arcs): (&BTreeMap<EntityId, ArcCurve>, &HashMap<EntityId, usize>),
    mut steps: Vec<Step>,
    closed: bool,
    tags: &Tags,
    budget: &mut Budget,
) -> Result<Option<Wire>, Error> {
    if closed {
        // Started where one arc ends, so that none goes on past the last point.
        let last = chains.arc(steps.last());
        let befores = std::iter::once(last).chain(steps.iter().map(|step| chains.arc(Some(step))));
        let mut pairs = befores.zip(&steps);
        let start = pairs.position(|(before, step)| before != chains.arc(Some(step)));
        steps.rotate_left(start.unwrap_or(0));
    }
    let Some(first) = steps.first().and_then(|step| chains.loose.get(step.0)) else {
        return Ok(None);
    };
    // With the first corner again at the end of a closed wire, for the arcs.
    let mut points: Vec<Point> = Vec::with_capacity(steps.len() + 1);
    for &(at, forward) in &steps {
        let Some(edge) = chains.loose.get(at) else {
            continue;
        };
        let [(_, from), (_, to)] = edge.walked(forward);
        if points.is_empty() {
            points.push(from);
        }
        points.push(to);
    }
    let mut arcs = Vec::new();
    let mut start = 0;
    for run in steps.chunk_by(|a, b| chains.arc(Some(a)) == chains.arc(Some(b))) {
        let segments = start..start + run.len();
        start = segments.end;
        let Some(id) = chains.arc(run.first()) else {
            continue;
        };
        let full = closed && run.len() == steps.len();
        let whole = on_arcs.get(&id) == Some(&run.len());
        let stated = arcs_stated.get(&id);
        let corners = points.get(segments.start..=segments.end);
        let found = stated
            .zip(corners)
            .and_then(|(stated, corners)| WireArc::new(stated, corners, segments, (full, whole)));
        arcs.extend(found);
    }
    if closed {
        points.pop();
        points.shrink_to_fit();
    }
    arcs.shrink_to_fit();
    budget.unnamed_wires += usize::from(first.unnamed.is_some());
    Ok(Some(Wire {
        points,
        closed,
        arcs,
        layer: budget.keep(tags.name(first.tag))?,
        hidden: first.hidden,
    }))
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use openskp::{Instance, Layer, SkpModel};

    use super::*;
    use crate::map::tests::{box_faces, corners, shape};
    use crate::{Document, LeftOut, Limits, Options};

    const TAGS: [&str; 4] = ["Layer0", "Cut", "Engrave", "Off"];

    /// Edges to draw, in millimeters. Corners in the same place are one, as in a SketchUp file.
    #[derive(Default)]
    struct Drawing {
        definition: Definition,
        known: HashMap<[u64; 3], EntityId>,
    }

    impl Drawing {
        /// A corner of its own, even where there is one already.
        fn corner(&mut self, point: Point) -> EntityId {
            let id = self.definition.vertices.len() as EntityId + 1;
            let [x, y, z] = point.map(|value| value / MM_PER_INCH);
            let vertex = openskp::Vertex { id, x, y, z };
            self.definition.vertices.insert(id, vertex);
            id
        }

        fn at(&mut self, point: Point) -> EntityId {
            let key = point.map(|value| (value + 0.0).to_bits());
            if let Some(&id) = self.known.get(&key) {
                return id;
            }
            let id = self.corner(point);
            self.known.insert(key, id);
            id
        }

        fn edge(&mut self, v1_id: EntityId, v2_id: EntityId) -> &mut Edge {
            let id = self.definition.edges.len() as EntityId + 1;
            let edge = Edge {
                id,
                v1_id,
                v2_id,
                ..Default::default()
            };
            self.definition.edges.entry(id).or_insert(edge)
        }

        /// The IDs of the edges along these points.
        fn line(&mut self, points: &[Point]) -> Vec<EntityId> {
            let ids: Vec<EntityId> = points.iter().map(|&point| self.at(point)).collect();
            let pairs = ids.windows(2);
            pairs.map(|pair| self.edge(pair[0], pair[1]).id).collect()
        }

        fn change(&mut self, ids: &[EntityId], change: impl Fn(&mut Edge)) {
            for id in ids {
                change(self.definition.edges.get_mut(id).unwrap());
            }
        }

        /// An arc about the vertical through `center`, in `n` edges, and its points.
        fn arc(&mut self, center: Point, radius: f64, sweep: f64, n: usize) -> Vec<Point> {
            let full = sweep == TAU;
            let points: Vec<Point> = (0..=n)
                .map(|i| {
                    let i = if full { i % n } else { i };
                    let (sin, cos) = (sweep * i as f64 / n as f64).sin_cos();
                    let [x, y, z] = center;
                    [x + radius * cos, y + radius * sin, z]
                })
                .collect();
            let ids = self.line(&points);
            let curve = self.definition.arcs.len() as EntityId + 1;
            self.change(&ids, |edge| edge.curve_id = Some(curve));
            let inches = |value: f64| value / MM_PER_INCH;
            let arc = ArcCurve {
                center: center.map(inches),
                normal: [0.0, 0.0, 1.0],
                x_axis: [inches(radius), 0.0, 0.0],
                y_axis: [0.0, inches(radius), 0.0],
                start_angle: 0.0,
                end_angle: sweep,
            };
            self.definition.arcs.insert(curve, arc);
            points
        }

        fn model(self) -> SkpModel {
            let mut model = SkpModel::default();
            for name in TAGS {
                model.layers.push(Layer {
                    name: name.into(),
                    hidden: name == "Off",
                    ..Default::default()
                });
            }
            *model.root_mut() = self.definition;
            model
        }

        fn read(self) -> Document {
            read(&self.model(), true)
        }

        fn wires(self) -> Vec<Wire> {
            let mut doc = self.read();
            assert_eq!(doc.root, Some(0));
            doc.parts.remove(0).wires
        }
    }

    fn read(model: &SkpModel, wires: bool) -> Document {
        let options = Options {
            wires,
            ..Options::default()
        };
        crate::map::document(model, &Limits::default(), &options).unwrap()
    }

    fn near(a: Point, b: Point) -> bool {
        length(minus(a, b)) < 1e-6
    }

    /// Where an arc is at the end of its sweep.
    fn end(arc: &WireArc) -> Point {
        let (sin, cos) = arc.sweep.sin_cos();
        let up = cross(arc.axis, arc.start);
        [0, 1, 2].map(|i| arc.center[i] + arc.radius * (cos * arc.start[i] + sin * up[i]))
    }

    /// Checks that the arcs of a wire run from and to the points they say.
    fn check_arcs(wire: &Wire) {
        for arc in &wire.arcs {
            let first = wire.points[arc.segments.start];
            let last = wire.points[arc.segments.end % wire.points.len()];
            let start = [0, 1, 2].map(|i| arc.center[i] + arc.radius * arc.start[i]);
            assert!(near(start, first), "{start:?} {first:?}");
            assert!(near(end(arc), last), "{:?} {last:?}", end(arc));
        }
    }

    const PATH: [Point; 4] = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 5.0, 0.0],
        [20.0, 5.0, 3.0],
    ];

    const SQUARE: [Point; 4] = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
    ];

    fn around(points: &[Point]) -> Vec<Point> {
        points.iter().chain(points.first()).copied().collect()
    }

    #[test]
    fn a_line_with_corners_is_one_open_wire() {
        let mut drawing = Drawing::default();
        // Drawn out of order, and one edge the other way around.
        drawing.line(&PATH[2..]);
        drawing.line(&[PATH[1], PATH[0]]);
        drawing.line(&PATH[1..3]);
        let wires = drawing.wires();
        assert_eq!(wires.len(), 1);
        let wire = &wires[0];
        assert!(!wire.closed && !wire.hidden && wire.arcs.is_empty());
        assert_eq!(wire.layer, None);
        assert_eq!(wire.points.len(), 4);
        let mut points = wire.points.clone();
        if !near(points[0], PATH[0]) {
            points.reverse();
        }
        assert!(points.iter().zip(PATH).all(|(&a, b)| near(a, b)));
    }

    #[test]
    fn a_rectangle_is_a_closed_wire() {
        let mut drawing = Drawing::default();
        drawing.line(&around(&SQUARE));
        let doc = drawing.read();
        assert_eq!(doc.left_out, LeftOut::default());
        assert!(doc.parts[0].bodies.is_empty());
        let wires = &doc.parts[0].wires;
        assert_eq!(wires.len(), 1);
        assert!(wires[0].closed);
        assert_eq!(wires[0].points.len(), 4);
        assert!(wires[0].arcs.is_empty());
    }

    #[test]
    fn a_circle_is_one_arc_all_the_way_around() {
        for stated in [TAU, 0.0] {
            let mut drawing = Drawing::default();
            drawing.arc([5.0, 6.0, 7.0], 4.0, TAU, 24);
            // Older files give a full circle no angle.
            for arc in drawing.definition.arcs.values_mut() {
                arc.end_angle = stated;
            }
            let wires = drawing.wires();
            assert_eq!(wires.len(), 1);
            assert!(wires[0].closed);
            assert_eq!(wires[0].points.len(), 24);
            let [arc] = wires[0].arcs.as_slice() else {
                panic!("{:?}", wires[0].arcs);
            };
            assert!(near(arc.center, [5.0, 6.0, 7.0]));
            assert!((arc.radius - 4.0).abs() < 1e-9);
            assert_eq!((arc.sweep, arc.segments.clone()), (TAU, 0..24));
            check_arcs(&wires[0]);
        }
    }

    #[test]
    fn an_arc_between_two_lines_is_part_of_their_wire() {
        let mut drawing = Drawing::default();
        let arc = drawing.arc([0.0; 3], 10.0, PI / 2.0, 12);
        drawing.line(&[[10.0, -20.0, 0.0], arc[0]]);
        drawing.line(&[arc[12], [-20.0, 10.0, 0.0]]);
        let wires = drawing.wires();
        assert_eq!(wires.len(), 1);
        assert!(!wires[0].closed);
        assert_eq!(wires[0].points.len(), 15);
        let [arc] = wires[0].arcs.as_slice() else {
            panic!("{:?}", wires[0].arcs);
        };
        assert_eq!(arc.segments, 1..13);
        assert!((arc.sweep - PI / 2.0).abs() < 1e-9);
        check_arcs(&wires[0]);
    }

    #[test]
    fn a_closed_wire_does_not_start_inside_an_arc() {
        let mut drawing = Drawing::default();
        // The first edge in the file is one in the middle of the arc.
        let points = drawing.arc([0.0; 3], 10.0, PI, 12);
        let curve = std::mem::take(&mut drawing.definition.edges);
        for (index, (_, mut edge)) in curve.into_iter().enumerate() {
            edge.id = (index as EntityId + 6) % 12 + 1;
            drawing.definition.edges.insert(edge.id, edge);
        }
        drawing.line(&[points[12], [-10.0, -5.0, 0.0], [10.0, -5.0, 0.0], points[0]]);
        let wires = drawing.wires();
        assert_eq!(wires.len(), 1);
        assert!(wires[0].closed);
        assert_eq!(wires[0].points.len(), 15);
        assert_eq!(wires[0].arcs.len(), 1);
        assert_eq!(wires[0].arcs[0].segments.len(), 12);
        check_arcs(&wires[0]);
    }

    #[test]
    fn a_line_that_touches_an_outline_inside_an_arc_leaves_both_whole() {
        let mut drawing = Drawing::default();
        let points = drawing.arc([0.0; 3], 10.0, PI, 12);
        drawing.line(&[points[12], [-10.0, -5.0, 0.0], [10.0, -5.0, 0.0], points[0]]);
        // Three edges meet in the middle of the arc, so the outline is walked from there.
        drawing.line(&[points[6], [0.0, 30.0, 0.0]]);
        let wires = drawing.wires();
        assert_eq!(wires.len(), 2);
        let outline = wires.iter().find(|wire| wire.closed).unwrap();
        assert_eq!(outline.points.len(), 15);
        assert_eq!(outline.arcs.len(), 1);
        assert_eq!(outline.arcs[0].segments.len(), 12);
        assert!((outline.arcs[0].sweep - PI).abs() < 1e-9);
        check_arcs(outline);
        assert!(!near(outline.points[0], points[6]));
        let line = wires.iter().find(|wire| !wire.closed).unwrap();
        assert_eq!(line.points.len(), 2);
    }

    #[test]
    fn corners_off_the_arc_and_hexagons_stay_straight() {
        let mut moved = Drawing::default();
        moved.arc([0.0; 3], 10.0, PI, 12);
        moved.definition.vertices.get_mut(&5).unwrap().x += 0.001;
        let mut hexagon = Drawing::default();
        hexagon.arc([0.0; 3], 10.0, TAU, 6);
        // The file states another angle than its edges cover.
        let mut short = Drawing::default();
        short.arc([0.0; 3], 10.0, PI, 12);
        short.definition.arcs.get_mut(&1).unwrap().end_angle = 3.0;
        // Scaled unevenly in the file.
        let mut oval = Drawing::default();
        oval.arc([0.0; 3], 10.0, PI, 12);
        oval.definition.arcs.get_mut(&1).unwrap().y_axis[1] *= 2.0;
        for (drawing, points) in [(moved, 13), (hexagon, 6), (short, 13), (oval, 13)] {
            let wires = drawing.wires();
            assert_eq!(wires.len(), 1);
            assert_eq!(wires[0].points.len(), points);
            assert!(wires[0].arcs.is_empty(), "{:?}", wires[0].arcs);
        }
    }

    #[test]
    fn a_wire_ends_where_three_lines_meet() {
        let mut drawing = Drawing::default();
        for end in [[10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0]] {
            let middle = end.map(|value| value / 2.0 + 1.0);
            drawing.line(&[[0.0; 3], middle, end]);
        }
        let wires = drawing.wires();
        assert_eq!(wires.len(), 3);
        for wire in &wires {
            assert_eq!((wire.points.len(), wire.closed), (3, false));
        }
    }

    #[test]
    fn a_circle_cut_by_two_lines_is_two_arcs() {
        let mut drawing = Drawing::default();
        let points = drawing.arc([0.0; 3], 10.0, TAU, 24);
        drawing.line(&[points[0], [30.0, 0.0, 0.0]]);
        let touched = drawing.definition.clone();
        drawing.line(&[points[6], [0.0, 30.0, 0.0]]);
        let mut wires = drawing.wires();
        wires.sort_by_key(|wire| wire.points.len());
        let counts: Vec<_> = wires.iter().map(|wire| wire.points.len()).collect();
        assert_eq!(counts, [2, 2, 7, 19]);
        for (wire, sweep) in wires.iter().skip(2).zip([PI / 2.0, PI * 1.5]) {
            assert!(!wire.closed);
            assert_eq!(wire.arcs.len(), 1);
            assert!((wire.arcs[0].sweep - sweep).abs() < 1e-9);
            check_arcs(wire);
        }

        // One line leaves the circle whole.
        let drawing = Drawing {
            definition: touched,
            ..Drawing::default()
        };
        let wires = drawing.wires();
        assert_eq!(wires.len(), 2);
        let circle = wires.iter().find(|wire| wire.closed).unwrap();
        assert_eq!(circle.points.len(), 24);
        assert_eq!(circle.arcs[0].sweep, TAU);
    }

    #[test]
    fn a_line_that_touches_a_box_is_a_wire_and_the_box_has_none() {
        let mut definition = shape(&corners([0.0; 3], [1.0; 3]), &box_faces(0));
        let far = openskp::Vertex {
            id: 100,
            x: 2.0,
            y: 2.0,
            z: 2.0,
        };
        definition.vertices.insert(100, far);
        let edge = Edge {
            id: 100,
            v1_id: 8,
            v2_id: 100,
            ..Default::default()
        };
        definition.edges.insert(100, edge);
        let mut model = SkpModel::default();
        *model.root_mut() = definition;
        let plain = read(&model, false);
        assert_eq!(plain.left_out.edges, 1);
        assert!(plain.parts[0].wires.is_empty());
        let doc = read(&model, true);
        assert_eq!(doc.left_out.edges, 0);
        assert_eq!(doc.parts[0].bodies, plain.parts[0].bodies);
        assert!(doc.parts[0].bodies[0].closed);
        let wires = &doc.parts[0].wires;
        assert_eq!(wires.len(), 1);
        assert_eq!(wires[0].points, [[25.4; 3], [50.8; 3]]);
    }

    #[test]
    fn a_wire_ends_where_the_tag_changes() {
        let mut drawing = Drawing::default();
        let ids = drawing.line(&PATH);
        drawing.change(&ids[..2], |edge| edge.layer = "Cut".into());
        drawing.change(&ids[2..], |edge| edge.layer = "Engrave".into());
        let wires = drawing.wires();
        let looks: Vec<_> = wires
            .iter()
            .map(|wire| (wire.layer.as_deref(), wire.points.len()))
            .collect();
        assert_eq!(looks, [(Some("Cut"), 3), (Some("Engrave"), 2)]);
    }

    #[test]
    fn a_tag_without_a_name_is_counted() {
        let mut drawing = Drawing::default();
        let ids = drawing.line(&PATH);
        drawing.change(&ids[..1], |edge| edge.layer = "77".into());
        drawing.change(&ids[1..2], |edge| edge.layer = "Layer0".into());
        let doc = drawing.read();
        assert_eq!(doc.unnamed_wires, 1);
        // Without a tag and on the tag of the untagged are the same.
        let points = doc.parts[0].wires.iter().map(|wire| wire.points.len());
        assert_eq!(points.collect::<Vec<_>>(), [2, 3]);
        assert!(doc.parts[0].wires.iter().all(|wire| wire.layer.is_none()));
    }

    #[test]
    fn hidden_edges_are_marked_and_soft_ones_are_like_others() {
        let mut drawing = Drawing::default();
        let ids = drawing.line(&PATH);
        drawing.change(&ids[..1], |edge| edge.hidden = true);
        drawing.change(&ids[1..2], |edge| edge.soft = true);
        drawing.change(&ids[2..], |edge| edge.smooth = true);
        let off = drawing.line(&[[0.0, 0.0, 50.0], [1.0, 0.0, 50.0]]);
        drawing.change(&off, |edge| edge.layer = "Off".into());
        let doc = drawing.read();
        assert_eq!(doc.left_out.edges, 0);
        let looks: Vec<_> = doc.parts[0]
            .wires
            .iter()
            .map(|wire| (wire.hidden, wire.layer.as_deref(), wire.points.len()))
            .collect();
        assert_eq!(
            looks,
            [(true, None, 2), (false, None, 3), (true, Some("Off"), 2)]
        );
    }

    #[test]
    fn edges_without_a_length_or_an_end_are_left_out_and_counted() {
        let mut drawing = Drawing::default();
        drawing.line(&PATH);
        let (a, b) = (
            drawing.corner([1.0, 1.0, 1.0]),
            drawing.corner([1.0, 1.0, 1.0]),
        );
        drawing.edge(a, a);
        drawing.edge(a, b);
        drawing.edge(a, 999);
        let lost = drawing.corner([f64::NAN, 0.0, 0.0]);
        drawing.edge(a, lost);
        let doc = drawing.read();
        assert_eq!(doc.left_out.edges, 4);
        assert_eq!(doc.parts[0].wires.len(), 1);
        assert_eq!(doc.parts[0].wires[0].points.len(), 4);
    }

    #[test]
    fn only_edges_without_a_length_leave_nothing_at_the_root() {
        let mut drawing = Drawing::default();
        let a = drawing.corner([1.0; 3]);
        drawing.edge(a, a);
        let doc = drawing.read();
        assert_eq!((doc.root, doc.parts.len()), (None, 0));
        assert_eq!(doc.left_out.edges, 1);
    }

    #[test]
    fn two_edges_between_the_same_corners_are_two_wires() {
        let mut drawing = Drawing::default();
        let (a, b) = (drawing.corner([0.0; 3]), drawing.corner([1.0; 3]));
        drawing.edge(a, b);
        drawing.edge(b, a);
        let wires = drawing.wires();
        assert_eq!(wires.len(), 2);
        assert!(wires.iter().all(|wire| !wire.closed));
        assert!(wires.iter().all(|wire| wire.points.len() == 2));
    }

    #[test]
    fn many_edges_in_one_point_and_a_long_line_are_read() {
        const MANY: usize = 100_000;
        let mut star = Drawing::default();
        for i in 0..MANY {
            star.line(&[[0.0; 3], [1.0, i as f64, 0.0]]);
        }
        assert_eq!(star.wires().len(), MANY);
        let mut long = Drawing::default();
        let points: Vec<Point> = (0..MANY).map(|i| [i as f64, 0.0, 0.0]).collect();
        long.line(&points);
        let wires = long.wires();
        assert_eq!(wires.len(), 1);
        assert_eq!(wires[0].points.len(), MANY);
    }

    #[test]
    fn a_name_on_many_wires_counts_toward_the_limit() {
        let mut drawing = Drawing::default();
        for i in 0..100 {
            let x = f64::from(i);
            let ids = drawing.line(&[[x, 0.0, 0.0], [x, 1.0, 0.0]]);
            drawing.change(&ids, |edge| edge.layer = "Engrave".into());
        }
        let model = drawing.model();
        let limits = Limits {
            max_name_bytes: 500,
            ..Limits::default()
        };
        let options = Options {
            wires: true,
            ..Options::default()
        };
        let refused = crate::map::document(&model, &limits, &options);
        assert!(matches!(refused, Err(Error::TooComplex { .. })));
        let plain = crate::map::document(&model, &limits, &Options::default());
        assert!(plain.is_ok());
    }

    /// A drawing in a component, placed with each of these scales along x, y, and z.
    fn placed(drawing: Drawing, scales: &[[f64; 3]]) -> Document {
        let mut model = drawing.model();
        let mut definition = std::mem::take(model.root_mut());
        definition.id = 1;
        model.definitions.insert(1, definition);
        for &[x, y, z] in scales {
            model.root_mut().instances.push(Instance {
                ref_idx: Some(1),
                matrix: vec![x, 0.0, 0.0, 0.0, y, 0.0, 0.0, 0.0, z, 0.0, 0.0, 0.0, 1.0],
                ..Default::default()
            });
        }
        read(&model, true)
    }

    #[test]
    fn placed_copies_share_wires_and_an_uneven_scale_takes_the_arcs() {
        let mut drawing = Drawing::default();
        let arc = drawing.arc([0.0; 3], 10.0, PI / 2.0, 12);
        drawing.line(&[[10.0, -20.0, 0.0], arc[0]]);
        let scales = [
            [1.0, 1.0, 1.0],
            [-1.0, 1.0, 1.0],
            [2.0, 1.0, 1.0],
            [3.0, 3.0, 3.0],
            [1.0, 1.0, 5.0],
        ];
        let doc = placed(drawing, &scales);
        assert_eq!((doc.root, doc.parts.len()), (None, 1));
        assert_eq!(doc.instances.len(), 5);
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        let part = |i: usize| rigid.instances[i].part;
        assert_eq!(part(0), part(1));
        assert_eq!(rigid.parts.len(), 4);
        let wire = |i: usize| &rigid.parts[part(i)].wires[0];
        assert_eq!(wire(0), &doc.parts[0].wires[0]);

        let stretched = wire(2);
        assert!(stretched.arcs.is_empty());
        assert_eq!(stretched.points.len(), 14);
        let before = &doc.parts[0].wires[0].points;
        for (&[x, y, z], &after) in before.iter().zip(&stretched.points) {
            assert!(near([2.0 * x, y, z], after));
        }

        let larger = &wire(3).arcs[0];
        assert!((larger.radius - 30.0).abs() < 1e-6);
        check_arcs(wire(3));
        // Stretched only along its axis, it is the same arc.
        assert!((wire(4).arcs[0].radius - 10.0).abs() < 1e-6);
        check_arcs(wire(4));
    }

    #[test]
    fn wires_count_toward_the_copies() {
        let mut drawing = Drawing::default();
        let points: Vec<Point> = (0..1000).map(|i| [f64::from(i), 0.0, 0.0]).collect();
        drawing.line(&points);
        let scales: Vec<[f64; 3]> = (2..12).map(|s| [f64::from(s); 3]).collect();
        let doc = placed(drawing, &scales);
        let limits = Limits {
            max_copied_bytes: 100_000,
            ..Limits::default()
        };
        assert!(matches!(
            doc.with_rigid_placements(&limits),
            Err(Error::TooComplex { .. })
        ));
        assert!(doc.with_rigid_placements(&Limits::default()).is_ok());
    }

    #[test]
    fn without_the_option_nothing_changes() {
        let mut drawing = Drawing::default();
        drawing.line(&around(&SQUARE));
        let doc = read(&drawing.model(), false);
        assert!(doc.parts.is_empty());
        assert_eq!((doc.root, doc.left_out.edges), (None, 4));
    }
}
