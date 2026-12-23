//! Faces that have no one plane: too thin to have any, or bent out of theirs. Each face becomes a
//! plane for the caller, so neither kind may be part of a closed body. No corner is moved.

use std::collections::{BTreeMap, HashMap, HashSet};

use openskp::EntityId;

use crate::map::{area_vector, cross, dot, length, minus, Bounded, Groups, Side};
use crate::tags::Budget;
use crate::{Face, OpenReason, Point};

/// A face is too thin when twice its area, beside the square of its size, is at most this. It is
/// ten times what Dutchman needs to make a plane, so that the order of the corners can't matter.
const THIN: f64 = 1e-11;

/// How far a corner may be from the plane of its face, beside the size of the face. The size is
/// the greatest distance from the first corner to another.
const OFF_PLANE: f64 = 1e-6;

/// The same in millimeters, for small faces and for large ones. CAD files commonly state their
/// accuracy as 0.001 mm or finer, and SketchUp takes points closer than 0.001 inch (0.0254 mm)
/// for one.
const OFF_PLANE_MM: (f64, f64) = (0.001, 0.0254);

/// The most corners a bent face may have to be split into triangles.
const MOST_CORNERS: usize = 500;

/// Bounds the steps to split the bent faces of a whole file. Past it, they are left bent.
const MOST_SPLIT_WORK: usize = 200_000_000;

/// What keeps a face from being a flat face, and a place to look.
pub(crate) fn flaw(face: &Face) -> Option<(OpenReason, Point)> {
    let &base = face.outer.first()?;
    if thin(&face.outer) {
        return Some((OpenReason::ThinFace, base));
    }
    let area = area_vector(&face.outer);
    let normal = area.map(|value| value / length(area));
    let loops = || std::iter::once(&face.outer).chain(&face.holes).flatten();
    let size = loops().map(|&p| length(minus(p, base))).fold(0.0, f64::max);
    let (least, most) = OFF_PLANE_MM;
    let limit = (size * OFF_PLANE).clamp(least, most);
    let off = |p: &Point| dot(minus(*p, base), normal).abs();
    let worst = loops().max_by(|a, b| off(a).total_cmp(&off(b)))?;
    // Not "over the limit", so that a distance that is no number counts too.
    let flat = off(worst) <= limit;
    (!flat).then_some((OpenReason::BentFace, *worst))
}

fn thin(outer: &[Point]) -> bool {
    let Some(&base) = outer.first() else {
        return true;
    };
    let twice = 2.0 * length(area_vector(outer));
    let size = outer
        .iter()
        .map(|&p| length(minus(p, base)))
        .fold(0.0, f64::max);
    !(twice.is_finite() && twice > size * size * THIN)
}

/// Counts the faces of one part that have no plane, leaves out the thin ones that a shell closes
/// without, and splits the bent ones into triangles where that is certain. The others stay.
pub(crate) fn mend(faces: Vec<Bounded>, budget: &mut Budget) -> Vec<Bounded> {
    let flaws: Vec<_> = faces
        .iter()
        .map(|bounded| flaw(&bounded.face).map(|(reason, _)| reason))
        .collect();
    let count = |kind| flaws.iter().filter(|&&flaw| flaw == Some(kind)).count();
    let (thin, bent) = (count(OpenReason::ThinFace), count(OpenReason::BentFace));
    budget.thin_faces += thin;
    budget.bent_faces += bent;
    // The thin ones first, as that can change the edges of the faces beside them.
    let faces = match thin {
        0 => faces,
        _ => without_thin(faces, &flaws),
    };
    match bent {
        0 => faces,
        _ => triangulated(faces, &mut budget.split_work),
    }
}

/// The faces with each bent one as triangles, where that is certain.
fn triangulated(faces: Vec<Bounded>, work: &mut usize) -> Vec<Bounded> {
    let sides = || faces.iter().flat_map(|bounded| &bounded.edges);
    let mut next_edge = sides().map(|side| side.edge).fold(0, EntityId::min);
    // Every pair of places that an edge already joins, so that no new one doubles it.
    let mut joined: HashSet<Segment> = sides()
        .map(|side| segment(place(side.from.1), place(side.to.1)))
        .collect();
    let mut out = Vec::with_capacity(faces.len());
    for face in faces {
        let bent = matches!(flaw(&face.face), Some((OpenReason::BentFace, _)));
        let triangles = bent
            .then(|| split(&face, &mut joined, &mut next_edge, work))
            .flatten();
        match triangles {
            Some(triangles) => out.extend(triangles),
            None => out.push(face),
        }
    }
    out
}

type Place = [u64; 3];
type Segment = (Place, Place);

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

/// The corners of one face, laid out on its plane.
struct Flat {
    at: Vec<[f64; 2]>,
    /// Below this, twice the area of a triangle is taken for nothing.
    least: f64,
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

    /// Whether the two lines cross at a place inside both.
    fn cross(&self, (a, b): (usize, usize), (c, d): (usize, usize)) -> bool {
        let apart = |one: f64, two: f64| {
            (one > self.least && two < -self.least) || (one < -self.least && two > self.least)
        };
        apart(self.turn(a, b, c), self.turn(a, b, d))
            && apart(self.turn(c, d, a), self.turn(c, d, b))
    }

    /// Whether corner `c` is on the line between `a` and `b`.
    fn on(&self, (a, b): (usize, usize), c: usize) -> bool {
        let ([ax, ay], [bx, by], [cx, cy]) = (self.get(a), self.get(b), self.get(c));
        self.turn(a, b, c).abs() <= self.least
            && (cx - ax) * (cx - bx) + (cy - ay) * (cy - by) <= 0.0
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

/// The triangles of a bent face over its own corners, or nothing when that is not certain: the
/// loops must not touch or cross, seen along the face's normal, every triangle must have a plane,
/// and no new edge may join places that an edge already joins.
fn split(
    face: &Bounded,
    joined: &mut HashSet<Segment>,
    next_edge: &mut EntityId,
    work: &mut usize,
) -> Option<Vec<Bounded>> {
    let count = face.edges.len();
    if count > MOST_CORNERS {
        return None;
    }
    spend(work, count * count)?;
    // Each corner with where it is, and the side that starts there with the corner it ends at.
    let mut corners: Vec<(EntityId, Point)> = Vec::with_capacity(count);
    let mut sides: HashMap<(usize, usize), Side> = HashMap::new();
    let mut front: Vec<(usize, usize)> = Vec::with_capacity(count);
    let mut rest = face.edges.as_slice();
    for points in face.loops() {
        let (around, others) = rest.split_at_checked(points.len())?;
        rest = others;
        let first = corners.len();
        for (i, &side) in around.iter().enumerate() {
            let ends = (first + i, first + (i + 1) % around.len());
            corners.push(side.from);
            sides.insert(ends, side);
            front.push(ends);
        }
    }
    let ids: HashSet<EntityId> = corners.iter().map(|corner| corner.0).collect();
    let places: HashSet<Place> = corners.iter().map(|corner| place(corner.1)).collect();
    if ids.len() != count || places.len() != count {
        return None;
    }
    let area = area_vector(&face.face.outer);
    let normal = area.map(|value| value / length(area));
    let &(_, base) = corners.first()?;
    let toward = corners
        .iter()
        .map(|&(_, p)| cross(normal, minus(p, base)))
        .max_by(|a, b| length(*a).total_cmp(&length(*b)))?;
    let v = toward.map(|value| value / length(toward));
    let u = cross(v, normal);
    let at: Vec<[f64; 2]> = corners
        .iter()
        .map(|&(_, p)| [dot(minus(p, base), u), dot(minus(p, base), v)])
        .collect();
    let size = at.iter().map(|[x, y]| x.hypot(*y)).fold(0.0, f64::max);
    let flat = Flat {
        at,
        least: size * size * 1e-10,
    };
    if !flat.least.is_finite() {
        return None;
    }
    // The loops must be plain: no two sides cross, and no corner lies on another side.
    for (i, &one) in front.iter().enumerate() {
        if front.iter().skip(i + 1).any(|&two| flat.cross(one, two)) {
            return None;
        }
        if (0..count).any(|c| c != one.0 && c != one.1 && flat.on(one, c)) {
            return None;
        }
    }
    let wanted = (count + 2 * face.face.holes.len()).checked_sub(2)?;
    let position = |i: usize| corners.get(i).map(|corner| corner.1).unwrap_or_default();
    let ends = |a: usize, b: usize| segment(place(position(a)), place(position(b)));
    let mut added: HashSet<Segment> = HashSet::new();
    let mut triangles = Vec::with_capacity(wanted);
    // Each stretch of the front needs a triangle on its left.
    while let Some((a, b)) = front.pop() {
        if triangles.len() == wanted {
            return None;
        }
        spend(work, count)?;
        let mut others: Vec<(f64, usize)> = (0..count)
            .filter(|&c| c != a && c != b && flat.turn(a, b, c) > flat.least)
            .map(|c| (flat.cosine(a, b, c), c))
            .collect();
        // The widest angle first, which gives the best shaped triangles.
        others.sort_by(|one, two| one.0.total_cmp(&two.0));
        let mut found = None;
        for (_, c) in others {
            spend(work, count + 2 * front.len())?;
            let inside = |p: usize| {
                [(a, b), (b, c), (c, a)]
                    .iter()
                    .all(|&(from, to)| flat.turn(from, to, p) >= -flat.least)
            };
            // A side of the triangle is on the front, or is a new edge.
            let usable = |from: usize, to: usize| {
                front.contains(&(from, to))
                    || (!joined.contains(&ends(from, to)) && !added.contains(&ends(from, to)))
            };
            if !usable(b, c)
                || !usable(c, a)
                || thin(&[position(a), position(b), position(c)])
                || (0..count).any(|p| p != a && p != b && p != c && inside(p))
                || front
                    .iter()
                    .any(|&line| flat.cross(line, (a, c)) || flat.cross(line, (c, b)))
            {
                continue;
            }
            found = Some(c);
            break;
        }
        let c = found?;
        for (from, to) in [(b, c), (c, a)] {
            if let Some(i) = front.iter().position(|&line| line == (from, to)) {
                front.swap_remove(i);
            } else {
                added.insert(ends(from, to));
                front.push((to, from));
            }
        }
        triangles.push([a, b, c]);
    }
    if triangles.len() != wanted {
        return None;
    }
    let mut diagonals: HashMap<(usize, usize), EntityId> = HashMap::new();
    let mut out = Vec::with_capacity(triangles.len());
    for [a, b, c] in triangles {
        let mut around = Vec::with_capacity(3);
        for (from, to) in [(a, b), (b, c), (c, a)] {
            let side = match sides.get(&(from, to)) {
                Some(&side) => side,
                None => {
                    let ends = (from.min(to), from.max(to));
                    let edge = *diagonals.entry(ends).or_insert_with(|| {
                        *next_edge -= 1;
                        *next_edge
                    });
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
    joined.extend(added);
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use openskp::Definition;

    use super::*;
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
        points[7][2] = 1.1;
        let (body, thin, bent) = counted(&shape(&points, &box_faces(0)));
        assert_eq!((thin, bent), (0, 1));
        assert!(body.closed && all_flat(&body), "{:?}", body.open);
        assert_eq!(body.faces.len(), 7);
        assert!(volume(&body) > 1.0 && volume(&body) < 1.05);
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
        points[12][2] = 3.1;
        let (body, thin, bent) = counted(&shape(&points, &faces));
        assert_eq!((thin, bent), (0, 1));
        assert!(body.closed && all_flat(&body), "{:?}", body.open);
        assert!(volume(&body) > 24.0 && volume(&body) < 24.3);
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
        points[count][2] = 1.5;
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

    #[test]
    fn a_thin_face_alone_is_kept() {
        let bodies = mapped(&shape(&unit(), &[vec![vec![0, 1, 3, 1]]]));
        assert_eq!(bodies[0].faces.len(), 1);
    }
}
