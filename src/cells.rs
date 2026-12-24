//! Bodies with walls inside. Where an edge has three or more faces, the faces in the order they
//! stand around it say which sides look at each other. Walked from side to side, they enclose the
//! cells that space falls into, and each cell but the unbounded one is a solid.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::TAU;

use openskp::EntityId;

use crate::flat;
use crate::loops;
use crate::map::{
    area_vector, close, corner, cross, dot, length, middle, minus, Bounded, Groups, Shell, Side,
    FLAT,
};
use crate::partly::different;
use crate::{Open, OpenReason, Point};

/// Faces that turn less than this from one another around an edge, in radians, have no certain
/// order. Faces that close to one plane are joined into one elsewhere, too.
const NEAR: f64 = 1e-4;

/// How much the areas of two faces over the same edges may differ, beside the area.
const SAME_AREA: f64 = 1e-6;

/// Bounds the sides of faces looked at in a whole file. Past it, bodies stay as they are.
const MOST_WORK: usize = 200_000_000;

/// What [`Options::cells`](crate::Options::cells) did, counted once per part. All of it is zero when
/// that was not asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cells {
    /// Bodies with walls inside that came as several closed bodies, one for each room.
    pub divided_bodies: usize,
    /// Bodies that came as several, as solids in them touch along edges only. One with walls inside,
    /// too, is also in [`Cells::divided_bodies`].
    pub touching_bodies: usize,
    /// Faces between two rooms, which the bodies on both sides have a copy of.
    pub shared_faces: usize,
    /// Faces of walls that end inside a room, with a free edge, and so divide nothing. They are
    /// surface bodies now, beside the closed body around them.
    pub loose_faces: usize,
    /// Faces that lay exactly on another one, over the same edges, and were left out, as the body
    /// closes with one of them. The one that stays is one that shows, if any does, and then one with
    /// paint. The tag and paint of the others are lost.
    pub doubled_faces: usize,
}

impl Cells {
    pub(crate) fn add(&mut self, other: &Cells) {
        self.divided_bodies += other.divided_bodies;
        self.touching_bodies += other.touching_bodies;
        self.shared_faces += other.shared_faces;
        self.loose_faces += other.loose_faces;
        self.doubled_faces += other.doubled_faces;
    }
}

/// What a body becomes.
pub(crate) struct Split {
    /// The closed shells, in the order of their first faces, and then the loose walls.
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
    let mut edges: BTreeMap<EntityId, Vec<Walk>> = BTreeMap::new();
    let doubles = doubles(piece);
    let singles = piece.iter().zip(&doubles).enumerate();
    for (face, (bounded, _)) in singles.filter(|(_, (_, of))| of.is_none()) {
        for &side in &bounded.edges {
            edges.entry(side.edge).or_default().push(Walk { face, side });
        }
    }
    let roles = roles(piece, &edges, &doubles);
    let kept = piece.iter().zip(&roles);
    let kept = kept.filter(|(_, role)| **role == Role::Kept);
    let mut kept = kept.map(|(face, _)| face);
    // A face without a plane has no angle, and one of these would keep its cell from being solid.
    let short = loops::short_edge(kept.clone(), stuck);
    if short.is_some() || kept.any(|face| face.flaw().is_some()) {
        return None;
    }
    let planes: Vec<Plane> = piece.iter().map(Plane::of).collect();
    // Two for each face: its front and its back.
    let mut cells = Groups::new(2 * piece.len());
    let mut sectors: Vec<(EntityId, usize)> = Vec::new();
    let mut walls = Walls {
        groups: Groups::new(piece.len()),
        hung: Vec::new(),
    };
    for (&edge, walks) in &edges {
        let has = |walk: &&Walk, role| roles.get(walk.face) == Some(&role);
        let kept = walks.iter().filter(|walk| has(walk, Role::Kept));
        let loose = walks.iter().filter(|walk| has(walk, Role::Loose));
        let kept: Vec<Walk> = kept.copied().collect();
        let loose: Vec<Walk> = loose.copied().collect();
        if kept.is_empty() {
            walls.join(loose.iter().map(|walk| (walk.face, 0)));
            continue;
        }
        let wanted = !loose.is_empty();
        let order = meet(edge, &kept, &planes, &mut cells, &mut sectors, wanted)?;
        let space = |walk: &Walk| order.as_ref()?.space(walk, &planes);
        let hung = loose.iter().map(|walk| Some((walk.face, space(walk)?)));
        let hung = hung.collect::<Option<Vec<_>>>()?;
        walls.join(hung.iter().copied());
        walls.hung.extend(hung);
    }
    let rooms = Rooms::new(piece, &roles, &mut cells)?;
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
    let mut solids = rooms.solids();
    let mut shells = rooms.shells(piece, &mut solids)?;
    let closed = shells.len();
    let loose = walls.shells(piece, &roles, &rooms, &shells, &mut cells)?;
    let loose_faces = loose.iter().flat_map(|shell| &shell.faces);
    let loose_faces = different(loose_faces.map(|face| face.source).collect());
    shells.extend(loose);
    let shared_faces = rooms.shared(piece);
    let dropped = piece.iter().zip(&roles).filter(|(_, role)| {
        matches!(role, Role::Double(of) if roles.get(*of) == Some(&Role::Kept))
    });
    let doubled_faces = different(dropped.map(|(face, _)| face.source).collect());
    Some(Split {
        closed,
        shells,
        found: Cells {
            divided_bodies: usize::from(shared_faces > 0),
            touching_bodies: usize::from((0..closed).any(|room| solids.first(room) != 0)),
            shared_faces,
            loose_faces,
            doubled_faces,
        },
    })
}

/// What a face of the body is to its cells.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// It is around a cell.
    Kept,
    /// It has a free edge, or would have one without other loose faces.
    Loose,
    /// It lies on this other one, which stands for both.
    Double(usize),
}

/// For each face that lies exactly on another one, that other one.
fn doubles(piece: &[Bounded]) -> Vec<Option<usize>> {
    let mut over: HashMap<Vec<EntityId>, Vec<usize>> = HashMap::new();
    for (index, face) in piece.iter().enumerate() {
        let mut edges: Vec<EntityId> = face.edges.iter().map(|side| side.edge).collect();
        edges.sort_unstable();
        over.entry(edges).or_default().push(index);
    }
    let mut out = vec![None; piece.len()];
    for same in over.into_values().filter(|same| same.len() > 1) {
        // What shows and has paint tells more than what doesn't.
        let best = same.iter().copied().min_by_key(|&index| {
            let look = piece.get(index);
            let plain = look.is_none_or(|face| face.front.is_none() && face.back.is_none());
            (look.is_none_or(|face| face.hidden), plain, index)
        });
        let Some((best, area)) = best.and_then(|best| Some((best, whole_area(piece.get(best)?))))
        else {
            continue;
        };
        for index in same.into_iter().filter(|&index| index != best) {
            let Some(other) = piece.get(index).map(whole_area) else {
                continue;
            };
            // Flat faces over the same edges are the same but for their direction. Others may not be.
            let apart = length(minus(area, other)).min(length(minus(area, other.map(|v| -v))));
            if apart <= length(area) * SAME_AREA {
                if let Some(slot) = out.get_mut(index) {
                    *slot = Some(best);
                }
            }
        }
    }
    out
}

/// The area of a face without its holes, along its normal.
fn whole_area(bounded: &Bounded) -> Point {
    let areas = bounded.loops().map(|points| area_vector(points));
    areas.fold([0.0; 3], |[a, b, c], [x, y, z]| [a + x, b + y, c + z])
}

/// The role of each face. Leaving out one with a free edge can free an edge of the next.
fn roles(
    piece: &[Bounded],
    edges: &BTreeMap<EntityId, Vec<Walk>>,
    doubles: &[Option<usize>],
) -> Vec<Role> {
    let roles = doubles.iter().map(|of| of.map_or(Role::Kept, Role::Double));
    let mut roles: Vec<Role> = roles.collect();
    let mut left: HashMap<EntityId, usize> = HashMap::new();
    let mut queue = Vec::new();
    for (&edge, walks) in edges {
        left.insert(edge, walks.len());
        if let [walk] = walks.as_slice() {
            queue.push(walk.face);
        }
    }
    while let Some(index) = queue.pop() {
        let Some(role) = roles.get_mut(index) else {
            continue;
        };
        if std::mem::replace(role, Role::Loose) == Role::Loose {
            continue;
        }
        for side in piece.get(index).into_iter().flat_map(|face| &face.edges) {
            let Some(left) = left.get_mut(&side.edge) else {
                continue;
            };
            *left = left.saturating_sub(1);
            // Reached once for each edge, so its faces are gone through once.
            if *left == 1 {
                let walks = edges.get(&side.edge).into_iter().flatten();
                queue.extend(walks.map(|walk| walk.face));
            }
        }
    }
    roles
}

/// The loose faces of a body.
struct Walls {
    /// Those that hang together, away from the faces that are kept or in one space between them.
    groups: Groups,
    /// Each loose face at an edge of the kept ones, with a side of one that looks into the space it
    /// stands in.
    hung: Vec<(usize, usize)>,
}

impl Walls {
    /// Joins the faces at one edge that are in the same space.
    fn join(&mut self, faces: impl Iterator<Item = (usize, usize)>) {
        let mut first: HashMap<usize, usize> = HashMap::new();
        for (face, space) in faces {
            let first = *first.entry(space).or_insert(face);
            self.groups.join(first, face);
        }
    }

    /// The walls as surfaces, or nothing when one of them is not surely inside a room. One outside
    /// of all rooms can be what is left around a gap.
    fn shells(
        mut self,
        piece: &[Bounded],
        roles: &[Role],
        rooms: &Rooms,
        solids: &[Shell],
        cells: &mut Groups,
    ) -> Option<Vec<Shell>> {
        let solids: HashMap<usize, &Shell> = rooms.inner.keys().copied().zip(solids).collect();
        let mut within: HashMap<usize, usize> = HashMap::new();
        for &(face, side) in &self.hung {
            let cell = cells.first(side);
            let known = *within.entry(self.groups.first(face)).or_insert(cell);
            if cell == rooms.outside || known != cell {
                return None;
            }
        }
        let mut walls: BTreeMap<usize, Vec<Bounded>> = BTreeMap::new();
        for (index, (face, role)) in piece.iter().zip(roles).enumerate() {
            // One that lies on a loose face goes with it, as nothing closes with either.
            let index = match *role {
                Role::Loose => index,
                Role::Double(of) if roles.get(of) == Some(&Role::Loose) => of,
                _ => continue,
            };
            let wall = self.groups.first(index);
            let around = solids.get(within.get(&wall)?)?.closed.as_ref().ok()?;
            let inside = |side: &Side| {
                let near = loops::SHORT;
                let mut spans = side.from.1.iter().zip(around.low.iter().zip(&around.high));
                spans.all(|(at, (low, high))| low - near <= *at && *at <= high + near)
            };
            if !face.edges.iter().all(inside) {
                return None;
            }
            walls.entry(wall).or_default().push(face.clone());
        }
        Some(walls.into_values().map(surface).collect())
    }
}

/// Loose faces that hang together as an open shell.
fn surface(faces: Vec<Bounded>) -> Shell {
    let mut uses: BTreeMap<EntityId, Vec<(usize, bool)>> = BTreeMap::new();
    for (index, face) in faces.iter().enumerate() {
        for side in &face.edges {
            let users = uses.entry(side.edge).or_default();
            users.push((index, side.forward));
        }
    }
    let mut open = None;
    for (&edge, users) in &uses {
        if !matches!(users.as_slice(), [a, b] if a.0 != b.0) {
            let walks = users.iter().map(|user| user.0);
            Open::edge(&mut open, walks, || middle(&faces, users, edge));
        }
    }
    let open = open.unwrap_or_else(|| Open::whole(OpenReason::NoVolume, corner(&faces)));
    Shell {
        faces,
        closed: Err(open),
    }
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
    fn order(self, walks: &[Walk], planes: &[Plane]) -> Option<Order> {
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
        certain.then_some(Order {
            fan: self,
            walks: order,
        })
    }
}

/// The faces around an edge, counterclockwise.
struct Order {
    fan: Fan,
    walks: Vec<(Angle, Walk)>,
}

impl Order {
    /// A side that looks into the space between two of the faces where another face is, or nothing
    /// when that is not certain.
    fn space(&self, walk: &Walk, planes: &[Plane]) -> Option<usize> {
        let angle = self.fan.angle(walk, planes)?;
        let place = self.walks.partition_point(|(other, _)| other.at <= angle.at);
        let ((first, _), (last, end)) = (self.walks.first()?, self.walks.last()?);
        let (before, side) = match place.checked_sub(1).and_then(|at| self.walks.get(at)) {
            Some((before, walk)) => (*before, walk.after()),
            None => (last.turned(-TAU), end.after()),
        };
        let after = self.walks.get(place);
        let after = after.map_or(first.turned(TAU), |(after, _)| *after);
        (before.before(angle) && angle.before(after)).then_some(side)
    }
}

/// Joins the sides that look at each other across an edge. `sectors` gets one side for each space
/// between two faces, where there are more than two. Returns the order, where there are more than
/// two or it is `wanted`. Nothing when it is not certain.
fn meet(
    edge: EntityId,
    walks: &[Walk],
    planes: &[Plane],
    cells: &mut Groups,
    sectors: &mut Vec<(EntityId, usize)>,
    wanted: bool,
) -> Option<Option<Order>> {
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
    if let ([a, b], false) = (walks, wanted) {
        cells.join(a.after(), b.before());
        cells.join(b.after(), a.before());
        return Some(None);
    }
    let order = Fan::new(first, planes)?.order(walks, planes)?;
    let next = order.walks.iter().cycle().skip(1);
    for ((_, walk), (_, next)) in order.walks.iter().zip(next) {
        cells.join(walk.after(), next.before());
        sectors.push((edge, walk.after()));
    }
    Some(Some(order))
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
    /// The cells in front of and behind each face that is kept.
    beside: Vec<Option<(usize, usize)>>,
}

impl Rooms {
    /// Nothing unless each face that is kept has another cell on either side, and all cells but one hold a
    /// volume.
    fn new(piece: &[Bounded], roles: &[Role], cells: &mut Groups) -> Option<Rooms> {
        let base = *piece.first()?.face.outer.first()?;
        let mut inner: BTreeMap<usize, Room> = BTreeMap::new();
        let mut beside = Vec::with_capacity(piece.len());
        for (index, (bounded, role)) in piece.iter().zip(roles).enumerate() {
            if *role != Role::Kept {
                beside.push(None);
                continue;
            }
            let (front, back) = (cells.first(2 * index), cells.first(2 * index + 1));
            if front == back {
                return None;
            }
            beside.push(Some((front, back)));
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

    /// The bounded cells, by their place, joined where they share a wall.
    fn solids(&self) -> Groups {
        let mut solids = Groups::new(self.inner.len());
        let place: HashMap<usize, usize> = self.inner.keys().copied().zip(0..).collect();
        for &(front, back) in self.beside.iter().flatten() {
            if let (Some(&a), Some(&b)) = (place.get(&front), place.get(&back)) {
                solids.join(a, b);
            }
        }
        solids
    }

    /// The bounded cells as closed shells, if their volumes add up to what the outer faces hold.
    fn shells(&self, piece: &[Bounded], solids: &mut Groups) -> Option<Vec<Shell>> {
        let inward = self.inward(piece, solids)?;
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
    fn inward(&self, piece: &[Bounded], solids: &mut Groups) -> Option<Vec<bool>> {
        let mut outward = vec![0.0; self.inner.len()];
        for (place, room) in self.inner.values().enumerate() {
            let sum = outward.get_mut(solids.first(place))?;
            for &(index, looks_in) in &room.faces {
                let (front, back) = (*self.beside.get(index)?)?;
                if front == self.outside || back == self.outside {
                    let area = length(area_vector(&piece.get(index)?.face.outer));
                    *sum += if looks_in { -area } else { area };
                }
            }
        }
        let all = 0..self.inner.len();
        all.map(|place| Some(*outward.get(solids.first(place))? < 0.0))
            .collect()
    }

    /// How many faces of the file are between two bounded cells.
    fn shared(&self, piece: &[Bounded]) -> usize {
        let faces = piece.iter().zip(&self.beside);
        let between = faces.filter(|(_, beside)| {
            beside.is_some_and(|(a, b)| a != self.outside && b != self.outside)
        });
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
