//! Bodies with walls inside. Where an edge has three or more faces, the faces in the order they
//! stand around it say which sides look at each other. Walked from side to side, they enclose the
//! cells that space falls into, and each cell but the unbounded one is a solid.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::TAU;

use openskp::EntityId;

use crate::flat;
use crate::loops;
use crate::map::{
    area_vector, close, cross, dot, length, minus, Bounded, Groups, Shell, Side, FLAT,
};
use crate::partly::different;
use crate::Point;

/// Faces that turn less than this from one another around an edge, in radians, have no certain
/// order. Faces that close to one plane are joined into one elsewhere, too.
const NEAR: f64 = 1e-4;

/// Bounds the sides of faces looked at in a whole file. Past it, bodies stay as they are.
const MOST_WORK: usize = 200_000_000;

/// What [`Options::cells`](crate::Options::cells) did, counted once per part. All of it is zero when
/// that was not asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cells {
    /// Bodies with walls inside that came as several closed bodies, one for each room.
    pub divided_bodies: usize,
    /// Faces between two rooms, which the bodies on both sides have a copy of.
    pub shared_faces: usize,
}

impl Cells {
    pub(crate) fn add(&mut self, other: &Cells) {
        self.divided_bodies += other.divided_bodies;
        self.shared_faces += other.shared_faces;
    }
}

/// What a body becomes.
pub(crate) struct Split {
    /// The closed shells, in the order of their first faces.
    pub(crate) shells: Vec<Shell>,
    /// How many of them are closed.
    pub(crate) closed: usize,
    pub(crate) found: Cells,
}

/// The cells that the faces of one body divide space into, or nothing when that is not certain.
/// The body then stays as it is. `work` counts over the whole file.
pub(crate) fn split(
    piece: &[Bounded],
    stuck: &HashSet<EntityId>,
    work: &mut usize,
) -> Option<Split> {
    let sides = piece.iter().map(|face| face.edges.len());
    *work = work.saturating_add(sides.sum::<usize>());
    if *work > MOST_WORK {
        return None;
    }
    // A face without a plane has no angle, and one of these would keep its cell from being solid.
    let sound = piece.iter().all(|face| face.flaw().is_none());
    if !sound || loops::short_edge(piece.iter(), stuck).is_some() {
        return None;
    }
    let mut edges: BTreeMap<EntityId, Vec<Walk>> = BTreeMap::new();
    for (face, bounded) in piece.iter().enumerate() {
        for &side in &bounded.edges {
            edges.entry(side.edge).or_default().push(Walk { face, side });
        }
    }
    let planes: Vec<Plane> = piece.iter().map(Plane::of).collect();
    // Two for each face: its front and its back.
    let mut cells = Groups::new(2 * piece.len());
    let mut sectors: Vec<(EntityId, usize)> = Vec::new();
    for (&edge, walks) in &edges {
        meet(edge, walks, &planes, &mut cells, &mut sectors)?;
    }
    let rooms = Rooms::new(piece, &mut cells)?;
    // A solid that touches itself along an edge is none that a CAD kernel takes.
    let mut met: Vec<(EntityId, usize)> = sectors
        .into_iter()
        .map(|(edge, side)| (edge, cells.first(side)))
        .filter(|&(_, cell)| cell != rooms.outside)
        .collect();
    met.sort_unstable();
    if met.windows(2).any(|pair| matches!(pair, [a, b] if a == b)) {
        return None;
    }
    let shells = rooms.shells(piece)?;
    let shared_faces = rooms.shared(piece);
    Some(Split {
        closed: shells.len(),
        shells,
        found: Cells {
            divided_bodies: usize::from(shared_faces > 0),
            shared_faces,
        },
    })
}

/// A face as it walks along an edge.
#[derive(Clone, Copy)]
struct Walk {
    face: usize,
    side: Side,
}

impl Walk {
    /// The side of the face that is met when turning counterclockwise about the edge, away from the
    /// face, seen with the edge pointing at the viewer. A face that walks the edge forward has its
    /// front there, as a loop has the face on its left.
    fn after(&self) -> usize {
        2 * self.face + usize::from(!self.side.forward)
    }

    /// The side met when turning the other way.
    fn before(&self) -> usize {
        2 * self.face + usize::from(self.side.forward)
    }

    /// Where the edge starts and ends, whichever way the face walks it.
    fn ends(&self) -> (Point, Point) {
        let (from, to) = (self.side.from.1, self.side.to.1);
        if self.side.forward {
            (from, to)
        } else {
            (to, from)
        }
    }

    /// The direction from the edge into the face, along its plane.
    fn into_face(&self, planes: &[Plane]) -> Option<Point> {
        let plane = planes.get(self.face)?;
        let along = minus(self.side.to.1, self.side.from.1);
        unit(cross(plane.normal?, along))
    }
}

struct Plane {
    normal: Option<Point>,
    /// How far the direction of the face may be off, in radians.
    tilt: f64,
}

impl Plane {
    fn of(bounded: &Bounded) -> Plane {
        Plane {
            normal: unit(area_vector(&bounded.face.outer)),
            tilt: flat::tilt(&bounded.face),
        }
    }
}

fn unit(p: Point) -> Option<Point> {
    let size = length(p);
    (size > 0.0 && size.is_finite()).then(|| p.map(|value| value / size))
}

/// A direction around an edge, in radians, and how far it may be off.
#[derive(Clone, Copy)]
struct Angle {
    at: f64,
    off: f64,
}

impl Angle {
    /// Whether `next` surely comes after this one. False for what is no number.
    fn before(self, next: Angle) -> bool {
        next.at - self.at > NEAR + self.off + next.off
    }

    fn turned(self, by: f64) -> Angle {
        Angle {
            at: self.at + by,
            ..self
        }
    }
}

/// What angles around one edge are measured from.
struct Fan {
    right: Point,
    up: Point,
    /// How far the direction of the edge may be off.
    blur: f64,
}

impl Fan {
    fn new(first: &Walk, planes: &[Plane]) -> Option<Fan> {
        let (from, to) = first.ends();
        let edge = minus(to, from);
        let right = first.into_face(planes)?;
        let values = from.iter().chain(&to);
        let far = values.fold(0.0_f64, |far, value| far.max(value.abs()));
        Some(Fan {
            right,
            up: cross(unit(edge)?, right),
            blur: far * flat::ROUNDING / length(edge),
        })
    }

    fn angle(&self, walk: &Walk, planes: &[Plane]) -> Option<Angle> {
        let into = walk.into_face(planes)?;
        Some(Angle {
            at: dot(into, self.up).atan2(dot(into, self.right)),
            off: self.blur + planes.get(walk.face)?.tilt,
        })
    }

    /// The faces in the order they stand around the edge, or nothing when it is not certain.
    fn order(&self, walks: &[Walk], planes: &[Plane]) -> Option<Vec<(Angle, Walk)>> {
        let angles = walks
            .iter()
            .map(|walk| Some((self.angle(walk, planes)?, *walk)));
        let mut order = angles.collect::<Option<Vec<_>>>()?;
        order.sort_by(|(a, _), (b, _)| a.at.total_cmp(&b.at));
        let next = order.iter().skip(1).map(|&(angle, _)| angle);
        // After the last one comes the first again.
        let next = next.chain(order.first().map(|&(angle, _)| angle.turned(TAU)));
        let mut pairs = order.iter().zip(next);
        let certain = pairs.all(|(&(angle, _), next)| angle.before(next));
        certain.then_some(order)
    }
}

/// Joins the sides that look at each other across an edge. `sectors` gets one side for each space
/// between two faces, where there are more than two. Nothing when the order is not certain.
fn meet(
    edge: EntityId,
    walks: &[Walk],
    planes: &[Plane],
    cells: &mut Groups,
    sectors: &mut Vec<(EntityId, usize)>,
) -> Option<()> {
    let first = walks.first()?;
    // Compared exactly, as all faces take the corners of an edge from the same place.
    if walks.iter().any(|walk| walk.ends() != first.ends()) {
        return None;
    }
    // Faces come in order, so one that walks the edge twice is there twice in a row.
    let twice = |pair: &[Walk]| matches!(pair, [a, b] if a.face == b.face);
    if walks.len() < 2 || walks.windows(2).any(twice) {
        return None;
    }
    // Two faces have only one order.
    if let [a, b] = walks {
        cells.join(a.after(), b.before());
        cells.join(b.after(), a.before());
        return Some(());
    }
    let order = Fan::new(first, planes)?.order(walks, planes)?;
    let next = order.iter().cycle().skip(1);
    for ((_, walk), (_, next)) in order.iter().zip(next) {
        cells.join(walk.after(), next.before());
        sectors.push((edge, walk.after()));
    }
    Some(())
}

/// One cell, with its volume, below nothing for the unbounded one.
#[derive(Default)]
struct Room {
    /// The faces around it, each with whether its front looks into the cell.
    faces: Vec<(usize, bool)>,
    volume: f64,
    /// The areas of the faces times how far they are, beside which a volume can be nothing.
    size: f64,
}

struct Rooms {
    /// The name of the unbounded cell.
    outside: usize,
    outer: Room,
    /// The others, by name.
    inner: BTreeMap<usize, Room>,
    /// The cells in front of and behind each face.
    beside: Vec<(usize, usize)>,
}

impl Rooms {
    /// Nothing unless each face has another cell on either side, and all cells but one hold a
    /// volume.
    fn new(piece: &[Bounded], cells: &mut Groups) -> Option<Rooms> {
        let base = *piece.first()?.face.outer.first()?;
        let mut inner: BTreeMap<usize, Room> = BTreeMap::new();
        let mut beside = Vec::with_capacity(piece.len());
        for (index, bounded) in piece.iter().enumerate() {
            let (front, back) = (cells.first(2 * index), cells.first(2 * index + 1));
            if front == back {
                return None;
            }
            beside.push((front, back));
            let (volume, size) = swept(bounded, base);
            for (cell, looks_in) in [(front, true), (back, false)] {
                let room = inner.entry(cell).or_default();
                room.faces.push((index, looks_in));
                room.volume += if looks_in { -volume } else { volume };
                room.size += size;
            }
        }
        // From outside, the faces of a body enclose the rest of space, less than nothing. Another
        // such cell has its outside elsewhere: it is around something it touches in a corner only.
        let mut outside = None;
        for (&cell, room) in &inner {
            let certain = room.volume.abs() > room.size * FLAT;
            if !certain || (room.volume < 0.0 && outside.replace(cell).is_some()) {
                return None;
            }
        }
        let outside = outside?;
        Some(Rooms {
            outer: inner.remove(&outside)?,
            outside,
            inner,
            beside,
        })
    }

    /// The bounded cells as closed shells, if their volumes add up to what the outer faces hold.
    fn shells(&self, piece: &[Bounded]) -> Option<Vec<Shell>> {
        let inward = self.inward(piece)?;
        let mut out = Vec::with_capacity(self.inner.len());
        let mut volume = 0.0;
        for (room, inward) in self.inner.values().zip(inward) {
            let members: Vec<usize> = room.faces.iter().map(|&(index, _)| index).collect();
            let faces = members.iter().filter_map(|&index| piece.get(index));
            let mut faces: Vec<Bounded> = faces.cloned().collect();
            let mut closed = close(&mut faces, &members, &room.faces.iter().copied().collect())?;
            closed.inward = inward;
            volume += closed.volume;
            out.push(Shell {
                faces,
                closed: Ok(closed),
            });
        }
        let adds_up = (volume + self.outer.volume).abs() <= self.outer.size * FLAT;
        (adds_up && !out.is_empty()).then_some(out)
    }

    /// For each bounded cell, whether the file has most of the outside of its solid facing in, as a
    /// cavity has. The walls inside look both ways, so they say nothing.
    fn inward(&self, piece: &[Bounded]) -> Option<Vec<bool>> {
        let mut outward = 0.0;
        for &(index, looks_out) in &self.outer.faces {
            let area = length(area_vector(&piece.get(index)?.face.outer));
            outward += if looks_out { area } else { -area };
        }
        Some(vec![outward < 0.0; self.inner.len()])
    }

    /// How many faces of the file are between two bounded cells.
    fn shared(&self, piece: &[Bounded]) -> usize {
        let faces = piece.iter().zip(&self.beside);
        let between = faces.filter(|(_, &(a, b))| a != self.outside && b != self.outside);
        different(between.map(|(bounded, _)| bounded.source).collect())
    }
}

/// The volume between a face and `base`, and its area times how far it is.
fn swept(bounded: &Bounded, base: Point) -> (f64, f64) {
    let (mut volume, mut size) = (0.0, 0.0);
    for points in bounded.loops() {
        let Some(&on_plane) = points.first() else {
            continue;
        };
        let (area, away) = (area_vector(points), minus(on_plane, base));
        volume += dot(area, away) / 3.0;
        size += length(area) * length(away);
    }
    (volume, size)
}
