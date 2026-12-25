//! Bodies with walls inside. Where an edge has three or more faces, the faces in the order they
//! stand around it say which sides look at each other. Walked from side to side, they enclose the
//! cells that space falls into, and each cell but the unbounded one is a solid.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::f64::consts::TAU;

use openskp::EntityId;

use crate::flat;
use crate::loops;
use crate::map::{
    area_vector, close, corner, cross, dot, edge_uses, length, middle, minus, Bounded, Closed,
    Groups, Shell, Side, FLAT,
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

/// What [`Options::cells`](crate::Options::cells) did, counted once per part. All of it is zero
/// when that was not asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cells {
    /// Bodies with walls inside that came as several closed bodies, one for each room.
    pub divided_bodies: usize,
    /// Bodies that came as several, as solids in them touch along edges only. One with walls
    /// inside, too, is also in [`Cells::divided_bodies`].
    pub touching_bodies: usize,
    /// Faces between two rooms, which the bodies on both sides have a copy of. Each copy counts in
    /// [`Document::invalid_faces`](crate::Document::invalid_faces) and
    /// [`Document::unchecked_faces`](crate::Document::unchecked_faces).
    pub shared_faces: usize,
    /// Faces of walls that end inside a room, with a free edge, and so divide nothing, of lids with
    /// the outside on both sides, and of walls inside a cavity. They are surface bodies now, beside
    /// the closed body.
    pub loose_faces: usize,
    /// Faces that lay exactly on another one, over the same edges, and were left out, as the body
    /// closes with one of them. The one that stays is one that shows, if any does, and then one
    /// with paint. The tag and paint of the others are lost.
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
    /// The block each closed shell is in.
    blocks: Vec<usize>,
    /// The blocks whose rooms were made into one, as they are a cavity.
    hollow: BTreeSet<usize>,
    rooms: Rooms,
}

impl Split {
    /// Makes one shell of the rooms of each block that is a cavity, with the walls between them as
    /// surfaces, as a CAD kernel takes no cavities that share a wall. `piece` is what was split,
    /// and `held` says which of the shells are in a body. Returns whether anything changed, or
    /// nothing when the piece has to stay whole.
    pub(crate) fn join_hollows(&mut self, piece: &[Bounded], held: &[bool]) -> Option<bool> {
        // By block: how many shells it has, and how many of them are held.
        let mut count: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        for (&block, &held) in self.blocks.iter().zip(held) {
            let (all, inside) = count.entry(block).or_default();
            *all += 1;
            *inside += usize::from(held);
        }
        // Rooms made into one because they were in a body have to be in one together, too.
        let lost = |block: &usize| !matches!(count.get(block), Some((_, 1..)));
        if self.hollow.iter().any(lost) {
            return None;
        }
        let several = count
            .iter()
            .filter(|(_, (all, held))| *all > 1 && *held > 0);
        let several: BTreeSet<usize> = several.map(|(&block, _)| block).collect();
        if several.is_empty() {
            return Some(false);
        }
        let mut outlines = self.rooms.outlines(piece, &several)?;
        let mut shells = std::mem::take(&mut self.shells).into_iter();
        let mut blocks = Vec::new();
        for (shell, &block) in shells.by_ref().take(self.closed).zip(&self.blocks) {
            // In the place of the first room, and nothing in that of the others.
            let shell = if several.contains(&block) {
                outlines.remove(&block)
            } else {
                Some(shell)
            };
            if let Some(shell) = shell {
                self.shells.push(shell);
                blocks.push(block);
            }
        }
        self.closed = blocks.len();
        self.blocks = blocks;
        self.shells.extend(self.rooms.walls(piece, &several));
        self.shells.extend(shells);
        self.hollow.extend(several);
        self.found.shared_faces = self.rooms.shared(piece, &self.hollow);
        self.found.divided_bodies = usize::from(self.found.shared_faces > 0);
        self.found.loose_faces = sources(self.shells.iter().skip(self.closed));
        Some(true)
    }
}

/// How many faces of the file these shells have.
fn sources<'a>(shells: impl Iterator<Item = &'a Shell>) -> usize {
    let faces = shells.flat_map(|shell| &shell.faces);
    different(faces.map(|face| face.source).collect())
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
            edges
                .entry(side.edge)
                .or_default()
                .push(Walk { face, side });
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
        .filter(|(_, cell)| !rooms.outer.contains_key(cell))
        .collect();
    met.sort_unstable();
    if met.windows(2).any(|pair| matches!(pair, [a, b] if a == b)) {
        return None;
    }
    let mut solids = rooms.solids();
    let mut shells = rooms.shells(piece, &mut solids)?;
    let closed = shells.len();
    let loose = walls.shells(piece, &roles, &rooms, &shells, &mut cells)?;
    let mut loose_faces = sources(loose.iter());
    shells.extend(loose);
    let lids = rooms.lids.iter().filter_map(|&index| piece.get(index));
    let lids = surfaces(lids.collect());
    loose_faces += sources(lids.iter());
    shells.extend(lids);
    let shared_faces = rooms.shared(piece, &BTreeSet::new());
    let dropped = piece.iter().zip(&roles).filter(
        |(_, role)| matches!(role, Role::Double(of) if roles.get(*of) == Some(&Role::Kept)),
    );
    let doubled_faces = different(dropped.map(|(face, _)| face.source).collect());
    // What only a lid held together was apart anyway, so only more solids than that came apart at
    // an edge.
    let apart = (0..closed).filter(|&room| solids.first(room) == room);
    let touching = apart.count() > rooms.outer.values().flatten().count();
    Some(Split {
        closed,
        shells,
        blocks: rooms.inner.values().map(|room| room.block).collect(),
        hollow: BTreeSet::new(),
        found: Cells {
            divided_bodies: usize::from(shared_faces > 0),
            touching_bodies: usize::from(touching),
            shared_faces,
            loose_faces,
            doubled_faces,
        },
        rooms,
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
        let faces = same
            .iter()
            .filter_map(|&index| Some((index, piece.get(index)?)));
        let best = faces.min_by_key(|(index, face)| {
            let plain = face.front.is_none() && face.back.is_none();
            (face.hidden, plain, *index)
        });
        let Some((best, face)) = best else {
            continue;
        };
        let area = whole_area(face);
        for index in same.into_iter().filter(|&index| index != best) {
            let Some(other) = piece.get(index).map(whole_area) else {
                continue;
            };
            // Flat faces over the same edges are the same but for their direction.
            let back = other.map(|value| -value);
            let apart = [other, back].map(|other| length(minus(area, other)));
            let limit = length(area) * SAME_AREA;
            if apart.iter().any(|&apart| apart <= limit) {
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
    /// of all rooms can be what is left around a gap. A wall may lead from the sides of a room to
    /// another block that stands in it.
    fn shells(
        mut self,
        piece: &[Bounded],
        roles: &[Role],
        rooms: &Rooms,
        solids: &[Shell],
        cells: &mut Groups,
    ) -> Option<Vec<Shell>> {
        let solids: HashMap<usize, &Shell> = rooms.inner.keys().copied().zip(solids).collect();
        // The unbounded cell of a block that stands in a room is the same space as that room.
        let mut spaces = Groups::new(2 * piece.len());
        let mut of: HashMap<usize, usize> = HashMap::new();
        let mut met: BTreeSet<usize> = BTreeSet::new();
        for &(face, side) in &self.hung {
            let cell = cells.first(side);
            let first = *of.entry(self.groups.first(face)).or_insert(cell);
            spaces.join(first, cell);
            met.insert(cell);
        }
        let mut around: HashMap<usize, (usize, &Closed)> = HashMap::new();
        for cell in &met {
            let Some(room) = rooms.inner.get(cell) else {
                continue;
            };
            let closed = solids.get(cell)?.closed.as_ref().ok()?;
            let space = spaces.first(*cell);
            if around.insert(space, (room.block, closed)).is_some() {
                return None;
            }
        }
        for cell in &met {
            for outer in rooms.outer.get(cell).into_iter().flatten() {
                let &(block, closed) = around.get(&spaces.first(*cell))?;
                let faces = outer.faces.iter();
                let mut faces = faces.filter_map(|&(index, _)| piece.get(index));
                if block == outer.block || !faces.all(|face| within(face, closed)) {
                    return None;
                }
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
            let &(_, closed) = around.get(&spaces.first(*of.get(&wall)?))?;
            if !within(face, closed) {
                return None;
            }
            walls.entry(wall).or_default().push(face.clone());
        }
        Some(walls.into_values().map(surface).collect())
    }
}

/// Whether the corners of a face are inside the box around a shell.
fn within(face: &Bounded, around: &Closed) -> bool {
    face.edges.iter().all(|side| {
        let near = loops::SHORT;
        let mut spans = side.from.1.iter().zip(around.low.iter().zip(&around.high));
        spans.all(|(at, (low, high))| low - near <= *at && *at <= high + near)
    })
}

/// Whether every edge of these faces joins two of them.
fn joins_two(faces: &[Bounded]) -> bool {
    let mut uses: HashMap<EntityId, Vec<usize>> = HashMap::new();
    for (index, face) in faces.iter().enumerate() {
        for side in &face.edges {
            uses.entry(side.edge).or_default().push(index);
        }
    }
    let two = |users: &Vec<usize>| matches!(users.as_slice(), [a, b] if a != b);
    uses.values().all(two)
}

/// Loose faces that hang together as an open shell.
fn surface(faces: Vec<Bounded>) -> Shell {
    let mut open = None;
    for users in edge_uses(&faces).chunk_by(|a, b| a.edge == b.edge) {
        let Some(first) = users.first() else { continue };
        if !matches!(users, [a, b] if a.face != b.face) {
            let walks = users.iter().map(|user| user.face);
            Open::edge(&mut open, walks, || middle(&faces, first));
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
    fn toward_face(&self, planes: &[Plane]) -> Option<Point> {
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
        let right = first.toward_face(planes)?;
        let values = from.iter().chain(&to);
        let far = values.fold(0.0_f64, |far, value| far.max(value.abs()));
        Some(Fan {
            right,
            up: cross(unit(edge)?, right),
            blur: far * flat::ROUNDING / length(edge),
        })
    }

    fn angle(&self, walk: &Walk, planes: &[Plane]) -> Option<Angle> {
        let into = walk.toward_face(planes)?;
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
        let place = self
            .walks
            .partition_point(|(other, _)| other.at <= angle.at);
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
    /// The block its faces are in: those that hang together through edges. Several blocks of a
    /// body hang together through loose walls and lids only.
    block: usize,
}

impl Room {
    /// Which of its faces to turn over so that all look the same way.
    fn flips(&self) -> Vec<bool> {
        self.faces.iter().map(|&(_, looks_in)| looks_in).collect()
    }
}

struct Rooms {
    /// The unbounded cells, by name, with a part for each block. Lids can tie several blocks to one.
    outer: BTreeMap<usize, Vec<Room>>,
    /// The others, by name.
    inner: BTreeMap<usize, Room>,
    /// The cells in front of and behind each face that is around a bounded cell.
    beside: Vec<Option<(usize, usize)>>,
    /// The faces with the outside on both sides and no free edge, such as one that covers an end of
    /// a hole through a solid. All others close without them.
    lids: Vec<usize>,
}

impl Rooms {
    /// Nothing unless each face that is kept has another cell on either side, or the outside on
    /// both, and all cells of a block but one hold a volume.
    fn new(piece: &[Bounded], roles: &[Role], cells: &mut Groups) -> Option<Rooms> {
        let base = *piece.first()?.face.outer.first()?;
        let mut beside = Vec::with_capacity(piece.len());
        let mut lids = Vec::new();
        for (index, role) in roles.iter().enumerate() {
            let sides = (cells.first(2 * index), cells.first(2 * index + 1));
            let lid = *role == Role::Kept && sides.0 == sides.1;
            if lid {
                lids.push(index);
            }
            beside.push((*role == Role::Kept && !lid).then_some(sides));
        }
        let around = piece.iter().zip(&beside).enumerate();
        let around = around.filter_map(|(index, (face, sides))| Some((index, face, (*sides)?)));
        let around: Vec<(usize, &Bounded, (usize, usize))> = around.collect();
        let mut blocks = hanging(around.iter().map(|&(_, face, _)| face));
        // By cell and block.
        let mut rooms: BTreeMap<(usize, usize), Room> = BTreeMap::new();
        for (place, &(index, bounded, (front, back))) in around.iter().enumerate() {
            let block = blocks.first(place);
            let (volume, size) = swept(bounded, base);
            for (cell, looks_in) in [(front, true), (back, false)] {
                let room = rooms.entry((cell, block)).or_default();
                room.block = block;
                room.faces.push((index, looks_in));
                room.volume += if looks_in { -volume } else { volume };
                room.size += size;
            }
        }
        // From outside, the faces of a block enclose the rest of space, less than nothing.
        let certain = |room: &Room| room.volume.abs() > room.size * FLAT;
        if !rooms.values().all(certain) {
            return None;
        }
        let mut outer: BTreeMap<usize, Vec<Room>> = BTreeMap::new();
        let mut inner: BTreeMap<usize, Room> = BTreeMap::new();
        for ((cell, _), room) in rooms {
            if room.volume < 0.0 {
                outer.entry(cell).or_default().push(room);
            } else if inner.insert(cell, room).is_some() {
                return None;
            }
        }
        // A second such cell of a block has its outside elsewhere.
        let mut seen = BTreeSet::new();
        let one_each = outer.values().flatten().all(|room| seen.insert(room.block));
        let known = inner.values().all(|room| seen.contains(&room.block));
        let apart = inner.keys().all(|cell| !outer.contains_key(cell));
        // One with a room on both sides makes that room touch itself.
        let mut covers = lids.iter().map(|&index| cells.first(2 * index));
        let outside = covers.all(|cell| outer.contains_key(&cell));
        (one_each && known && apart && outside && !inner.is_empty()).then_some(Rooms {
            outer,
            inner,
            beside,
            lids,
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

    /// The bounded cells as closed shells, if their volumes add up to what the outer faces of
    /// each block hold.
    fn shells(&self, piece: &[Bounded], solids: &mut Groups) -> Option<Vec<Shell>> {
        let inward = self.inward(piece, solids)?;
        let mut out = Vec::with_capacity(self.inner.len());
        let mut volumes: HashMap<usize, f64> = HashMap::new();
        for (room, inward) in self.inner.values().zip(inward) {
            let faces = room.faces.iter();
            let faces = faces.filter_map(|&(index, _)| piece.get(index));
            let mut faces: Vec<Bounded> = faces.cloned().collect();
            let mut closed = close(&mut faces, &room.flips())?;
            closed.inward = inward;
            *volumes.entry(room.block).or_default() += closed.volume;
            out.push(Shell {
                faces,
                closed: Ok(closed),
            });
        }
        let adds_up = self.outer.values().flatten().all(|outer| {
            let volume = volumes.get(&outer.block).copied().unwrap_or_default();
            (volume + outer.volume).abs() <= outer.size * FLAT
        });
        adds_up.then_some(out)
    }

    /// For each bounded cell, whether the file has most of the outside of its solid facing in, as a
    /// cavity has. The walls inside look both ways, so they say nothing.
    fn inward(&self, piece: &[Bounded], solids: &mut Groups) -> Option<Vec<bool>> {
        let mut outward = vec![0.0; self.inner.len()];
        for (place, room) in self.inner.values().enumerate() {
            let sum = outward.get_mut(solids.first(place))?;
            for &(index, looks_in) in &room.faces {
                let (front, back) = (*self.beside.get(index)?)?;
                if self.block_of_wall(front, back).is_none() {
                    let area = length(area_vector(&piece.get(index)?.face.outer));
                    *sum += if looks_in { -area } else { area };
                }
            }
        }
        let all = 0..self.inner.len();
        all.map(|place| Some(*outward.get(solids.first(place))? < 0.0))
            .collect()
    }

    /// The block of a face between these two cells, if both are bounded.
    fn block_of_wall(&self, front: usize, back: usize) -> Option<usize> {
        let (front, _) = (self.inner.get(&front)?, self.inner.get(&back)?);
        Some(front.block)
    }

    /// The faces between two bounded cells, each with its block.
    fn between<'a>(&'a self, piece: &'a [Bounded]) -> impl Iterator<Item = (usize, &'a Bounded)> {
        let faces = piece.iter().zip(&self.beside);
        faces.filter_map(move |(face, beside)| {
            let (front, back) = (*beside)?;
            Some((self.block_of_wall(front, back)?, face))
        })
    }

    /// How many faces of the file are between two bounded cells, but for those in blocks that are
    /// `hollow`.
    fn shared(&self, piece: &[Bounded], hollow: &BTreeSet<usize>) -> usize {
        let faces = self.between(piece);
        let faces = faces.filter(|(block, _)| !hollow.contains(block));
        different(faces.map(|(_, face)| face.source).collect())
    }

    /// The outside of each of these blocks as one closed shell, or nothing when one of them is no
    /// single solid without the walls inside.
    fn outlines(
        &self,
        piece: &[Bounded],
        blocks: &BTreeSet<usize>,
    ) -> Option<BTreeMap<usize, Shell>> {
        let mut out = BTreeMap::new();
        for room in self.outer.values().flatten() {
            if !blocks.contains(&room.block) {
                continue;
            }
            let faces = room.faces.iter();
            let faces = faces.filter_map(|&(index, _)| piece.get(index));
            let mut faces: Vec<Bounded> = faces.cloned().collect();
            // Solids that touch along an edge have four there.
            if !joins_two(&faces) {
                return None;
            }
            let closed = close(&mut faces, &room.flips())?;
            let closed = Ok(closed);
            out.insert(room.block, Shell { faces, closed });
        }
        Some(out)
    }

    /// The walls between the rooms of these blocks as surfaces, those that share an edge in one.
    fn walls(&self, piece: &[Bounded], blocks: &BTreeSet<usize>) -> Vec<Shell> {
        let faces = self.between(piece);
        let faces = faces.filter(|(block, _)| blocks.contains(block));
        surfaces(faces.map(|(_, face)| face).collect())
    }
}

/// The faces in groups that share edges.
fn hanging<'a>(faces: impl ExactSizeIterator<Item = &'a Bounded>) -> Groups {
    let mut groups = Groups::new(faces.len());
    let mut users: HashMap<EntityId, usize> = HashMap::new();
    for (index, face) in faces.enumerate() {
        for side in &face.edges {
            groups.join(*users.entry(side.edge).or_insert(index), index);
        }
    }
    groups
}

/// These faces as open shells, those that share an edge in one.
fn surfaces(faces: Vec<&Bounded>) -> Vec<Shell> {
    let mut groups = hanging(faces.iter().copied());
    let mut walls: BTreeMap<usize, Vec<Bounded>> = BTreeMap::new();
    for (index, face) in faces.into_iter().enumerate() {
        let wall = walls.entry(groups.first(index)).or_default();
        wall.push(face.clone());
    }
    walls.into_values().map(surface).collect()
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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use openskp::{Definition, SkpModel};

    use super::*;
    use crate::map::tests::{box_faces, corners, shape};
    use crate::map::MM_PER_INCH;
    use crate::{Body, Document, Instance, Limits, Options};

    type Faces = Vec<Vec<Vec<usize>>>;

    /// A block of unit cubes, some of them in rooms.
    struct Grid {
        size: [usize; 3],
        points: Vec<Point>,
        faces: Faces,
    }

    impl Grid {
        /// The squares between cubes of different rooms, by the room of each cube, 0 for none.
        /// Those around the outside look out, and the others along their axis.
        fn new(size: [usize; 3], room: impl Fn([usize; 3]) -> usize) -> Grid {
            let [x, y, z] = size;
            let mut points = Vec::new();
            for at in 0..(x + 1) * (y + 1) * (z + 1) {
                let at = [at % (x + 1), at / (x + 1) % (y + 1), at / (x + 1) / (y + 1)];
                points.push(at.map(|value| value as f64));
            }
            let mut grid = Grid {
                size,
                points,
                faces: Vec::new(),
            };
            for axis in 0..3 {
                let mut last = size;
                last[axis] += 1;
                for i in 0..last[0] * last[1] * last[2] {
                    let at = [i % last[0], i / last[0] % last[1], i / last[0] / last[1]];
                    let over = if at[axis] < size[axis] { room(at) } else { 0 };
                    let under = at[axis].checked_sub(1).map_or(0, |below| {
                        let mut at = at;
                        at[axis] = below;
                        room(at)
                    });
                    if over == under {
                        continue;
                    }
                    let mut square = grid.square(axis, at);
                    if under == 0 {
                        square[0].reverse();
                    }
                    grid.faces.push(square);
                }
            }
            grid
        }

        /// The square with its lowest corner here, looking along an axis.
        fn square(&self, axis: usize, at: [usize; 3]) -> Vec<Vec<usize>> {
            let [x, y, _] = self.size;
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let around = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(along_u, along_v)| {
                let mut at = at;
                at[u] += along_u;
                at[v] += along_v;
                at[0] + (x + 1) * (at[1] + (y + 1) * at[2])
            });
            vec![around.to_vec()]
        }

        /// With another square, looking along an axis.
        fn with(mut self, axis: usize, at: [usize; 3]) -> Grid {
            let square = self.square(axis, at);
            self.faces.push(square);
            self
        }

        fn definition(&self) -> Definition {
            shape(&self.points, &self.faces)
        }
    }

    fn read(definition: Definition, cells: bool) -> Document {
        let mut model = SkpModel::default();
        *model.root_mut() = definition;
        let options = Options {
            cells,
            ..Options::default()
        };
        crate::map::document(&model, &Limits::default(), &options).unwrap()
    }

    fn bodies(doc: &Document) -> &[Body] {
        &doc.parts[0].bodies
    }

    /// Cubic inches, above nothing when the faces look out.
    fn volume(body: &Body) -> f64 {
        let faces = body.faces.iter();
        let loops = faces.flat_map(|face| std::iter::once(&face.outer).chain(&face.holes));
        let sum: f64 = loops.map(|p| dot(area_vector(p), p[0]) / 3.0).sum();
        sum / MM_PER_INCH.powi(3)
    }

    /// Checks the volumes of the closed bodies, how many open ones there are, and the counts.
    /// Without the option, there has to be one open body.
    fn check(grid: &Grid, volumes: &[f64], open: usize, found: Cells) {
        let before = read(grid.definition(), false);
        assert_eq!(before.cells, Cells::default());
        assert_eq!(bodies(&before).len(), 1);
        assert!(!bodies(&before)[0].closed);
        let doc = read(grid.definition(), true);
        let (solid, rest): (Vec<_>, Vec<_>) = bodies(&doc).iter().partition(|body| body.closed);
        let got: Vec<f64> = solid.into_iter().map(volume).collect();
        assert_eq!(got.len(), volumes.len(), "{got:?}");
        for (got, wanted) in got.iter().zip(volumes) {
            assert!((got - wanted).abs() < 1e-6, "{got} is not {wanted}");
        }
        assert_eq!(rest.len(), open);
        assert_eq!(doc.cells, found);
    }

    /// Checks that the option changes nothing.
    fn same(definition: Definition) {
        let before = read(definition.clone(), false);
        assert!(bodies(&before).iter().any(|body| !body.closed));
        assert_eq!(read(definition, true), before);
    }

    fn walls(shared_faces: usize) -> Cells {
        Cells {
            divided_bodies: 1,
            shared_faces,
            ..Cells::default()
        }
    }

    #[test]
    fn a_wall_makes_two_solids_of_a_box() {
        let grid = Grid::new([2, 1, 1], |[x, ..]| x + 1);
        check(&grid, &[1.0, 1.0], 0, walls(1));
        let doc = read(grid.definition(), true);
        assert!(bodies(&doc).iter().all(|body| body.faces.len() == 6));
    }

    #[test]
    fn two_crossing_walls_make_four_solids() {
        let grid = Grid::new([2, 2, 1], |[x, y, _]| 1 + x + 2 * y);
        check(&grid, &[1.0; 4], 0, walls(4));
    }

    #[test]
    fn a_wall_with_a_hole_divides_nothing() {
        let mut grid = Grid::new([2, 3, 3], |_| 1);
        for (y, z) in (0..9).map(|i| (i % 3, i / 3)).filter(|&at| at != (1, 1)) {
            grid = grid.with(0, [1, y, z]);
        }
        let found = Cells {
            loose_faces: 8,
            ..Cells::default()
        };
        check(&grid, &[18.0], 1, found);
        let doc = read(grid.definition(), true);
        let wall = bodies(&doc).iter().find(|body| !body.closed).unwrap();
        assert_eq!(wall.open.unwrap().reason, OpenReason::OneFace);
        assert_eq!((wall.faces.len(), wall.faces[0].holes.len()), (1, 1));
    }

    #[test]
    fn a_half_wall_becomes_a_surface() {
        let grid = Grid::new([2, 2, 1], |_| 1).with(0, [1, 0, 0]);
        let found = Cells {
            loose_faces: 1,
            ..Cells::default()
        };
        check(&grid, &[4.0], 1, found);
        // Drawn twice, it closes nothing with one of them, so both stay.
        let found = Cells {
            loose_faces: 2,
            ..Cells::default()
        };
        check(&grid.with(0, [1, 0, 0]), &[4.0], 1, found);
    }

    #[test]
    fn a_fin_outside_keeps_the_body_as_it_is() {
        let one = |[x, y, _]: [usize; 3]| usize::from((x, y) == (0, 0));
        same(Grid::new([2, 2, 1], one).with(0, [1, 1, 0]).definition());
    }

    /// A block of three by three by two with a hole through it, and a lid on the upper end.
    fn lidded() -> Grid {
        let around = |[x, y, _]: [usize; 3]| usize::from((x, y) != (1, 1));
        Grid::new([3, 3, 2], around).with(2, [1, 1, 2])
    }

    #[test]
    fn a_lid_on_a_hole_becomes_a_surface() {
        check(&lidded(), &[16.0], 1, loose(1));
        let doc = read(lidded().definition(), true);
        let lid = bodies(&doc).iter().find(|body| !body.closed).unwrap();
        assert_eq!(lid.open.unwrap().reason, OpenReason::OneFace);
        assert_eq!(lid.faces.len(), 1);
        // One halfway down, too, and one drawn twice.
        let around = |[x, y, _]: [usize; 3]| usize::from((x, y) != (1, 1));
        let inside = Grid::new([3, 3, 2], around).with(2, [1, 1, 1]);
        check(&inside, &[16.0], 1, loose(1));
        let found = Cells {
            doubled_faces: 1,
            ..loose(1)
        };
        check(&lidded().with(2, [1, 1, 2]), &[16.0], 1, found);
    }

    #[test]
    fn lids_on_both_ends_of_a_hole_make_a_room() {
        check(&lidded().with(2, [1, 1, 0]), &[16.0, 2.0], 0, walls(8));
    }

    #[test]
    fn a_lid_of_two_faces_is_one_surface() {
        let around = |[x, y, _]: [usize; 3]| usize::from(y != 1 || x == 0 || x == 3);
        let grid = Grid::new([4, 3, 1], around);
        let grid = grid.with(2, [1, 1, 1]).with(2, [2, 1, 1]);
        check(&grid, &[10.0], 1, loose(2));
    }

    #[test]
    fn a_lid_with_a_gap_keeps_the_body_as_it_is() {
        let around = |[x, y, _]: [usize; 3]| usize::from(y != 1 || x == 0 || x == 3);
        same(Grid::new([4, 3, 1], around).with(2, [1, 1, 1]).definition());
    }

    /// A rod in a tube, tied at the upper end by eight lids.
    fn rod_in_tube() -> Grid {
        let at = |[x, y, _]: [usize; 3]| match (x, y) {
            (2, 2) => 2,
            (1..=3, 1..=3) => 0,
            _ => 1,
        };
        let mut grid = Grid::new([5, 5, 1], at);
        for (x, y) in (0..9).map(|i| (1 + i % 3, 1 + i / 3)) {
            if (x, y) != (2, 2) {
                grid = grid.with(2, [x, y, 1]);
            }
        }
        grid
    }

    #[test]
    fn a_lid_between_a_rod_and_a_tube_leaves_two_solids() {
        check(&rod_in_tube(), &[16.0, 1.0], 1, loose(8));
    }

    /// The rod and the tube in a box, with the faces of the grid that `turn` picks by their corners
    /// looking inward: whether each body is closed, and the volumes of its cavities.
    fn boxed(turn: impl Fn(&[Point]) -> bool) -> Vec<(bool, Vec<f64>)> {
        let mut grid = rod_in_tube();
        for face in &mut grid.faces {
            let corners: Vec<Point> = face[0].iter().map(|&at| grid.points[at]).collect();
            if turn(&corners) {
                face[0].reverse();
            }
        }
        grid.faces.extend(box_faces(grid.points.len()));
        grid.points
            .extend(corners([-1.0, -1.0, -1.0], [6.0, 6.0, 2.0]));
        let doc = read(grid.definition(), true);
        assert_eq!(doc.cells, loose(8));
        let hollows = |body: &Body| {
            let hollows = body.cavities.iter().map(|cavity| {
                let faces = cavity.faces.clone();
                let alone = Body {
                    faces,
                    ..Body::default()
                };
                volume(&alone).round()
            });
            let mut hollows: Vec<f64> = hollows.collect();
            hollows.sort_by(f64::total_cmp);
            hollows
        };
        let bodies = bodies(&doc).iter();
        let mut found: Vec<_> = bodies.map(|body| (body.closed, hollows(body))).collect();
        found.sort_by_key(|(closed, hollows)| (*closed, hollows.len()));
        found
    }

    #[test]
    fn hollows_that_only_a_lid_ties_are_two_cavities() {
        assert_eq!(
            boxed(|_| true),
            [(false, vec![]), (true, vec![-16.0, -1.0])]
        );
    }

    #[test]
    fn a_solid_that_a_lid_ties_to_a_hollow_stays_a_solid() {
        let of_rod = |at: &Point| at[..2].iter().all(|&at| (2.0..=3.0).contains(&at));
        assert_eq!(
            boxed(|face| !face.iter().all(of_rod)),
            [(false, vec![]), (true, vec![]), (true, vec![-16.0])]
        );
    }

    #[test]
    fn a_tube_with_a_wall_in_it_and_a_lid_is_one_cavity() {
        let at = |[x, y, _]: [usize; 3]| match (x, y) {
            (1, 1) => 0,
            (0, _) => 1,
            _ => 2,
        };
        let (found, doc) = enclosed(Grid::new([3, 3, 1], at).with(2, [1, 1, 1]));
        let cavities: Vec<_> = found
            .iter()
            .map(|&(closed, count, _)| (closed, count))
            .collect();
        assert_eq!(cavities, [(false, 0), (false, 0), (false, 0), (true, 1)]);
        assert_eq!(doc.cells, loose(3));
    }

    #[test]
    fn boxes_that_share_part_of_a_side_are_two_solids() {
        let grid = Grid::new([2, 2, 1], |at| match at {
            [0, ..] => 1,
            [_, 0, _] => 2,
            _ => 0,
        });
        check(&grid, &[2.0, 1.0], 0, walls(1));
    }

    #[test]
    fn boxes_that_share_an_edge_are_two_solids() {
        let grid = Grid::new([2, 2, 1], |[x, y, _]| if x == y { x + 1 } else { 0 });
        let found = Cells {
            touching_bodies: 1,
            ..Cells::default()
        };
        check(&grid, &[1.0, 1.0], 0, found);
    }

    #[test]
    fn boxes_that_share_a_corner_are_two_solids_as_before() {
        let room = |[x, y, z]: [usize; 3]| if x == y && y == z { x + 1 } else { 0 };
        let grid = Grid::new([2, 2, 2], room);
        let before = read(grid.definition(), false);
        assert_eq!(bodies(&before).len(), 2);
        assert!(bodies(&before).iter().all(|body| body.closed));
        assert_eq!(read(grid.definition(), true), before);
    }

    #[test]
    fn a_solid_that_touches_itself_along_an_edge_stays_as_it_is() {
        // Two posts on one plate, with an edge in common.
        let room = |[x, y, z]: [usize; 3]| usize::from(z == 0 || x == y);
        same(Grid::new([2, 2, 2], room).definition());
    }

    #[test]
    fn a_face_drawn_twice_is_left_out_whichever_way_it_runs() {
        for turned in [false, true] {
            let mut grid = Grid::new([1, 1, 1], |_| 1);
            let mut copy = grid.faces[0].clone();
            if turned {
                copy[0].reverse();
            }
            grid.faces.push(copy);
            let found = Cells {
                doubled_faces: 1,
                ..Cells::default()
            };
            check(&grid, &[1.0], 0, found);
        }
    }

    #[test]
    fn a_wall_drawn_twice_is_one_wall() {
        for turned in [false, true] {
            let mut grid = Grid::new([2, 1, 1], |[x, ..]| x + 1).with(0, [1, 0, 0]);
            if turned {
                grid.faces.last_mut().unwrap()[0].reverse();
            }
            let found = Cells {
                doubled_faces: 1,
                ..walls(1)
            };
            check(&grid, &[1.0, 1.0], 0, found);
        }
    }

    #[test]
    fn an_l_shaped_room_is_divided_at_its_inner_corner() {
        let grid = Grid::new([2, 2, 1], |at| match at {
            [_, 0, _] => 1,
            [0, ..] => 2,
            _ => 0,
        });
        check(&grid, &[2.0, 1.0], 0, walls(1));
    }

    #[test]
    fn a_gap_keeps_the_body_open() {
        let whole = Grid::new([2, 1, 1], |[x, ..]| x + 1);
        for index in 0..whole.faces.len() {
            // Without the wall between them, it is a box.
            if whole.faces[index] == whole.square(0, [1, 0, 0]) {
                continue;
            }
            let mut faces = whole.faces.clone();
            faces.remove(index);
            same(shape(&whole.points, &faces));
        }
    }

    /// Two prisms side by side over triangles with a corner in common, `turn` apart there.
    fn fan(turn: f64) -> Definition {
        let flat = [[0.0, 0.0], [1.0, 0.0], [1.0, turn], [0.0, 1.0]];
        let points = [0.0, 1.0].map(|z| flat.map(|[x, y]| [x, y, z])).concat();
        let mut faces: Faces = [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7]]
            .map(|face| vec![face.to_vec()])
            .to_vec();
        for (a, b) in [(0, 1), (1, 2), (2, 3), (3, 0), (0, 2)] {
            faces.push(vec![vec![a, b, b + 4, a + 4]]);
        }
        shape(&points, &faces)
    }

    #[test]
    fn faces_at_nearly_one_angle_have_no_certain_order() {
        let doc = read(fan(0.1), true);
        assert_eq!(bodies(&doc).len(), 2);
        assert!(bodies(&doc).iter().all(|body| body.closed));
        assert_eq!(doc.cells, walls(1));
        same(fan(1e-5));
    }

    /// The grid with a box in it, from `low` to `high` on every axis, whose faces look inward.
    fn with_hollow(mut grid: Grid, low: f64, high: f64) -> Grid {
        let mut hollow = box_faces(grid.points.len());
        hollow.iter_mut().for_each(|face| face[0].reverse());
        grid.faces.extend(hollow);
        grid.points.extend(corners([low; 3], [high; 3]));
        grid
    }

    #[test]
    fn a_cavity_is_in_the_room_around_it() {
        let grid = with_hollow(Grid::new([2, 1, 1], |[x, ..]| x + 1), 0.25, 0.75);
        // Without the option, no closed body is around the hollow, so it is a solid.
        let cavities = |cells| {
            let doc = read(grid.definition(), cells);
            let bodies = bodies(&doc).iter();
            let found: Vec<_> = bodies.map(|b| (b.closed, b.cavities.len())).collect();
            found
        };
        assert_eq!(cavities(false), [(false, 0), (true, 0)]);
        assert_eq!(cavities(true), [(true, 1), (true, 0)]);
    }

    #[test]
    fn rooms_that_look_inward_are_solids_unless_a_solid_is_around_them() {
        let mut grid = Grid::new([2, 1, 1], |[x, ..]| x + 1);
        grid.faces.iter_mut().for_each(|face| face[0].reverse());
        check(&grid, &[1.0, 1.0], 0, walls(1));
    }

    /// The bodies of a grid whose faces look inward, with a box around it: whether each is closed,
    /// how many cavities it has, and how many faces.
    fn enclosed(mut grid: Grid) -> (Vec<(bool, usize, usize)>, Document) {
        for face in &mut grid.faces {
            face[0].reverse();
        }
        grid.faces.extend(box_faces(grid.points.len()));
        grid.points.extend(corners([-1.0; 3], [4.0; 3]));
        let doc = read(grid.definition(), true);
        let bodies = bodies(&doc).iter();
        let found = bodies.map(|body| (body.closed, body.cavities.len(), body.faces.len()));
        (found.collect(), doc)
    }

    fn loose(loose_faces: usize) -> Cells {
        Cells {
            loose_faces,
            ..Cells::default()
        }
    }

    #[test]
    fn a_cavity_with_two_rooms_is_one_cavity_with_a_wall_in_it() {
        let grid = Grid::new([2, 1, 1], |[x, ..]| x + 1);
        let (found, doc) = enclosed(grid);
        assert_eq!(found, [(false, 0, 1), (true, 1, 6)]);
        assert_eq!(doc.cells, loose(1));
        let cavity = Body {
            faces: bodies(&doc)[1].cavities[0].faces.clone(),
            ..Body::default()
        };
        // The outside of both rooms, joined where it is flat, looking into the hollow.
        assert_eq!(cavity.faces.len(), 6);
        assert!((volume(&cavity) + 2.0).abs() < 1e-6);
    }

    #[test]
    fn walls_that_cross_in_a_cavity_are_one_surface() {
        let grid = Grid::new([2, 2, 1], |[x, y, _]| 1 + x + 2 * y);
        let (found, doc) = enclosed(grid);
        assert_eq!(found, [(false, 0, 4), (true, 1, 6)]);
        assert_eq!(doc.cells, loose(4));
        // Walls that don't meet are surfaces of their own.
        let (found, doc) = enclosed(Grid::new([3, 1, 1], |[x, ..]| x + 1));
        assert_eq!(found, [(false, 0, 1), (false, 0, 1), (true, 1, 6)]);
        assert_eq!(doc.cells, loose(2));
    }

    #[test]
    fn cavities_that_touch_along_an_edge_stay_an_open_body() {
        let room = |[x, y, _]: [usize; 3]| if x == y { x + 1 } else { 0 };
        let mut grid = Grid::new([2, 2, 1], room);
        grid.faces.iter_mut().for_each(|face| face[0].reverse());
        grid.faces.extend(box_faces(grid.points.len()));
        grid.points.extend(corners([-1.0; 3], [4.0; 3]));
        same(grid.definition());
    }

    #[test]
    fn rooms_with_only_one_in_a_body_stay_an_open_body() {
        // The box is around the first room, and ends in the second.
        let mut grid = Grid::new([2, 1, 1], |[x, ..]| x + 1);
        grid.faces.iter_mut().for_each(|face| face[0].reverse());
        grid.faces.extend(box_faces(grid.points.len()));
        grid.points.extend(corners([-0.5; 3], [1.5; 3]));
        same(grid.definition());
    }

    /// A room of 5 by 3 by 3 with a cube in it, one from each side, and a wall from the cube to
    /// the low side along x.
    fn tied(inward: bool) -> Grid {
        let mut grid = Grid::new([5, 3, 3], |_| 1);
        let cube = Grid::new([5, 3, 3], |at| usize::from(at == [2, 1, 1]));
        grid.faces.extend(cube.faces.into_iter().map(|mut face| {
            if inward {
                face[0].reverse();
            }
            face
        }));
        grid.with(1, [0, 1, 1]).with(1, [1, 1, 1])
    }

    #[test]
    fn a_solid_tied_to_a_room_by_a_wall_is_a_solid_of_its_own() {
        check(&tied(false), &[45.0, 1.0], 1, loose(2));
    }

    #[test]
    fn a_hollow_tied_to_the_outside_by_a_wall_is_a_cavity() {
        let doc = read(tied(true).definition(), true);
        let found: Vec<_> = bodies(&doc)
            .iter()
            .map(|body| (body.closed, body.cavities.len()))
            .collect();
        assert_eq!(found, [(true, 1), (false, 0)]);
        assert_eq!(doc.cells, loose(2));
    }

    #[test]
    fn solids_tied_by_a_wall_outside_of_both_stay_as_they_are() {
        let ends = |[x, ..]: [usize; 3]| usize::from(x != 1);
        same(Grid::new([3, 1, 1], ends).with(1, [1, 0, 0]).definition());
    }

    #[test]
    fn a_cavity_with_a_half_wall_is_still_a_cavity() {
        let mut grid = Grid::new([2, 2, 1], |_| 1);
        grid.faces.iter_mut().for_each(|face| face[0].reverse());
        let mut grid = grid.with(0, [1, 0, 0]);
        grid.faces.extend(box_faces(grid.points.len()));
        grid.points.extend(corners([-1.0; 3], [4.0; 3]));
        let doc = read(grid.definition(), true);
        let found: Vec<_> = bodies(&doc)
            .iter()
            .map(|body| (body.closed, body.cavities.len()))
            .collect();
        assert_eq!(found, [(false, 0), (true, 1)]);
        assert_eq!(doc.cells.loose_faces, 1);
    }

    #[test]
    fn each_room_is_hidden_on_its_own() {
        let grid = Grid::new([2, 1, 1], |[x, ..]| x + 1);
        let mut definition = grid.definition();
        // Every face of the first room, the wall included.
        for face in definition.faces.values_mut() {
            let edges = face.loops[0].iter();
            let ends = edges.map(|used| &definition.edges[&used.edge_id]);
            let mut corners = ends.flat_map(|edge| [edge.v1_id, edge.v2_id]);
            face.hidden = corners.all(|id| definition.vertices[&id].x < 1.5);
        }
        let doc = read(definition, true);
        let hidden: Vec<bool> = bodies(&doc).iter().map(|body| body.hidden).collect();
        assert_eq!(hidden, [true, false]);
        // The wall shows with the second room.
        assert_eq!(doc.shown_hidden_faces, 1);
    }

    #[test]
    fn a_scaled_copy_keeps_the_solids_and_the_counts() {
        let mut doc = read(Grid::new([2, 1, 1], |[x, ..]| x + 1).definition(), true);
        doc.root = None;
        let mut transform = [0.0; 16];
        for (at, value) in [(0, 2.0), (5, 3.0), (10, 4.0), (15, 1.0)] {
            transform[at] = value;
        }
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
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        assert_eq!(rigid.cells, walls(1));
        let part = &rigid.parts[rigid.instances[0].part];
        assert_eq!(part.bodies.len(), 2);
        for body in &part.bodies {
            assert!(body.closed && (volume(body) - 24.0).abs() < 1e-6);
        }
    }
}
