//! Faces that have no one plane: too thin to have any, or bent out of theirs. Each face becomes a
//! plane for the caller, so neither kind may be part of a closed body. No corner is moved.

use std::collections::{BTreeMap, HashMap, HashSet};

use openskp::EntityId;

use crate::map::{area_vector, cross, dot, length, minus, Bounded, Groups, Side};
use crate::tags::Budget;
use crate::{Face, OpenReason, Point};

/// The caller can make a plane of a face when twice its area, beside the square of its size, is
/// over this. The size is the greatest distance from the first corner to another.
const CALLER_THIN: f64 = 1e-12;

/// A face read from a file is too thin at ten times that, so that the order of its corners, which
/// may still change, can't matter.
const THIN: f64 = 10.0 * CALLER_THIN;

/// How far a corner may be from the plane of its face, beside the size of the face.
const OFF_PLANE: f64 = 1e-6;

/// The same in millimeters, for small faces and for large ones. CAD files commonly state their
/// accuracy as 0.001 mm or finer, and SketchUp takes points closer than 0.001 inch (0.0254 mm)
/// for one.
const OFF_PLANE_MM: (f64, f64) = (0.001, 0.0254);

/// The farthest a face may be from flat and still be split, in millimeters as the face is placed at
/// its largest: ten times SketchUp's tolerance. Which diagonals we choose changes the shape, which only hardly matters while the
/// face is nearly flat.
pub(crate) const MOST_SPLIT_OFF: f64 = 0.254;

/// Corners closer than this, in millimeters, or than this beside the size of the face, are one to
/// the split.
const SAME: (f64, f64) = (1e-6, 1e-12);

/// The most corners a bent face may have to be split into triangles.
const MOST_CORNERS: usize = 500;

/// Bounds the steps to split the bent faces of a whole file. Past it, they are left bent.
const MOST_SPLIT_WORK: usize = 200_000_000;

/// How far rounding may move a corner, beside how far it is from the origin.
pub(crate) const ROUNDING: f64 = 1e-14;

/// How far the direction of a face may be off, in radians, as its corners are spread across its
/// plane, and as rounding moves them.
pub(crate) fn tilt(face: &Face) -> f64 {
    let base = face.outer.first().copied().unwrap_or_default();
    let area = area_vector(&face.outer);
    let (off, _, size) = measure(face, area, reach(base, &face.outer));
    let far = base.iter().fold(size, |far, value| far.max(value.abs()));
    // The area beside the size is the least the face can be wide.
    (off + far * ROUNDING) * size / length(area)
}

/// What keeps a face from being a flat face, and a place to look.
pub(crate) fn flaw(face: &Face) -> Option<(OpenReason, Point)> {
    let &base = face.outer.first()?;
    let (area, size) = (area_vector(&face.outer), reach(base, &face.outer));
    if too_thin(area, size, THIN) {
        return Some((OpenReason::ThinFace, base));
    }
    let (off, worst, size) = measure(face, area, size);
    // Not "over the limit", so that a distance that is no number counts too.
    let flat = off <= limit(size);
    (!flat).then_some((OpenReason::BentFace, worst))
}

/// A face with what [`flaw`] says of it.
pub(crate) type Judged<'a> = (&'a Face, Option<(OpenReason, Point)>);

/// Whether `joined` has no flaw, or one that a face it is made of already had: the same kind at
/// the same corner, and no worse.
pub(crate) fn adds_no_flaw<'a>(
    (joined, flaw): Judged,
    mut sources: impl Iterator<Item = Judged<'a>>,
) -> bool {
    let Some((reason, at)) = flaw else {
        return true;
    };
    let off = off_plane(joined);
    sources.any(|(source, flaw)| {
        let same = flaw == Some((reason, at));
        same && (reason != OpenReason::BentFace || off <= off_plane(source) * (1.0 + 1e-6))
    })
}

/// What is wrong with a face of a scaled copy, made from `before`, which had a plane. The corners
/// are in the order the caller gets, so it is thin only when the caller could make no plane of it.
/// Scaling takes how far corners are off along with the size, so it is bent only when it is off by
/// more, beside its size, than `before` was allowed, or by more than SketchUp's tolerance.
pub(crate) fn copy_flaw(before: &Face, after: &Face) -> Option<(OpenReason, Point)> {
    let &base = after.outer.first()?;
    let (area, size) = (area_vector(&after.outer), reach(base, &after.outer));
    if too_thin(area, size, CALLER_THIN) {
        return Some((OpenReason::ThinFace, base));
    }
    let (off, worst, size) = measure(after, area, size);
    // What it was before can only allow it more.
    let flat = off <= limit(size) || {
        let was = full_size(before);
        let grown = limit(was) * (size / was);
        off <= grown.min(OFF_PLANE_MM.1)
    };
    (!flat).then_some((OpenReason::BentFace, worst))
}

/// How far the corners of a face are spread across its plane, the corner to look at, and the size
/// of the face, from the area and the size of its outline.
fn measure(face: &Face, area: Point, size: f64) -> (f64, Point, f64) {
    let corners = std::iter::once(&face.outer).chain(&face.holes).flatten();
    let (off, worst) = spread(direction(area), corners);
    (off, worst, with_holes(face, size))
}

fn off_plane(face: &Face) -> f64 {
    measure(face, area_vector(&face.outer), 0.0).0
}

pub(crate) fn full_size(face: &Face) -> f64 {
    let base = face.outer.first().copied().unwrap_or_default();
    with_holes(face, reach(base, &face.outer))
}

/// The size of a face, from that of its outline.
fn with_holes(face: &Face, size: f64) -> f64 {
    let base = face.outer.first().copied().unwrap_or_default();
    let holes = face.holes.iter().map(|hole| reach(base, hole));
    holes.fold(size, f64::max)
}

/// The greatest distance from `base` to a corner. The root of the greatest square is the greatest
/// of the roots, so one is enough.
fn reach(base: Point, corners: &[Point]) -> f64 {
    let away = corners.iter().map(|&p| minus(p, base));
    away.map(|p| dot(p, p)).fold(0.0, f64::max).sqrt()
}

/// How far the corners of a face of this size may be spread before it is bent.
pub(crate) fn limit(size: f64) -> f64 {
    let (least, most) = OFF_PLANE_MM;
    (size * OFF_PLANE).clamp(least, most)
}

/// The direction an outline faces, at length one.
fn normal(outer: &[Point]) -> Point {
    direction(area_vector(outer))
}

pub(crate) fn direction(area: Point) -> Point {
    let size = length(area);
    area.map(|value| value / size)
}

/// How far apart the two planes across `normal` are that hold all corners between them, which
/// does not depend on where a loop starts, and the corner farthest from the first one's.
fn spread<'a>(normal: Point, mut corners: impl Iterator<Item = &'a Point>) -> (f64, Point) {
    let Some(&base) = corners.next() else {
        return (0.0, [0.0; 3]);
    };
    let (mut low, mut high, mut far, mut worst) = (0.0_f64, 0.0_f64, 0.0, base);
    for &point in corners {
        let off = dot(minus(point, base), normal);
        (low, high) = (low.min(off), high.max(off));
        if off.abs() > far {
            (far, worst) = (off.abs(), point);
        }
    }
    (high - low, worst)
}

fn thin(outer: &[Point]) -> bool {
    let base = outer.first();
    base.is_none_or(|&base| too_thin(area_vector(outer), reach(base, outer), THIN))
}

/// Whether twice the area of an outline, beside the square of its size, is at most `ratio`.
fn too_thin(area: Point, size: f64, ratio: f64) -> bool {
    let twice = 2.0 * length(area);
    !(twice.is_finite() && twice > size * size * ratio)
}

/// Counts the faces of one part that are too thin for a plane, and leaves out those that a shell
/// closes without. The others stay.
pub(crate) fn drop_thin(faces: Vec<Bounded>, budget: &mut Budget) -> Vec<Bounded> {
    let reason = |bounded: &Bounded| bounded.flaw().map(|(reason, _)| reason);
    let thin = |bounded: &&Bounded| reason(bounded) == Some(OpenReason::ThinFace);
    let count = faces.iter().filter(thin).count();
    if count == 0 {
        return faces;
    }
    budget.thin_faces += count;
    let flaws: Vec<_> = faces.iter().map(reason).collect();
    without_thin(faces, &flaws)
}

/// Counts the bent faces of one part, and splits them into triangles where that is certain. The
/// others stay.
pub(crate) fn split_bent(
    faces: Vec<Bounded>,
    limits: (f64, f64),
    budget: &mut Budget,
) -> Vec<Bounded> {
    let bent = |bounded: &Bounded| matches!(bounded.flaw(), Some((OpenReason::BentFace, _)));
    let count = faces.iter().filter(|bounded| bent(bounded)).count();
    if count == 0 {
        return faces;
    }
    budget.bent_faces += count;
    let sides = || faces.iter().flat_map(|bounded| &bounded.edges);
    let mut next_edge = sides().map(|side| side.edge).fold(0, EntityId::min);
    let mut joined: Joined = sides()
        .map(|side| segment(place(side.from.1), place(side.to.1)))
        .collect();
    let mut out = Vec::with_capacity(faces.len());
    for face in faces {
        let work = &mut budget.split_work;
        let triangles = bent(&face)
            .then(|| split(&face, &mut joined, &mut next_edge, work, limits))
            .flatten();
        match triangles {
            Some(triangles) => out.extend(triangles),
            None => out.push(face),
        }
    }
    out
}

/// Every pair of places that an edge already joins, so that no new one doubles it.
pub(crate) type Joined = HashSet<Segment>;

pub(crate) fn joined<'a>(faces: impl Iterator<Item = &'a Face>) -> Joined {
    let loops = faces.flat_map(|face| std::iter::once(&face.outer).chain(&face.holes));
    loops
        .flat_map(|points| {
            let next = points.iter().cycle().skip(1);
            points
                .iter()
                .zip(next)
                .map(|(&a, &b)| segment(place(a), place(b)))
        })
        .collect()
}

type Place = [u64; 3];
pub(crate) type Segment = (Place, Place);

/// A point as something to look up. Adding zero makes the two zeros one.
fn place(point: Point) -> Place {
    point.map(|value| (value + 0.0).to_bits())
}

fn segment(a: Place, b: Place) -> Segment {
    (a.min(b), a.max(b))
}

/// Whether the outline of a face runs back over itself, so that each stretch between two places is
/// walked as often one way as the other.
fn runs_back(face: &Bounded) -> bool {
    let mut walked: HashMap<Segment, i64> = HashMap::new();
    for side in &face.edges {
        let (from, to) = (place(side.from.1), place(side.to.1));
        if from != to {
            *walked.entry(segment(from, to)).or_default() += if from < to { 1 } else { -1 };
        }
    }
    face.face.holes.is_empty() && walked.values().all(|&ways| ways == 0)
}

/// The faces without the thin ones that can go, those beside them with one edge and one corner
/// where a thin face had two in one place. A group of faces that hang together is changed only
/// when every edge then joins two of those that stay.
fn without_thin(faces: Vec<Bounded>, flaws: &[Option<OpenReason>]) -> Vec<Bounded> {
    let mut groups = Groups::new(faces.len());
    let mut first_user: HashMap<EntityId, usize> = HashMap::new();
    for (index, face) in faces.iter().enumerate() {
        for side in &face.edges {
            let first = *first_user.entry(side.edge).or_insert(index);
            groups.join(first, index);
        }
    }
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for index in 0..faces.len() {
        members.entry(groups.first(index)).or_default().push(index);
    }
    let (mut rewritten, mut gone) = (HashMap::new(), HashSet::new());
    for group in members.values() {
        let (out, stay): (Vec<usize>, Vec<usize>) = group.iter().partition(|&&index| {
            flaws.get(index) == Some(&Some(OpenReason::ThinFace))
                && faces.get(index).is_some_and(runs_back)
        });
        if out.is_empty() || stay.is_empty() {
            continue;
        }
        if let Some(changed) = close_without(&faces, &out, &stay) {
            rewritten.extend(changed);
            gone.extend(out);
        }
    }
    let faces = faces.into_iter().enumerate();
    let faces = faces.filter(|(index, _)| !gone.contains(index));
    faces
        .map(|(index, face)| rewritten.remove(&index).unwrap_or(face))
        .collect()
}

/// The faces of `stay` that change when those of `out` are left out, or nothing when the shell
/// does not close then.
fn close_without(
    faces: &[Bounded],
    out: &[usize],
    stay: &[usize],
) -> Option<Vec<(usize, Bounded)>> {
    let mut corners: HashMap<Place, EntityId> = HashMap::new();
    let mut collapsed: HashSet<Place> = HashSet::new();
    // The edge that stands for each stretch, and whether it is walked forward from the lower end.
    let mut edges: HashMap<Segment, (EntityId, bool)> = HashMap::new();
    for side in out
        .iter()
        .filter_map(|&i| faces.get(i))
        .flat_map(|f| &f.edges)
    {
        let (from, to) = (place(side.from.1), place(side.to.1));
        corners.entry(from).or_insert(side.from.0);
        if from == to {
            collapsed.insert(from);
        } else {
            let forward = side.forward == (from < to);
            edges
                .entry(segment(from, to))
                .or_insert((side.edge, forward));
        }
    }
    let mut changed = Vec::new();
    let mut uses: HashMap<EntityId, (usize, usize, usize)> = HashMap::new();
    for &index in stay {
        let face = faces.get(index)?;
        let mut sides = face.edges.iter();
        let mut differs = false;
        let mut loops = Vec::with_capacity(face.face.holes.len() + 1);
        for points in face.loops() {
            let mut around = Vec::with_capacity(points.len());
            for &side in sides.by_ref().take(points.len()) {
                let (from, to) = (place(side.from.1), place(side.to.1));
                if from == to && collapsed.contains(&from) {
                    differs = true;
                    continue;
                }
                let mut new = side;
                if let Some(&(edge, forward)) = edges.get(&segment(from, to)) {
                    new.edge = edge;
                    new.forward = forward == (from < to);
                }
                new.from.0 = corners.get(&from).copied().unwrap_or(side.from.0);
                new.to.0 = corners.get(&to).copied().unwrap_or(side.to.0);
                differs |= (new.edge, new.from.0, new.to.0) != (side.edge, side.from.0, side.to.0);
                let user = uses.entry(new.edge).or_insert((0, index, index));
                user.0 += 1;
                user.2 = index;
                around.push(new);
            }
            if around.len() < 3 {
                return None;
            }
            loops.push(around);
        }
        if differs {
            let mut loops = loops.into_iter();
            let outer = loops.next()?;
            changed.push((index, face.outlined(outer, loops.collect())));
        }
    }
    let closed = uses.values().all(|&(times, a, b)| times == 2 && a != b);
    closed.then_some(changed)
}

/// The line from one corner to another, with its length, which takes longest to work out.
#[derive(Clone, Copy)]
struct Line {
    a: usize,
    b: usize,
    from: [f64; 2],
    to: [f64; 2],
    long: f64,
}

impl Line {
    fn is(&self, a: usize, b: usize) -> bool {
        (self.a, self.b) == (a, b)
    }

    /// The same line from its other end.
    fn turned(&self) -> Line {
        Line {
            a: self.b,
            b: self.a,
            from: self.to,
            to: self.from,
            long: self.long,
        }
    }
}

/// The corners of one face, laid out on its plane.
struct Flat {
    at: Vec<[f64; 2]>,
    /// Distances below this are taken for nothing.
    near: f64,
}

impl Flat {
    /// Twice the area of a triangle, above nothing when it runs counterclockwise.
    fn turn(&self, a: usize, b: usize, c: usize) -> f64 {
        let ([ax, ay], [bx, by], [cx, cy]) = (self.get(a), self.get(b), self.get(c));
        (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
    }

    fn get(&self, index: usize) -> [f64; 2] {
        self.at.get(index).copied().unwrap_or_default()
    }

    fn line(&self, a: usize, b: usize) -> Line {
        let (from, to) = (self.get(a), self.get(b));
        let ([ax, ay], [bx, by]) = (from, to);
        let long = (bx - ax).hypot(by - ay);
        Line {
            a,
            b,
            from,
            to,
            long,
        }
    }

    /// On which side of a line a place is: 1 for the left, -1 for the right, and 0 when it is on
    /// the line.
    fn side(&self, line: &Line, [cx, cy]: [f64; 2]) -> i8 {
        let ([ax, ay], [bx, by]) = (line.from, line.to);
        let off = ((bx - ax) * (cy - ay) - (by - ay) * (cx - ax)) / line.long;
        i8::from(off > self.near) - i8::from(off < -self.near)
    }

    /// Whether the two lines cross at a place inside both.
    fn cross(&self, one: &Line, two: &Line) -> bool {
        self.side(one, two.from) * self.side(one, two.to) < 0
            && self.side(two, one.from) * self.side(two, one.to) < 0
    }

    /// Whether corner `c` is on a line, between its ends.
    fn on(&self, line: &Line, c: usize) -> bool {
        let ([ax, ay], [bx, by], [cx, cy]) = (line.from, line.to, self.get(c));
        self.side(line, [cx, cy]) == 0 && (cx - ax) * (cx - bx) + (cy - ay) * (cy - by) <= 0.0
    }

    /// Whether corner `c` is inside a loop, which it is not on.
    fn inside(&self, around: &[(usize, usize)], c: usize) -> bool {
        let [x, y] = self.get(c);
        let crossed = around.iter().filter(|&&(a, b)| {
            let ([ax, ay], [bx, by]) = (self.get(a), self.get(b));
            (ay > y) != (by > y) && x < ax + (y - ay) * (bx - ax) / (by - ay)
        });
        crossed.count() % 2 == 1
    }

    /// The cosine of the angle at `c` between the lines to `a` and `b`.
    fn cosine(&self, a: usize, b: usize, c: usize) -> f64 {
        let ([ax, ay], [bx, by], [cx, cy]) = (self.get(a), self.get(b), self.get(c));
        let (ux, uy, vx, vy) = (ax - cx, ay - cy, bx - cx, by - cy);
        (ux * vx + uy * vy) / (ux.hypot(uy) * vx.hypot(vy))
    }
}

fn spend(work: &mut usize, steps: usize) -> Option<()> {
    *work = work.saturating_add(steps);
    (*work <= MOST_SPLIT_WORK).then_some(())
}

/// The triangles over the corners of a bent face, as positions in `corners`, which has those of
/// each loop in turn, `lengths` of them, the outline first. Nothing when it is not certain: the
/// face must be nearly flat, its loops must not touch or cross, seen along its normal, its holes
/// must be inside the outline and not in one another, every triangle must have a plane, their
/// areas must add up to the face's, and no new edge may join places that an edge already joins.
/// No corner may be farther than `most_off` from the plane. Nor may a new edge be shorter than
/// `limit`, or a triangle have a corner that near to its other side.
fn triangles(
    lengths: &[usize],
    corners: &[Point],
    joined: &mut Joined,
    work: &mut usize,
    (limit, most_off): (f64, f64),
) -> Option<Vec<[usize; 3]>> {
    let count = corners.len();
    if count > MOST_CORNERS {
        return None;
    }
    spend(work, count * count)?;
    let places: HashSet<Place> = corners.iter().map(|&corner| place(corner)).collect();
    if places.len() != count {
        return None;
    }
    let outer = corners.get(..*lengths.first()?)?;
    if thin(outer) {
        return None;
    }
    let normal = normal(outer);
    let (off, _) = spread(normal, corners.iter());
    let nearly_flat = off <= most_off;
    if !nearly_flat {
        return None;
    }
    let &base = corners.first()?;
    let toward = corners
        .iter()
        .map(|&p| cross(normal, minus(p, base)))
        .max_by(|a, b| length(*a).total_cmp(&length(*b)))?;
    let v = toward.map(|value| value / length(toward));
    let u = cross(v, normal);
    let at: Vec<[f64; 2]> = corners
        .iter()
        .map(|&p| [dot(minus(p, base), u), dot(minus(p, base), v)])
        .collect();
    let size = at.iter().map(|[x, y]| x.hypot(*y)).fold(0.0, f64::max);
    let (least, beside) = SAME;
    let flat = Flat {
        at,
        near: (size * beside).max(least),
    };
    if !flat.near.is_finite() {
        return None;
    }
    let mut loops: Vec<Vec<(usize, usize)>> = Vec::with_capacity(lengths.len());
    let mut first = 0;
    for &n in lengths {
        loops.push((0..n).map(|i| (first + i, first + (i + 1) % n)).collect());
        first += n;
    }
    if first != count {
        return None;
    }
    let sides = loops.iter().flatten();
    let mut front: Vec<Line> = sides.map(|&(a, b)| flat.line(a, b)).collect();
    // The loops must be plain: no two sides cross, and no corner lies on another side.
    for (i, one) in front.iter().enumerate() {
        if front.iter().skip(i + 1).any(|two| flat.cross(one, two)) {
            return None;
        }
        if (0..count).any(|c| c != one.a && c != one.b && flat.on(one, c)) {
            return None;
        }
    }
    // Twice the area of each loop: the outline counterclockwise, and the holes the other way.
    let areas: Vec<f64> = loops
        .iter()
        .map(|around| {
            let sides = around.iter().map(|&(a, b)| {
                let ([ax, ay], [bx, by]) = (flat.get(a), flat.get(b));
                ax * by - ay * bx
            });
            sides.sum()
        })
        .collect();
    let (&outline, holes) = areas.split_first()?;
    if outline <= 0.0 || holes.iter().any(|&area| area >= 0.0) {
        return None;
    }
    let (around, within) = loops.split_first()?;
    for (i, hole) in within.iter().enumerate() {
        let &(corner, _) = hole.first()?;
        spend(work, count)?;
        let nested = within
            .iter()
            .enumerate()
            .any(|(j, other)| i != j && flat.inside(other, corner));
        if nested || !flat.inside(around, corner) {
            return None;
        }
    }
    let wanted = (count + 2 * within.len()).checked_sub(2)?;
    let position = |i: usize| corners.get(i).copied().unwrap_or_default();
    let ends = |a: usize, b: usize| segment(place(position(a)), place(position(b)));
    // Whether a corner of a triangle is as near as `limit` to the side across from it.
    let touching = |[a, b, c]: [usize; 3]| {
        [(a, b, c), (b, c, a), (c, a, b)]
            .iter()
            .any(|&(from, to, across)| {
                let along = minus(position(to), position(from));
                let way = minus(position(across), position(from));
                let t = (dot(way, along) / dot(along, along)).clamp(0.0, 1.0);
                length(minus(way, along.map(|value| value * t))) < limit
            })
    };
    // The face's own sides too, so that no new edge doubles one from its far side.
    let mut added: Joined = front.iter().map(|line| ends(line.a, line.b)).collect();
    let mut out = Vec::with_capacity(wanted);
    // Each stretch of the front needs a triangle on its left.
    while let Some(stretch) = front.pop() {
        let (a, b) = (stretch.a, stretch.b);
        if out.len() == wanted {
            return None;
        }
        spend(work, count)?;
        let mut others: Vec<(f64, usize)> = (0..count)
            .filter(|&c| c != a && c != b && flat.side(&stretch, flat.get(c)) > 0)
            .map(|c| (flat.cosine(a, b, c), c))
            .collect();
        // The widest angle first, which gives the best shaped triangles.
        others.sort_by(|one, two| one.0.total_cmp(&two.0));
        let mut found = None;
        for (_, c) in others {
            spend(work, count + 2 * front.len())?;
            let (there, back) = (flat.line(b, c), flat.line(c, a));
            // Rounded, a line can have a place on it from one end and beside it from the other.
            let ways = [back.turned(), there.turned()];
            let inside = |p: usize| {
                let place = flat.get(p);
                [&stretch, &there, &back]
                    .iter()
                    .all(|line| flat.side(line, place) >= 0)
            };
            // A side of the triangle is on the front, or is a new edge.
            let usable = |from: usize, to: usize| {
                front.iter().any(|line| line.is(from, to))
                    || (length(minus(position(from), position(to))) >= limit
                        && !joined.contains(&ends(from, to))
                        && !added.contains(&ends(from, to)))
            };
            if !usable(b, c)
                || !usable(c, a)
                || thin(&[position(a), position(b), position(c)])
                || (0..count).any(|p| p != a && p != b && p != c && inside(p))
                || front
                    .iter()
                    .any(|line| ways.iter().any(|way| flat.cross(line, way)))
                || touching([a, b, c])
            {
                continue;
            }
            found = Some(c);
            break;
        }
        let c = found?;
        for (from, to) in [(b, c), (c, a)] {
            if let Some(i) = front.iter().position(|line| line.is(from, to)) {
                front.swap_remove(i);
            } else {
                added.insert(ends(from, to));
                front.push(flat.line(to, from));
            }
        }
        out.push([a, b, c]);
    }
    let covered: f64 = out.iter().map(|&[a, b, c]| flat.turn(a, b, c)).sum();
    let face: f64 = areas.iter().sum();
    let adds_up = (covered - face).abs() <= outline * 1e-9;
    if out.len() != wanted || !adds_up {
        return None;
    }
    joined.extend(added);
    Some(out)
}

/// A bent face of a part as triangles with their edges, which are numbered down from `next_edge`.
fn split(
    face: &Bounded,
    joined: &mut Joined,
    next_edge: &mut EntityId,
    work: &mut usize,
    (limit, most_off): (f64, f64),
) -> Option<Vec<Bounded>> {
    let count = face.edges.len();
    if count > MOST_CORNERS {
        return None;
    }
    // Each corner with where it is, and the side that starts there with the corner it ends at.
    let mut corners: Vec<(EntityId, Point)> = Vec::with_capacity(count);
    let mut sides: HashMap<(usize, usize), Side> = HashMap::new();
    let mut lengths = Vec::with_capacity(face.face.holes.len() + 1);
    let mut rest = face.edges.as_slice();
    for points in face.loops() {
        let (around, others) = rest.split_at_checked(points.len())?;
        rest = others;
        let first = corners.len();
        lengths.push(around.len());
        for (i, &side) in around.iter().enumerate() {
            corners.push(side.from);
            sides.insert((first + i, first + (i + 1) % around.len()), side);
        }
    }
    let ids: HashSet<EntityId> = corners.iter().map(|corner| corner.0).collect();
    if ids.len() != count {
        return None;
    }
    let points: Vec<Point> = corners.iter().map(|corner| corner.1).collect();
    let triangles = triangles(&lengths, &points, joined, work, (limit, most_off))?;
    let mut diagonals: HashMap<(usize, usize), EntityId> = HashMap::new();
    let mut out = Vec::with_capacity(triangles.len());
    for [a, b, c] in triangles {
        let mut around = Vec::with_capacity(3);
        for (from, to) in [(a, b), (b, c), (c, a)] {
            let side = match sides.get(&(from, to)) {
                Some(&side) => side,
                None => {
                    let ends = (from.min(to), from.max(to));
                    let edge = match diagonals.get(&ends) {
                        Some(&edge) => edge,
                        None => {
                            *next_edge = next_edge.checked_sub(1)?;
                            diagonals.insert(ends, *next_edge);
                            *next_edge
                        }
                    };
                    Side {
                        edge,
                        forward: from < to,
                        from: *corners.get(from)?,
                        to: *corners.get(to)?,
                    }
                }
            };
            around.push(side);
        }
        out.push(face.outlined(around, Vec::new()));
    }
    Some(out)
}

/// A bent face without edges as triangles.
pub(crate) fn split_face(
    face: &Face,
    joined: &mut Joined,
    work: &mut usize,
    (limit, most_off): (f64, f64),
) -> Option<Vec<Face>> {
    let loops = || std::iter::once(&face.outer).chain(&face.holes);
    let lengths: Vec<usize> = loops().map(Vec::len).collect();
    let corners: Vec<Point> = loops().flatten().copied().collect();
    let triangles = triangles(&lengths, &corners, joined, work, (limit, most_off))?;
    let triangles = triangles.into_iter().map(|triangle| {
        Some(Face {
            outer: triangle
                .iter()
                .map(|&corner| corners.get(corner).copied())
                .collect::<Option<_>>()?,
            holes: Vec::new(),
            color: face.color,
            material: face.material,
        })
    });
    triangles.collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use openskp::Definition;

    use super::*;
    use crate::loops;
    use crate::map::tests::{box_faces, corners, mapped, shape};
    use crate::{Body, Limits};

    fn counted(definition: &Definition) -> (Body, usize, usize) {
        let mut model = openskp::SkpModel::default();
        *model.root_mut() = definition.clone();
        let doc = crate::map::document(&model, &Limits::default(), &Default::default()).unwrap();
        let mut bodies = doc.parts[0].bodies.clone();
        assert_eq!(bodies.len(), 1);
        (bodies.remove(0), doc.thin_faces, doc.bent_faces)
    }

    fn unit() -> Vec<Point> {
        corners([0.0; 3], [1.0; 3])
    }

    /// Cubic inches.
    fn volume(body: &Body) -> f64 {
        let loops = body
            .all_faces()
            .flat_map(|face| std::iter::once(&face.outer).chain(&face.holes));
        let sum: f64 = loops.map(|p| dot(area_vector(p), p[0]) / 3.0).sum();
        sum / crate::map::MM_PER_INCH.powi(3)
    }

    fn all_flat(body: &Body) -> bool {
        body.all_faces().all(|face| flaw(face).is_none())
    }

    #[test]
    fn a_bent_face_is_split_into_triangles() {
        let mut points = unit();
        points[7][2] = 1.0 + raised(0.2);
        let (body, thin, bent) = counted(&shape(&points, &box_faces(0)));
        assert_eq!((thin, bent), (0, 1));
        assert!(body.closed && all_flat(&body), "{:?}", body.open);
        assert_eq!(body.faces.len(), 7);
        assert!(volume(&body) > 1.0 && volume(&body) < 1.005);
    }

    /// Millimeters in the inches of a shape.
    fn raised(mm: f64) -> f64 {
        mm / crate::map::MM_PER_INCH
    }

    /// The body of a unit box with one corner raised, drawn a thousand times too large and placed
    /// at each of `scales`, as read and after rigid placements.
    fn oversized(scales: &[f64]) -> (Body, Vec<Body>) {
        let mut points = corners([0.0; 3], [1000.0; 3]);
        points[7][2] = 1000.0 + raised(5.0);
        let mut boxed = shape(&points, &box_faces(0));
        boxed.id = 2;
        let mut model = openskp::SkpModel::default();
        model.definitions.insert(2, boxed);
        for &s in scales {
            model.root_mut().instances.push(openskp::Instance {
                ref_idx: Some(2),
                matrix: vec![s, 0.0, 0.0, 0.0, s, 0.0, 0.0, 0.0, s, 0.0, 0.0, 0.0, 1.0],
                ..Default::default()
            });
        }
        let limits = Limits::default();
        let doc = crate::map::document(&model, &limits, &Default::default()).unwrap();
        let rigid = doc.with_rigid_placements(&limits).unwrap();
        let bodies = |doc: &crate::Document| {
            let parts = doc.parts.iter().filter(|part| !part.bodies.is_empty());
            parts.map(|part| part.bodies[0].clone()).collect::<Vec<_>>()
        };
        (bodies(&doc).remove(0), bodies(&rigid))
    }

    #[test]
    fn a_bent_face_is_split_by_how_far_off_it_is_as_placed() {
        let (body, copies) = oversized(&[0.001]);
        assert!(body.closed && all_flat(&body), "{:?}", body.open);
        assert_eq!(body.faces.len(), 7);
        assert_eq!(copies.len(), 1);
        assert!(copies[0].closed && all_flat(&copies[0]));
        // The largest size counts.
        for scales in [&[1.0][..], &[1.0, 0.001], &[0.001, 1.0]] {
            let (body, _) = oversized(scales);
            assert_eq!(
                body.open.unwrap().reason,
                OpenReason::BentFace,
                "{scales:?}"
            );
        }
    }

    #[test]
    fn a_face_bent_too_far_to_split_leaves_the_body_open() {
        let mut points = unit();
        points[7][2] = 1.0 + raised(1.0);
        let (body, _, bent) = counted(&shape(&points, &box_faces(0)));
        assert_eq!((body.faces.len(), body.closed, bent), (6, false, 1));
        assert_eq!(body.open.unwrap().reason, OpenReason::BentFace);
    }

    #[test]
    fn a_face_within_the_limit_stays_whole() {
        let mut points = unit();
        // A little under 0.001 mm.
        points[7][2] = 1.0 + 0.0009 / crate::map::MM_PER_INCH;
        let (body, _, bent) = counted(&shape(&points, &box_faces(0)));
        assert_eq!((body.faces.len(), body.closed, bent), (6, true, 0));
    }

    #[test]
    fn a_bent_face_with_a_hole_is_split() {
        let mut points = corners([0.0; 3], [3.0; 3]);
        points.extend(corners([1.0, 1.0, 0.0], [2.0, 2.0, 3.0]));
        let mut faces = box_faces(0);
        faces.extend(box_faces(8).into_iter().skip(2));
        faces[0].push(vec![8, 9, 11, 10]);
        faces[1].push(vec![12, 14, 15, 13]);
        // A corner of the hole in the top is raised, which leaves the walls of the hole flat.
        points[12][2] = 3.0 + raised(0.2);
        let (body, thin, bent) = counted(&shape(&points, &faces));
        assert_eq!((thin, bent), (0, 1));
        assert!(body.closed && all_flat(&body), "{:?}", body.open);
        // The volume under the top, from the faces it came out as: each is a triangle, or level.
        let inch = crate::map::MM_PER_INCH;
        let (mut seen, mut under) = (0.0, 0.0);
        for face in &body.faces {
            if face.outer.iter().any(|&[.., z]| z < 2.9 * inch) {
                continue;
            }
            let level = face.outer.iter().all(|&[.., z]| z == 3.0 * inch);
            assert!(level || (face.outer.len(), face.holes.len()) == (3, 0));
            let loops = std::iter::once(&face.outer).chain(&face.holes);
            let area: f64 = loops.map(|points| area_vector(points)[2]).sum();
            let height: f64 = face.outer.iter().map(|&[.., z]| z).sum();
            seen += area / inch.powi(2);
            under += area * height / face.outer.len() as f64 / inch.powi(3);
        }
        assert!((seen - 8.0).abs() < 1e-9, "{seen}");
        assert!((volume(&body) - under).abs() < 1e-9, "{}", volume(&body));
        // At most a third of the rise over all of it.
        assert!(under > 24.0 && under <= 24.0 + raised(0.2) * 8.0 / 3.0);
    }

    #[test]
    fn a_bent_face_with_too_many_corners_leaves_the_body_open() {
        // A prism over a polygon, with one corner of its top raised.
        let count = MOST_CORNERS + 1;
        let mut points = Vec::new();
        for z in [0.0, 1.0] {
            points.extend((0..count).map(|i| {
                let (sin, cos) = (std::f64::consts::TAU * i as f64 / count as f64).sin_cos();
                [100.0 * cos, 100.0 * sin, z]
            }));
        }
        points[count][2] = 1.0 + raised(0.2);
        let mut faces = vec![
            vec![(0..count).rev().collect()],
            vec![(count..2 * count).collect()],
        ];
        faces.extend((0..count).map(|i| {
            let next = (i + 1) % count;
            vec![vec![i, next, next + count, i + count]]
        }));
        let (body, _, bent) = counted(&shape(&points, &faces));
        assert!(bent >= 1 && !body.closed);
        assert_eq!(body.open.unwrap().reason, OpenReason::BentFace);
    }

    /// A box with a second corner in the place of corner 1, used by one side, and two needles
    /// over the gaps that leaves.
    #[test]
    fn needles_that_run_back_are_left_out_and_the_box_stays_closed() {
        let mut points = unit();
        points.push(points[1]);
        let mut faces = box_faces(0);
        faces[5] = vec![vec![8, 3, 7, 5]];
        faces.push(vec![vec![1, 3, 8]]);
        faces.push(vec![vec![5, 1, 8]]);
        let (body, thin, bent) = counted(&shape(&points, &faces));
        assert_eq!((thin, bent), (2, 0));
        assert!(body.closed, "{:?}", body.open);
        assert_eq!(body.faces.len(), 6);
        assert!(body.faces.iter().all(|face| face.outer.len() == 4));
        assert!((volume(&body) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_needle_over_a_corner_on_an_edge_leaves_the_box_open() {
        // One side has a corner in the middle of an edge that the other side walks past.
        let mut points = unit();
        points.push([1.0, 0.5, 0.0]);
        let mut faces = box_faces(0);
        faces[0] = vec![vec![0, 2, 3, 8, 1]];
        faces.push(vec![vec![1, 8, 3]]);
        let (body, thin, _) = counted(&shape(&points, &faces));
        assert_eq!(thin, 1);
        assert!(!body.closed);
        assert_eq!(body.open.unwrap().reason, OpenReason::ThinFace);
        assert_eq!(body.faces.len(), 7);
    }

    /// Squares in one plane, each with its lowest corner, its size, and whether it is a hole.
    fn squares(all: &[([f64; 2], f64, bool)]) -> Option<usize> {
        let mut corners = Vec::new();
        for &([x, y], size, hole) in all {
            let mut square = [[0.0, 0.0], [size, 0.0], [size, size], [0.0, size]];
            if hole {
                square.reverse();
            }
            corners.extend(square.map(|[a, b]| [x + a, y + b, 0.0]));
        }
        let lengths = vec![4; all.len()];
        let found = triangles(
            &lengths,
            &corners,
            &mut Joined::new(),
            &mut 0,
            (loops::SHORT, MOST_SPLIT_OFF),
        );
        found.map(|found| found.len())
    }

    #[test]
    fn holes_must_be_in_the_outline_and_apart() {
        let outline = ([0.0, 0.0], 10.0, false);
        assert_eq!(squares(&[outline, ([2.0, 2.0], 6.0, true)]), Some(8));
        // Outside the outline, in another hole, and running the wrong way.
        assert_eq!(squares(&[outline, ([20.0, 2.0], 3.0, true)]), None);
        let nested = [outline, ([2.0, 2.0], 6.0, true), ([4.0, 4.0], 2.0, true)];
        assert_eq!(squares(&nested), None);
        assert_eq!(squares(&[outline, ([2.0, 2.0], 6.0, false)]), None);
    }

    #[test]
    fn lines_with_their_length_give_the_same_sides() {
        let mut state = 9_u64;
        let mut below = |count: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % count
        };
        let mut seen = [0; 3];
        for _ in 0..2000 {
            // Many in one line, or a little beside it, and some in one place.
            let mut value = || below(5) as f64 / 3.0 + [0.0, 0.0, 1e-7, 1e-5][below(4)];
            let flat = Flat {
                at: (0..5).map(|_| [value(), value()]).collect(),
                near: 1e-6,
            };
            let side = |a: usize, b: usize, c: usize| {
                let ([ax, ay], [bx, by]) = (flat.get(a), flat.get(b));
                let off = flat.turn(a, b, c) / (bx - ax).hypot(by - ay);
                i8::from(off > flat.near) - i8::from(off < -flat.near)
            };
            for (a, b) in (0..5).flat_map(|a| (0..5).map(move |b| (a, b))) {
                let (line, back) = (flat.line(a, b), flat.line(b, a).turned());
                for c in 0..5 {
                    let wanted = side(a, b, c);
                    assert_eq!(flat.side(&line, flat.get(c)), wanted);
                    assert_eq!(flat.side(&back, flat.get(c)), wanted);
                    seen[(wanted + 1) as usize] += 1;
                    let d = (c + 1) % 5;
                    let crossed = wanted * side(a, b, d) < 0 && side(c, d, a) * side(c, d, b) < 0;
                    assert_eq!(flat.cross(&line, &flat.line(c, d)), crossed);
                }
            }
        }
        assert!(seen.iter().all(|&count| count > 1000), "{seen:?}");
    }

    #[test]
    fn a_short_side_of_a_large_face_is_not_taken_for_touching() {
        // 30 m, with a side of 0.001 mm, and a corner 100 mm beside it.
        let outline = [
            [0.0, 0.0],
            [30000.0, 0.0],
            [30000.0, 1000.0],
            [30000.0, 1000.001],
            [30000.0, 30000.0],
            [0.0, 30000.0],
            [0.0, 2000.0],
            [29900.0, 1000.0005],
            [0.0, 500.0],
        ];
        let mut points: Vec<Point> = outline.map(|[x, y]| [raised(x), raised(y), 0.0]).to_vec();
        points[4][2] = raised(0.2);
        let (body, _, bent) = counted(&shape(&points, &[vec![(0..9).collect()]]));
        assert_eq!(bent, 1);
        assert!(body.faces.len() > 1 && all_flat(&body));
    }

    #[test]
    fn no_triangle_has_a_corner_on_its_other_side() {
        // The fourth corner is just off the line between the first and the third.
        let corners = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [5.0, 5.00005, 0.0],
            [0.0, 10.0, 0.0],
        ];
        let found = triangles(
            &[5],
            &corners,
            &mut Joined::new(),
            &mut 0,
            (loops::SHORT, MOST_SPLIT_OFF),
        )
        .unwrap();
        assert_eq!(found.len(), 3);
        let needle = |mut triangle: [usize; 3]| {
            triangle.sort_unstable();
            triangle == [0, 2, 3]
        };
        assert!(!found.into_iter().any(needle), "a needle");
    }

    #[test]
    fn a_join_may_keep_a_bend_but_not_make_one() {
        let square = |lifted: usize, by: f64, from: f64| {
            let mut outer = vec![
                [from, 0.0, 0.0],
                [from + 10.0, 0.0, 0.0],
                [from + 10.0, 10.0, 0.0],
                [from, 10.0, 0.0],
            ];
            outer[lifted][2] = by;
            Face {
                outer,
                ..Face::default()
            }
        };
        let (bent, sound) = (square(2, 0.01, 0.0), square(2, 0.0, 10.0));
        let adds_no = |joined: &Face| {
            let sources = [&bent, &sound].into_iter().map(|face| (face, flaw(face)));
            adds_no_flaw((joined, flaw(joined)), sources)
        };
        assert!(adds_no(&sound));
        assert!(adds_no(&bent));
        // Bent at another corner, and bent further.
        assert!(!adds_no(&square(1, 0.01, 0.0)));
        assert!(!adds_no(&square(2, 0.02, 0.0)));
    }

    /// The size of a face, how far it is off its plane, and where, all of it worked out anew.
    fn measured(face: &Face) -> (f64, Point, f64) {
        let base = face.outer[0];
        let loops = || std::iter::once(&face.outer).chain(&face.holes).flatten();
        let size = loops().map(|&p| length(minus(p, base))).fold(0.0, f64::max);
        let area = area_vector(&face.outer);
        let normal = area.map(|value| value / length(area));
        let (off, worst) = spread(normal, loops());
        (off, worst, size)
    }

    fn thin_at(outer: &[Point], ratio: f64) -> bool {
        let twice = 2.0 * length(area_vector(outer));
        let away = outer.iter().map(|&p| length(minus(p, outer[0])));
        let size = away.fold(0.0, f64::max);
        !(twice.is_finite() && twice > size * size * ratio)
    }

    fn long_flaw(face: &Face) -> Option<(OpenReason, Point)> {
        if thin_at(&face.outer, THIN) {
            return Some((OpenReason::ThinFace, face.outer[0]));
        }
        let (off, worst, size) = measured(face);
        (off > limit(size) || off.is_nan()).then_some((OpenReason::BentFace, worst))
    }

    fn long_copy_flaw(before: &Face, after: &Face) -> Option<(OpenReason, Point)> {
        if thin_at(&after.outer, CALLER_THIN) {
            return Some((OpenReason::ThinFace, after.outer[0]));
        }
        let (off, worst, size) = measured(after);
        let (.., was) = measured(before);
        let grown = limit(was) * (size / was);
        let most = limit(size).max(grown.min(OFF_PLANE_MM.1));
        (off > most || off.is_nan()).then_some((OpenReason::BentFace, worst))
    }

    #[test]
    fn flaws_are_the_same_as_when_every_value_is_worked_out_anew() {
        let mut state = 3_u64;
        let mut of = |choices: &[f64]| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            choices[(state >> 33) as usize % choices.len()]
        };
        // By none, thin, and bent, for faces and for copies.
        let mut seen = [[0; 3]; 2];
        for _ in 0..50_000 {
            let size = of(&[0.01, 1.0, 900.0, 1100.0, 25_000.0, 26_000.0, 1e9, 1e200]);
            // About as narrow as is thin, for a face and for a copy.
            let narrow = [0.99e-11, 1.01e-11, 0.99e-12, 1.01e-12, 0.3, 1.0, 1.0, 1.0];
            let height = size * of(&narrow);
            // About as far off as is bent.
            let least = [0.0, 0.0, 0.00099, 0.00101, 0.0253, 0.0255];
            let off = of(&least).max(size * of(&[0.0, 0.0, 0.99e-6, 1.01e-6]));
            let mut outer = vec![
                [0.1, 0.7, 0.0],
                [size, 0.0, 0.0],
                [size, height, off],
                [size * of(&[0.0, 0.5]), height, 0.0],
            ];
            outer.truncate(of(&[3.0, 4.0, 4.0]) as usize);
            let inside = [[0.2, 0.2], [0.2, 0.4], [0.4, 0.4]];
            let hole = inside.map(|[x, y]| [x * size * 3.0, y * height, off]);
            let face = Face {
                outer,
                holes: if of(&[0.0, 1.0]) > 0.0 {
                    vec![hole.to_vec()]
                } else {
                    Vec::new()
                },
                ..Face::default()
            };
            let kind = |flaw: Option<(OpenReason, Point)>| match flaw {
                None => 0,
                Some((OpenReason::ThinFace, _)) => 1,
                Some(_) => 2,
            };
            let found = flaw(&face);
            assert_eq!(found, long_flaw(&face), "{face:?}");
            seen[0][kind(found)] += 1;
            let alike = of(&[0.001, 0.5, 1.0, 1.99, 25.4, 1000.0]);
            let scale = [alike, alike * of(&[1.0, 1.0, 3.0, 1e-11]), alike];
            let mut copy = face.clone();
            let Face { outer, holes, .. } = &mut copy;
            for point in outer.iter_mut().chain(holes.iter_mut().flatten()) {
                *point = [0, 1, 2].map(|i| point[i] * scale[i]);
            }
            let found = copy_flaw(&face, &copy);
            assert_eq!(found, long_copy_flaw(&face, &copy), "{face:?} {scale:?}");
            seen[1][kind(found)] += 1;
        }
        assert!(seen.iter().flatten().all(|&count| count > 1000), "{seen:?}");
    }

    #[test]
    fn a_thin_face_alone_is_kept() {
        let bodies = mapped(&shape(&unit(), &[vec![vec![0, 1, 3, 1]]]));
        assert_eq!(bodies[0].faces.len(), 1);
    }
}
