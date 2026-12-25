//! Loops a CAD kernel can take. It refuses a face with the same corner twice in a row, or with a
//! loop that crosses or touches itself or another, or a hole outside the outer loop, and one such
//! face can keep a whole solid from opening. SketchUp allows some of these.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use openskp::EntityId;

use crate::map::{area_vector, cross, dot, length, minus, Bounded, Side};
use crate::small;
use crate::strips::Strips;
use crate::turned;
use crate::{Body, Face, Instance, OpenReason, Part, Point};

/// Corners nearer than this, in millimeters as placed, count as one place.
pub(crate) const SHORT: f64 = 1e-4;

/// The most corners that may be merged into one.
const MOST_MERGED: usize = 16;

/// Bounds the comparisons of one face. Past it, the face counts as unchecked.
const MOST_PAIRS: usize = 50_000_000;

/// Bounds the comparisons for one document, its scaled copies included. Past it, faces count as
/// unchecked.
pub(crate) const MOST_COMPARED: usize = 1 << 30;

/// Faces with no more corners than this are compared without looking for the better axis first.
const FEW_CORNERS: usize = 32;

/// From this many comparisons for each side, those that have to be looked at are found by strips.
const MANY_PAIRS: usize = 16;

/// How often a loop is asked what is inside it before its sides are put in strips.
const FEW_TIMES: usize = 4;

/// The comparisons any face may have, however few its corners.
const LEAST_PAIRS: usize = 4_000_000;

/// The most places where a face touches itself that are kept track of.
const MOST_PLACES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check {
    Valid,
    Invalid,
    /// Too many corners close together to compare them all.
    Unchecked,
}

/// The largest scale each part is placed at, those of the placements around it included, or 1 for
/// a part that is placed nowhere. Parents come before their children.
pub(crate) fn scales(instances: &[Instance], parts: usize) -> Vec<f64> {
    let mut largest = vec![0.0_f64; parts];
    let mut placed: Vec<[Point; 3]> = Vec::with_capacity(instances.len());
    for instance in instances {
        let [a, b, c, _, d, e, f, _, g, h, i, ..] = instance.transform;
        let mut columns = [[a, b, c], [d, e, f], [g, h, i]];
        if let Some(&[x, y, z]) = instance.parent.and_then(|parent| placed.get(parent)) {
            columns = columns.map(|[u, v, w]| {
                let [a, b, c] = x;
                let ([d, e, f], [g, h, i]) = (y, z);
                [
                    a * u + d * v + g * w,
                    b * u + e * v + h * w,
                    c * u + f * v + i * w,
                ]
            });
        }
        placed.push(columns);
        // At least the most that any length grows, and just that without shear.
        let rows = columns.map(|one| columns.map(|two| dot(one, two).abs()).iter().sum::<f64>());
        let scale = rows.into_iter().fold(0.0, f64::max).sqrt();
        if let Some(slot) = largest.get_mut(instance.part) {
            *slot = slot.max(scale);
        }
    }
    let placed = |scale: f64| if scale > 0.0 { scale } else { 1.0 };
    largest.into_iter().map(placed).collect()
}

/// The limit for short edges of a part placed at no more than `scale`, in its own millimeters:
/// [`SHORT`] by the scale when that is above one.
pub(crate) fn short_at(scale: f64) -> f64 {
    SHORT / scale.max(1.0)
}

/// [`short_at`] for each part.
pub(crate) fn limits(instances: &[Instance], parts: usize) -> Vec<f64> {
    scales(instances, parts).into_iter().map(short_at).collect()
}

/// Merges the corners of short edges among the faces of one definition, and splits faces whose
/// outer loop touches itself. Also returns the edges that are still too short.
pub(crate) fn clean(
    mut faces: Vec<Bounded>,
    limit: f64,
    left: &Cell<usize>,
) -> (Vec<Bounded>, HashSet<EntityId>) {
    let stuck = merge_corners(&mut faces, limit);
    let mut out = Vec::with_capacity(faces.len());
    for face in faces {
        match split(&face, limit, left) {
            Some(pieces) => out.extend(pieces),
            None => out.push(face),
        }
    }
    (out, stuck)
}

/// The sides of each loop of a face, the outer one first. Only for faces that are as they were
/// made, as turning one over reorders its sides.
fn sides_of(face: &Bounded) -> impl Iterator<Item = &[Side]> {
    let mut rest = face.edges.as_slice();
    face.loops().filter_map(move |points| {
        let (around, left) = rest.split_at_checked(points.len())?;
        rest = left;
        Some(around)
    })
}

fn merge_corners(faces: &mut [Bounded], limit: f64) -> HashSet<EntityId> {
    // Nearly every part has no short edge, and then needs nothing built.
    let mut all = faces.iter().flat_map(|face| &face.edges);
    if !all.any(|side| length(minus(side.from.1, side.to.1)) < limit) {
        return HashSet::new();
    }
    let sides = faces.iter().flat_map(|face| &face.edges);
    let at: BTreeMap<EntityId, Point> = sides.map(|side| side.from).collect();
    let (ids, points): (Vec<EntityId>, Vec<Point>) = at.into_iter().unzip();
    let index: HashMap<EntityId, usize> = ids.iter().copied().zip(0..).collect();
    let corner = |id: EntityId| index.get(&id).copied().unwrap_or(usize::MAX);
    let loops: Vec<Vec<usize>> = faces
        .iter()
        .flat_map(sides_of)
        .map(|around| around.iter().map(|side| corner(side.from.0)).collect())
        .collect();
    let (stands, short) = collapse(&points, &loops, limit);
    if stands.iter().enumerate().all(|(a, &b)| a == b) && short.is_empty() {
        return HashSet::new();
    }
    let sides = faces.iter().flat_map(|face| &face.edges);
    let still = sides
        .filter(|side| short.contains(&pair(corner(side.from.0), corner(side.to.0))))
        .map(|side| side.edge)
        .collect();
    let moved = |end: (EntityId, Point)| {
        let to = stands.get(corner(end.0));
        let to = to.and_then(|&to| ids.get(to).copied().zip(points.get(to).copied()));
        to.unwrap_or(end)
    };
    for face in faces {
        let changes = |side: &Side| moved(side.from).0 != side.from.0;
        if !face.edges.iter().any(changes) {
            continue;
        }
        let mut loops = sides_of(face).map(|around| {
            let around = around.iter().map(|&side| Side {
                from: moved(side.from),
                to: moved(side.to),
                ..side
            });
            around
                .filter(|side| side.from.0 != side.to.0)
                .collect::<Vec<_>>()
        });
        let Some(outer) = loops.next() else {
            continue;
        };
        let holes = loops.collect();
        *face = face.outlined(outer, holes);
    }
    still
}

fn pair(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}

/// Each side of each loop, as the loop and the two corners.
fn walked(loops: &[Vec<usize>]) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
    loops.iter().enumerate().flat_map(|(ring, around)| {
        let next = around.iter().cycle().skip(1);
        around.iter().zip(next).map(move |(&a, &b)| (ring, a, b))
    })
}

/// Merges the two corners of a short edge when every loop with both can drop one: it has the edge
/// and keeps three corners, and no two edges end up in one place. Returns which corner stands for
/// each, and the pairs of corners whose edge is still too short.
fn collapse(
    points: &[Point],
    loops: &[Vec<usize>],
    limit: f64,
) -> (Vec<usize>, HashSet<(usize, usize)>) {
    let mut stands: Vec<usize> = (0..points.len()).collect();
    let close = |a: usize, b: usize| match (points.get(a), points.get(b)) {
        (Some(&a), Some(&b)) => length(minus(a, b)) < limit,
        _ => false,
    };
    let short: BTreeSet<(usize, usize)> = walked(loops)
        .filter(|&(_, a, b)| a != b && close(a, b))
        .map(|(_, a, b)| pair(a, b))
        .collect();
    if short.is_empty() {
        return (stands, HashSet::new());
    }
    let ends: HashSet<usize> = short.iter().flat_map(|&(a, b)| [a, b]).collect();
    // By corner: its neighbors. By the corner that stands for others: its loops, how often each
    // has it, and who it stands for.
    let mut near: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut on: HashMap<usize, HashSet<usize>> = HashMap::new();
    let mut times: HashMap<(usize, usize), usize> = HashMap::new();
    let mut adjacent: HashSet<(usize, (usize, usize))> = HashSet::new();
    let mut size: Vec<usize> = loops.iter().map(Vec::len).collect();
    for (ring, a, b) in walked(loops) {
        if ends.contains(&a) {
            near.entry(a).or_default().push(b);
            on.entry(a).or_default().insert(ring);
            *times.entry((ring, a)).or_default() += 1;
        }
        if ends.contains(&b) {
            near.entry(b).or_default().push(a);
        }
        if short.contains(&pair(a, b)) {
            adjacent.insert((ring, pair(a, b)));
        }
    }
    let mut members: HashMap<usize, Vec<usize>> =
        ends.iter().map(|&end| (end, vec![end])).collect();
    let corners: usize = size.iter().sum();
    let mut work = corners.saturating_mul(16).saturating_add(100_000);
    for &(a, b) in &short {
        let (Some(&a), Some(&b)) = (stands.get(a), stands.get(b)) else {
            continue;
        };
        let (keep, gone) = pair(a, b);
        let (Some(kept), Some(going)) = (members.get(&keep), members.get(&gone)) else {
            continue;
        };
        if keep == gone
            || kept.len() + going.len() > MOST_MERGED
            || !going.iter().all(|&corner| close(keep, corner))
        {
            continue;
        }
        let (Some(here), Some(there)) = (on.get(&keep), on.get(&gone)) else {
            continue;
        };
        let around = |of: &[usize]| {
            let lengths = of.iter().map(|c| near.get(c).map_or(0, Vec::len));
            lengths.sum::<usize>()
        };
        let cost = around(kept) + around(going) + here.len().min(there.len());
        let Some(left) = work.checked_sub(cost) else {
            break;
        };
        work = left;
        let beside = |of: &[usize]| {
            let all = of.iter().filter_map(|c| near.get(c)).flatten();
            all.filter_map(|&next| stands.get(next).copied())
                .filter(|&next| next != keep && next != gone)
                .collect::<HashSet<_>>()
        };
        // A corner next to both would get two edges to the merged one.
        if !beside(kept).is_disjoint(&beside(going)) {
            continue;
        }
        let (few, many) = if here.len() <= there.len() {
            (here, there)
        } else {
            (there, here)
        };
        let shared: Vec<usize> = few.iter().copied().filter(|r| many.contains(r)).collect();
        let can_drop = |&ring: &usize| {
            let once = |of: usize| times.get(&(ring, of)) == Some(&1);
            let joined = || {
                kept.iter().any(|&x| {
                    going
                        .iter()
                        .any(|&y| adjacent.contains(&(ring, pair(x, y))))
                })
            };
            once(keep) && once(gone) && size.get(ring).is_some_and(|&n| n > 3) && joined()
        };
        if !shared.iter().all(can_drop) {
            continue;
        }
        for corner in members.remove(&gone).unwrap_or_default() {
            if let Some(slot) = stands.get_mut(corner) {
                *slot = keep;
            }
            members.entry(keep).or_default().push(corner);
        }
        for ring in on.remove(&gone).unwrap_or_default() {
            let count = times.remove(&(ring, gone)).unwrap_or(0);
            if on.entry(keep).or_default().insert(ring) {
                times.insert((ring, keep), count);
            } else if let Some(size) = size.get_mut(ring) {
                *size = size.saturating_sub(1);
            }
        }
    }
    let now = |corner: usize| stands.get(corner).copied().unwrap_or(corner);
    let still = walked(loops)
        .filter(|&(_, a, b)| now(a) != now(b) && close(now(a), now(b)))
        .map(|(_, a, b)| pair(a, b))
        .collect();
    (stands, still)
}

/// The faces that a face with a pinched outer loop falls into, when that is exact: each part of the
/// loop turns the way the face does, and none crosses, holds, or touches another but at corners.
/// Every edge stays, walked as before.
fn split(face: &Bounded, limit: f64, left: &Cell<usize>) -> Option<Vec<Bounded>> {
    let mut loops = sides_of(face);
    let outer = loops.next()?;
    // Told at once for the usual small face.
    let once = |(i, one): (usize, &Side)| outer.iter().skip(i + 1).all(|s| s.from.0 != one.from.0);
    if outer.len() <= FEW_CORNERS && outer.iter().enumerate().all(once) {
        return None;
    }
    let mut seen = HashSet::new();
    // Counted in full, so that the holes are held against every corner.
    let repeated = outer.iter().filter(|s| !seen.insert(s.from.0)).count();
    if repeated == 0 {
        return None;
    }
    let holes: Vec<&[Side]> = loops.collect();
    if holes
        .iter()
        .copied()
        .flatten()
        .any(|s| !seen.insert(s.from.0))
    {
        return None;
    }
    let mut open: Vec<(usize, Side)> = Vec::new();
    let mut start: HashMap<EntityId, usize> = HashMap::new();
    let mut parts: Vec<Vec<(usize, Side)>> = Vec::new();
    for (position, &side) in outer.iter().enumerate() {
        start.insert(side.from.0, open.len());
        open.push((position, side));
        if let Some(&from) = start.get(&side.to.0) {
            let part = open.split_off(from.min(open.len()));
            for (_, side) in &part {
                start.remove(&side.from.0);
            }
            parts.push(part);
        }
    }
    if !open.is_empty() || parts.len() < 2 {
        return None;
    }
    parts.sort_by_key(|part| part.first().map(|&(position, _)| position));
    let parts: Vec<Vec<Side>> = parts
        .into_iter()
        .map(|part| part.into_iter().map(|(_, side)| side).collect())
        .collect();
    let points = |sides: &[Side]| sides.iter().map(|s| s.from.1).collect::<Vec<Point>>();
    let up = area_vector(&face.face.outer);
    let outers: Vec<Vec<Point>> = parts.iter().map(|part| points(part)).collect();
    let turned = |part: &Vec<Point>| part.len() >= 3 && dot(area_vector(part), up) > 0.0;
    if !outers.iter().all(turned) {
        return None;
    }
    let inner: Vec<Vec<Point>> = holes.iter().map(|hole| points(hole)).collect();
    let all: Vec<&[Point]> = outers.iter().chain(&inner).map(Vec::as_slice).collect();
    let (check, within) = check_loops(&all, outers.len(), (limit, left), &mut |_| true);
    if check != Check::Valid {
        return None;
    }
    let mut own: Vec<Vec<Vec<Side>>> = vec![Vec::new(); parts.len()];
    for (index, hole) in holes.iter().enumerate() {
        let part = within.get(outers.len() + index).copied().flatten()?;
        own.get_mut(part)?.push(hole.to_vec());
    }
    let pieces = parts.into_iter().zip(own);
    Some(
        pieces
            .map(|(outer, holes)| face.outlined(outer, holes))
            .collect(),
    )
}

/// The first edge in `stuck` that these faces have, as a reason they can't be part of a solid.
pub(crate) fn short_edge<'a>(
    faces: impl Iterator<Item = &'a Bounded>,
    stuck: &HashSet<EntityId>,
) -> Option<(OpenReason, Point)> {
    if stuck.is_empty() {
        return None;
    }
    let mut sides = faces.flat_map(|face| &face.edges);
    let side = sides.find(|side| stuck.contains(&side.edge))?;
    Some((OpenReason::ShortEdge, halfway(side.from.1, side.to.1)))
}

fn halfway([a, b, c]: Point, [x, y, z]: Point) -> Point {
    [a / 2.0 + x / 2.0, b / 2.0 + y / 2.0, c / 2.0 + z / 2.0]
}

/// Merges the corners that a smaller scale brought together in one body. Faces have no edge
/// numbers by now, so corners in exactly one place are one. Returns, for the outer shell and then
/// each cavity, the short edge that keeps it from being part of a solid, if one is left, and
/// whether any corner was merged.
pub(crate) fn rescaled(body: &mut Body) -> (Vec<Option<(OpenReason, Point)>>, bool) {
    // Nearly every body has no short side, and then needs nothing built.
    let bits = |point: Point| point.map(f64::to_bits);
    let short_side = body
        .all_faces()
        .flat_map(|face| std::iter::once(&face.outer).chain(&face.holes))
        .any(|around| {
            let next = around.iter().cycle().skip(1);
            let mut sides = around.iter().zip(next);
            sides.any(|(&a, &b)| length(minus(a, b)) < SHORT && bits(a) != bits(b))
        });
    if !short_side {
        return (vec![None; 1 + body.cavities.len()], false);
    }
    let mut index: HashMap<[u64; 3], usize> = HashMap::new();
    let mut points: Vec<Point> = Vec::new();
    let mut loops: Vec<Vec<usize>> = Vec::new();
    for face in body.all_faces() {
        for around in std::iter::once(&face.outer).chain(&face.holes) {
            let corners = around.iter().map(|&point| {
                *index.entry(point.map(f64::to_bits)).or_insert_with(|| {
                    points.push(point);
                    points.len() - 1
                })
            });
            loops.push(corners.collect());
        }
    }
    let (stands, _) = collapse(&points, &loops, SHORT);
    let merged = stands.iter().enumerate().any(|(a, &b)| a != b);
    if merged {
        let now = |corner: usize| stands.get(corner).copied().unwrap_or(corner);
        let corner = |point: &Point| index.get(&point.map(f64::to_bits)).copied();
        let merge = |around: &mut Vec<Point>| {
            let old: Vec<usize> = around.iter().filter_map(corner).collect();
            let next = old.iter().cycle().skip(1);
            let kept = old.iter().zip(next);
            let kept = kept.filter(|&(&a, &b)| a == b || now(a) != now(b));
            *around = kept
                .filter_map(|(&a, _)| points.get(now(a)).copied())
                .collect();
        };
        let cavities = body
            .cavities
            .iter_mut()
            .flat_map(|cavity| &mut cavity.faces);
        for Face { outer, holes, .. } in body.faces.iter_mut().chain(cavities) {
            merge(outer);
            holes.iter_mut().for_each(merge);
        }
        let stays = |rims: &[Vec<Point>; 2]| {
            let mut rims = rims.iter().flatten();
            rims.all(|point| corner(point).is_some_and(|c| now(c) == c))
        };
        body.cylinders.retain(|cylinder| stays(&cylinder.rims));
        body.cones.retain(|cone| stays(&cone.rims));
        body.turned = turned::whole_sets(&body.turned, |turned| {
            let mut points = turned.points();
            let whole = points.all(|point| corner(point).is_some_and(|c| now(c) == c));
            whole.then(|| turned.clone())
        });
    }
    let short = |faces: &Vec<Face>| {
        let mut loops = faces
            .iter()
            .flat_map(|face| std::iter::once(&face.outer).chain(&face.holes));
        loops.find_map(|around| {
            let next = around.iter().cycle().skip(1);
            let mut sides = around.iter().zip(next);
            let side = sides.find(|&(&a, &b)| a != b && length(minus(a, b)) < SHORT);
            side.map(|(&a, &b)| (OpenReason::ShortEdge, halfway(a, b)))
        })
    };
    let cavities = body.cavities.iter().map(|cavity| &cavity.faces);
    let shells = std::iter::once(&body.faces).chain(cavities);
    (shells.map(short).collect(), merged)
}

/// How many faces are invalid, and how many could not be checked, each part counted once. A part
/// without a limit of its own in `limits` has [`SHORT`]. `sound` has the faces, by their place among
/// all of them, that were found valid at the same limit when they were made, each with what that
/// took. The same check would find the same, so they only spend it again.
pub(crate) fn count(
    parts: &[Part],
    limits: &[f64],
    sound: &[(usize, usize)],
    left: &Cell<usize>,
) -> (usize, usize) {
    let (mut invalid, mut unchecked) = (0, 0);
    let mut sound = sound.iter().peekable();
    let mut place = 0;
    for (index, part) in parts.iter().enumerate() {
        let limit = limits.get(index).copied().unwrap_or(SHORT);
        for face in part.bodies.iter().flat_map(Body::all_faces) {
            let known = sound.next_if(|&&(at, _)| at == place);
            place += 1;
            if known.is_some_and(|&(_, spent)| spend_again(left, spent)) {
                continue;
            }
            match judge(face, limit, left) {
                Check::Valid => {}
                Check::Invalid => invalid += 1,
                Check::Unchecked => unchecked += 1,
            }
        }
    }
    (invalid, unchecked)
}

/// What a face counts as. One that is wrong in [`MOST_PLACES`] or more counts as unchecked, as
/// joins of such faces are not looked into.
pub(crate) fn judge(face: &Face, limit: f64, left: &Cell<usize>) -> Check {
    let mut places = 0;
    let check = check_face(face, (limit, left), &mut |_| {
        places += 1;
        places >= MOST_PLACES
    });
    match check {
        _ if places >= MOST_PLACES => Check::Unchecked,
        _ if places > 0 => Check::Invalid,
        check => check,
    }
}

/// [`judge`], and whether the face is valid and has an area at this limit.
pub(crate) fn judge_area(face: &Face, limit: f64, left: &Cell<usize>) -> (Check, bool) {
    if told(face, (limit, left)) {
        return (Check::Valid, true);
    }
    let check = judge(face, limit, left);
    (check, check == Check::Valid && spans(face, limit))
}

/// Whether a small face is valid and has an area, and is told so at once. It spends what the full
/// check would. With less than that left, the full check has to say what happens.
fn told(face: &Face, (limit, left): (f64, &Cell<usize>)) -> bool {
    face.holes.is_empty()
        && small::sound(&face.outer, limit).is_some_and(|spent| spend_again(left, spent))
}

/// Whether a kernel can take the loops of a face. A face without area is not judged here.
pub(crate) fn check(face: &Face, limit: f64, left: &Cell<usize>) -> Check {
    check_face(face, (limit, left), &mut |_| true)
}

/// [`check`], asking `found` about each place where something is wrong. It says whether that one
/// counts.
fn check_face(
    face: &Face,
    bounds: (f64, &Cell<usize>),
    found: &mut dyn FnMut(Point) -> bool,
) -> Check {
    if told(face, bounds) {
        return Check::Valid;
    }
    if face.holes.is_empty() {
        return check_loops(&[&face.outer], 1, bounds, found).0;
    }
    let loops = std::iter::once(&face.outer).chain(&face.holes);
    let loops: Vec<&[Point]> = loops.map(Vec::as_slice).collect();
    check_loops(&loops, 1, bounds, found).0
}

/// Whether a face has an area at this limit. One without is not looked at further.
pub(crate) fn spans(face: &Face, limit: f64) -> bool {
    seen_along(&[&face.outer], limit).is_ok()
}

/// Takes `steps` from what is left, or says that there is not that much.
fn spend(left: &Cell<usize>, steps: usize) -> bool {
    let rest = left.get().checked_sub(steps);
    left.set(rest.unwrap_or(0));
    rest.is_some()
}

/// Takes `steps` from what is left when there is that much, for work whose outcome is known because
/// the same was done before. Otherwise takes nothing, and the work has to be done.
pub(crate) fn spend_again(left: &Cell<usize>, steps: usize) -> bool {
    let rest = left.get().checked_sub(steps);
    left.set(rest.unwrap_or(left.get()));
    rest.is_some()
}

/// Whether `joined` touches itself only where one of the faces it is made of already did, and then
/// what [`check`] says of it. It is taken to when there is too much to compare, or to keep track
/// of, and is then counted as invalid or unchecked later.
pub(crate) fn adds_no_touch<'a>(
    joined: &Face,
    sources: impl Iterator<Item = &'a Face>,
    limit: f64,
    left: &Cell<usize>,
) -> Option<Check> {
    let first = check(joined, limit, left);
    if first != Check::Invalid {
        return Some(first);
    }
    let mut known: Vec<Point> = Vec::new();
    for face in sources {
        check_face(face, (limit, left), &mut |place| {
            known.push(place);
            known.len() >= MOST_PLACES
        });
        if known.len() >= MOST_PLACES {
            return Some(first);
        }
    }
    let x = |&[x, ..]: &Point| x;
    known.sort_by(|a, b| x(a).total_cmp(&x(b)));
    let mut new = |place: Point| {
        let from = known.partition_point(|old| x(old) < x(&place) - limit);
        for &old in known.iter().skip(from) {
            if x(&old) > x(&place) + limit {
                break;
            }
            // Many places can share an x, so each one looked at counts.
            if !spend(left, 1) {
                return false;
            }
            if length(minus(old, place)) <= limit {
                return false;
            }
        }
        true
    };
    (check_face(joined, (limit, left), &mut new) != Check::Invalid).then_some(first)
}

/// One side of a loop, with its box as seen in the plane of the face.
struct Segment {
    a: Point,
    b: Point,
    flat: [[f64; 2]; 2],
    low: [f64; 2],
    high: [f64; 2],
    ring: usize,
    position: usize,
    of: usize,
}

/// Whether the loops, which lie in one plane, stay clear of themselves and of one another and span
/// an area. Which of them is inside which does not matter.
pub(crate) fn apart(loops: &[&[Point]], limit: f64, left: &Cell<usize>) -> Check {
    match seen_along(loops, limit) {
        Ok(_) => compare_loops(loops, (0, false), (limit, left), &mut |_| true).0,
        // Nothing that could touch, but no area either.
        Err(Check::Valid) => Check::Invalid,
        Err(check) => check,
    }
}

/// Checks that the loops stay clear of themselves and of one another. The first `outers` are outer
/// boundaries, which may meet one another at corners, and the rest are holes, each inside one of
/// them. Also returns, for each hole, the outer boundary it is in. `found` is asked about each place
/// where something is wrong, and the answer is invalid as soon as it says that one counts.
fn check_loops(
    loops: &[&[Point]],
    outers: usize,
    (limit, left): (f64, &Cell<usize>),
    found: &mut dyn FnMut(Point) -> bool,
) -> (Check, Vec<Option<usize>>) {
    compare_loops(loops, (outers, true), (limit, left), found)
}

/// [`check_loops`], or without `nesting` only whether the loops stay clear.
fn compare_loops(
    loops: &[&[Point]],
    (outers, nesting): (usize, bool),
    (limit, left): (f64, &Cell<usize>),
    found: &mut dyn FnMut(Point) -> bool,
) -> (Check, Vec<Option<usize>>) {
    // Only holes are within anything.
    let mut within = Vec::new();
    if loops.len() > 1 {
        within.resize(loops.len(), None);
    }
    // The corners count too, so that nothing is built once there is nothing left.
    let corners: usize = loops.iter().map(|around| around.len()).sum();
    if !spend(left, corners) {
        return (Check::Unchecked, within);
    }
    for around in loops {
        let next = around.iter().cycle().skip(1);
        for (&a, &b) in around.iter().zip(next) {
            if length(minus(a, b)) < limit && (found(a) || found(b)) {
                return (Check::Invalid, within);
            }
        }
    }
    let (base, mut axes) = match seen_along(loops, limit) {
        Ok(frame) => frame,
        Err(check) => return (check, within),
    };
    // Sweeping along the axis on which fewer sides overlap, as the long slots of a panel all do
    // on the other one.
    if corners > FEW_CORNERS {
        let [one, two] = axes.map(|axis| overlaps(loops, axis, limit));
        if two < one {
            axes.reverse();
        }
    }
    let flat = |p: Point| axes.map(|axis| dot(minus(p, base), axis));
    let segment = |(a, b): (Point, Point), ring: usize, position: usize, of: usize| {
        let ([ax, ay], [bx, by]) = (flat(a), flat(b));
        Segment {
            a,
            b,
            flat: [[ax, ay], [bx, by]],
            low: [ax.min(bx), ay.min(by)],
            high: [ax.max(bx), ay.max(by)],
            ring,
            position,
            of,
        }
    };
    // Most faces are triangles and quads, which need nothing set aside.
    let (mut three, mut four, mut many);
    let segments: &mut [Segment] = match *loops {
        [&[a, b, c]] => {
            three = [
                segment((a, b), 0, 0, 3),
                segment((b, c), 0, 1, 3),
                segment((c, a), 0, 2, 3),
            ];
            &mut three
        }
        [&[a, b, c, d]] => {
            four = [
                segment((a, b), 0, 0, 4),
                segment((b, c), 0, 1, 4),
                segment((c, d), 0, 2, 4),
                segment((d, a), 0, 3, 4),
            ];
            &mut four
        }
        _ => {
            many = Vec::with_capacity(corners);
            for (ring, around) in loops.iter().enumerate() {
                let next = around.iter().cycle().skip(1);
                for (position, (&a, &b)) in around.iter().zip(next).enumerate() {
                    many.push(segment((a, b), ring, position, around.len()));
                }
            }
            &mut many
        }
    };
    segments.sort_by(|a, b| {
        let ([a, _], [b, _]) = (a.low, b.low);
        a.total_cmp(&b)
    });
    // What this face alone may take.
    let own = Cell::new(corners.saturating_mul(512).clamp(LEAST_PAIRS, MOST_PAIRS));
    let take = |steps| spend(&own, steps) && spend(left, steps);
    let swept = match crowded(segments, limit) {
        Some(strips) => sweep_strips(segments, &strips, (outers, limit), (&own, left), found),
        None => sweep(segments, (outers, limit), (&own, left), found),
    };
    if swept != Check::Valid {
        return (swept, within);
    }
    if loops.len() < 2 || !nesting {
        return (Check::Valid, within);
    }

    // No two loops touch now, so one point tells whether a loop is inside another.
    let mut rings: Vec<Ring> = loops
        .iter()
        .map(|around| Ring::new(around.iter().map(|&p| flat(p)).collect()))
        .collect();
    let mut boxes: Vec<(usize, [f64; 2], [f64; 2])> = rings
        .iter()
        .enumerate()
        .map(|(ring, around)| {
            let start = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            let (low, high) = around.corners.iter().fold(start, |(low, high), &[x, y]| {
                let ([a, b], [c, d]) = (low, high);
                ([a.min(x), b.min(y)], [c.max(x), d.max(y)])
            });
            (ring, low, high)
        })
        .collect();
    boxes.sort_by(|a, b| {
        let ([a, _], [b, _]) = (a.1, b.1);
        a.total_cmp(&b)
    });
    for (at, &one) in boxes.iter().enumerate() {
        for &two in boxes.iter().skip(at + 1) {
            let ([from, _], [right, _]) = (two.1, one.2);
            if from > right {
                break;
            }
            if !take(1) {
                return (Check::Unchecked, within);
            }
            for ((inner, low, high), (outer, from, to)) in [(one, two), (two, one)] {
                let ([a, b], [c, d], [e, f], [g, h]) = (low, high, from, to);
                if a < e || b < f || c > g || d > h {
                    continue;
                }
                let first = rings.get(inner).map(Ring::first_middle);
                let (Some(first), Some(big)) = (first, rings.get_mut(outer)) else {
                    continue;
                };
                if !take(big.corners.len()) {
                    return (Check::Unchecked, within);
                }
                if first.is_some_and(|middle| big.holds(middle)) {
                    // Only a hole may be inside, only in an outer loop, and only in one.
                    let wrong = inner < outers || outer >= outers;
                    let Some(slot) = within.get_mut(inner) else {
                        continue;
                    };
                    if (wrong || slot.replace(outer).is_some())
                        && probe(loops, inner).is_some_and(&mut *found)
                    {
                        return (Check::Invalid, within);
                    }
                }
            }
        }
    }
    for (hole, around) in within.iter().enumerate().skip(outers) {
        if around.is_none() && probe(loops, hole).is_some_and(&mut *found) {
            return (Check::Invalid, within);
        }
    }
    (Check::Valid, within)
}

/// The middle of the first side of a loop.
fn probe(loops: &[&[Point]], ring: usize) -> Option<Point> {
    let &[a, b, ..] = *loops.get(ring)? else {
        return None;
    };
    Some(halfway(a, b))
}

/// Where to see the loops from and the two axes to see them along, the first along the longest
/// side, or what to answer when they span no plane.
fn seen_along(loops: &[&[Point]], limit: f64) -> Result<(Point, [Point; 2]), Check> {
    let points = || loops.iter().flat_map(|around| around.iter().copied());
    let base = points().next().ok_or(Check::Valid)?;
    let along = longest(points().map(|p| minus(p, base)));
    let (reach, along) = along.ok_or(Check::Valid)?;
    let normal = longest(points().map(|p| cross(along, minus(p, base))));
    let (area, normal) = normal.ok_or(Check::Valid)?;
    if !area.is_finite() {
        return Err(Check::Unchecked);
    }
    if area <= limit * reach {
        return Err(Check::Valid);
    }
    let unit = |v: Point, size: f64| v.map(|value| value / size);
    let normal = unit(normal, area);
    let sides = loops.iter().flat_map(|around| {
        let next = around.iter().cycle().skip(1);
        around.iter().zip(next).map(|(&a, &b)| minus(b, a))
    });
    let (long, side) = longest(sides).unwrap_or((reach, along));
    let off = dot(side, normal);
    let level = minus(side, normal.map(|value| value * off));
    let size = length(level);
    let first = if size > long / 2.0 {
        unit(level, size)
    } else {
        unit(along, reach)
    };
    Ok((base, [first, cross(normal, first)]))
}

/// The longest of these with its length, the last one when several are.
fn longest(all: impl Iterator<Item = Point>) -> Option<(f64, Point)> {
    all.map(|v| (length(v), v))
        .max_by(|(a, _), (b, _)| a.total_cmp(b))
}

/// How many pairs of sides overlap, as seen along `axis`.
fn overlaps(loops: &[&[Point]], axis: Point, limit: f64) -> usize {
    let spans: Vec<(f64, f64)> = loops
        .iter()
        .flat_map(|around| {
            let next = around.iter().cycle().skip(1);
            around.iter().zip(next).map(|(&a, &b)| {
                let (a, b) = (dot(a, axis), dot(b, axis));
                (a.min(b), a.max(b))
            })
        })
        .collect();
    let mut lows: Vec<f64> = spans.iter().map(|&(low, _)| low).collect();
    lows.sort_by(f64::total_cmp);
    let after = spans.iter().map(|&(low, high)| {
        let from = lows.partition_point(|&other| other < low);
        let to = lows.partition_point(|&other| other <= high + limit);
        to.saturating_sub(from)
    });
    after.fold(0, usize::saturating_add)
}

/// Whether two sides meet where they shouldn't, in a place that `found` says counts.
fn touches(
    one: &Segment,
    two: &Segment,
    outers: usize,
    limit: f64,
    found: &mut dyn FnMut(Point) -> bool,
) -> bool {
    let mut near = |p: Point, side: &Segment| {
        let along = minus(side.b, side.a);
        let from = minus(p, side.a);
        let square = dot(along, along);
        let t = if square > 0.0 {
            (dot(from, along) / square).clamp(0.0, 1.0)
        } else {
            0.0
        };
        length(minus(from, along.map(|value| value * t))) < limit && found(p)
    };
    if one.ring == two.ring {
        // Neighbors share a corner, and must not fold back over each other.
        if (one.position + 1) % one.of == two.position {
            return near(two.b, one) || near(one.a, two);
        }
        if (two.position + 1) % two.of == one.position {
            return near(one.b, two) || near(two.a, one);
        }
    } else if one.ring < outers && two.ring < outers {
        for (shared, end) in [(one.a, one.b), (one.b, one.a)] {
            for (same, other) in [(two.a, two.b), (two.b, two.a)] {
                if shared == same {
                    return near(other, one) || near(end, two);
                }
            }
        }
    }
    if near(one.a, two) || near(one.b, two) || near(two.a, one) || near(two.b, one) {
        return true;
    }
    let side = |[ax, ay]: [f64; 2], [bx, by]: [f64; 2], [x, y]: [f64; 2]| {
        (bx - ax) * (y - ay) - (by - ay) * (x - ax)
    };
    let ([a, b], [c, d]) = (one.flat, two.flat);
    let (from, to) = (side(c, d, a), side(c, d, b));
    if side(a, b, c) * side(a, b, d) >= 0.0 || from * to >= 0.0 {
        return false;
    }
    let along = minus(one.b, one.a).map(|value| value * (from / (from - to)));
    let [x, y, z] = one.a;
    let [u, v, w] = along;
    found([x + u, y + v, z + w])
}

/// Compares the sides, sorted by where they start, each with those after it that start before it
/// ends. Each comparison is taken from both `own` and `left`. Invalid as soon as two sides meet in
/// a place that `found` says counts, and unchecked when there is too little left.
fn sweep(
    segments: &[Segment],
    (outers, limit): (usize, f64),
    (own, left): (&Cell<usize>, &Cell<usize>),
    found: &mut dyn FnMut(Point) -> bool,
) -> Check {
    for (at, one) in segments.iter().enumerate() {
        let [right, top] = one.high;
        let [_, bottom] = one.low;
        for two in segments.iter().skip(at + 1) {
            let [from, low] = two.low;
            let [_, high] = two.high;
            if from > right + limit {
                break;
            }
            if !(spend(own, 1) && spend(left, 1)) {
                return Check::Unchecked;
            }
            let level = low <= top + limit && high >= bottom - limit;
            if level && touches(one, two, outers, limit, found) {
                return Check::Invalid;
            }
        }
    }
    Check::Valid
}

/// Where the sides after one stop starting before it ends, as a place in `segments`.
fn end_of_run(segments: &[Segment], at: usize, limit: f64) -> usize {
    let Some([right, _]) = segments.get(at).map(|one| one.high) else {
        return at + 1;
    };
    let after = segments.get(at + 1..).unwrap_or_default();
    let before = |two: &Segment| {
        let [from, _] = two.low;
        from <= right + limit
    };
    at + 1 + after.partition_point(before)
}

/// The sides by where they lie across the sweep, when it has so many to compare that it is worth
/// it to find those that are level with one another.
fn crowded(segments: &[Segment], limit: f64) -> Option<Strips> {
    if segments.len() <= FEW_CORNERS {
        return None;
    }
    let mut ends = segments
        .iter()
        .flat_map(|side| side.low.iter().chain(&side.high));
    if !ends.all(|end| end.is_finite()) {
        return None;
    }
    let many = segments.len().saturating_mul(MANY_PAIRS);
    let mut pairs = 0_usize;
    let enough = (0..segments.len()).any(|at| {
        pairs = pairs.saturating_add(end_of_run(segments, at, limit) - (at + 1));
        pairs >= many
    });
    if !enough {
        return None;
    }
    let across = segments.iter().map(|side| {
        let ([_, low], [_, high]) = (side.low, side.high);
        (low, high)
    });
    Strips::new(across.collect())
}

/// [`sweep`] with the same answer, the same calls of `found` in the same order, and the same
/// comparisons taken, looking only at the sides that are level with one another.
fn sweep_strips(
    segments: &[Segment],
    strips: &Strips,
    (outers, limit): (usize, f64),
    (own, left): (&Cell<usize>, &Cell<usize>),
    found: &mut dyn FnMut(Point) -> bool,
) -> Check {
    // As many times one step as there are, or until one of the two runs out.
    let take = |steps: usize| {
        let paid = steps.min(own.get()).min(left.get());
        own.set(own.get() - paid);
        left.set(left.get() - paid);
        paid == steps
    };
    let mut level = Vec::new();
    for (at, one) in segments.iter().enumerate() {
        let run = at + 1..end_of_run(segments, at, limit);
        let ([_, bottom], [_, top]) = (one.low, one.high);
        let (bottom, top) = (bottom - limit, top + limit);
        if !strips.overlapping((bottom, top), run.clone(), &mut level) {
            level.clear();
            let all = segments.iter().enumerate();
            let all = all.take(run.end).skip(run.start);
            level.extend(all.filter_map(|(place, two)| {
                let ([_, low], [_, high]) = (two.low, two.high);
                (low <= top && high >= bottom).then_some(place)
            }));
        }
        let mut taken = run.start;
        for &place in &level {
            // `found` may take from what is left too, so all up to here is taken first.
            if !take(place + 1 - taken) {
                return Check::Unchecked;
            }
            taken = place + 1;
            let two = segments.get(place);
            if two.is_some_and(|two| touches(one, two, outers, limit, found)) {
                return Check::Invalid;
            }
        }
        if !take(run.end - taken) {
            return Check::Unchecked;
        }
    }
    Check::Valid
}

/// The corners of a loop as seen in the plane of the face, for asking what is inside it.
struct Ring {
    corners: Vec<[f64; 2]>,
    asked: usize,
    strips: Option<Strips>,
}

impl Ring {
    fn new(corners: Vec<[f64; 2]>) -> Ring {
        Ring {
            corners,
            asked: 0,
            strips: None,
        }
    }

    /// The middle of the first side.
    fn first_middle(&self) -> Option<[f64; 2]> {
        let &[[a, b], [c, d], ..] = self.corners.as_slice() else {
            return None;
        };
        Some([a / 2.0 + c / 2.0, b / 2.0 + d / 2.0])
    }

    /// Whether a point is inside. A large loop that is asked often has its sides put in strips by
    /// their height, as only those at the height of the point count.
    fn holds(&mut self, at: [f64; 2]) -> bool {
        self.asked += 1;
        if self.asked == FEW_TIMES && self.corners.len() > FEW_CORNERS {
            let next = self.corners.iter().cycle().skip(1);
            let sides = self.corners.iter().zip(next);
            let heights = sides.map(|(&[_, a], &[_, b])| (a.min(b), a.max(b)));
            self.strips = Strips::new(heights.collect());
        }
        let Some(strips) = &self.strips else {
            return inside(at, &self.corners);
        };
        let [_, y] = at;
        let side = |&place: &usize| {
            let to = self.corners.get(place + 1).or(self.corners.first());
            Some((*self.corners.get(place)?, *to?))
        };
        let sides = strips.around(y).iter().filter_map(side);
        sides.filter(|&(a, b)| passes(at, a, b)).count() % 2 == 1
    }
}

pub(crate) fn inside(at: [f64; 2], around: &[[f64; 2]]) -> bool {
    let next = around.iter().cycle().skip(1);
    let crossed = around.iter().zip(next);
    crossed.filter(|&(&a, &b)| passes(at, a, b)).count() % 2 == 1
}

/// Whether the level line from a point to the right crosses a side.
fn passes([x, y]: [f64; 2], [ax, ay]: [f64; 2], [bx, by]: [f64; 2]) -> bool {
    (ay > y) != (by > y) && x < ax + (y - ay) * (bx - ax) / (by - ay)
}

/// For an outline without holes, whether the full check finds it valid, whether it has an area, and
/// what the check takes.
#[cfg(test)]
pub(crate) fn full_check(outer: &[Point], limit: f64) -> (bool, bool, usize) {
    let left = Cell::new(MOST_COMPARED);
    let (check, _) = check_loops(&[outer], 1, (limit, &left), &mut |_| true);
    let area = seen_along(&[outer], limit).is_ok();
    (check == Check::Valid, area, MOST_COMPARED - left.get())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::map::tests::{box_faces, corners, mapped, shape};
    use crate::map::MM_PER_INCH;
    use crate::{Document, Limits, Options};

    /// Far less than [`SHORT`], in inches.
    const TINY: f64 = 1e-6;

    fn read(points: &[Point], faces: &[Vec<Vec<usize>>]) -> (Vec<Body>, usize) {
        let bodies = mapped(&shape(points, faces));
        let part = Part {
            bodies,
            ..Part::default()
        };
        let left = Cell::new(MOST_COMPARED);
        let (invalid, unchecked) = count(std::slice::from_ref(&part), &[], &[], &left);
        assert_eq!(unchecked, 0);
        (part.bodies, invalid)
    }

    fn mm(points: &[Point], around: &[usize]) -> Vec<Point> {
        let corner = |&i: &usize| points[i].map(|value| value * MM_PER_INCH);
        around.iter().map(corner).collect()
    }

    /// A unit box whose far top corner is two corners, `apart` from each other.
    fn doubled(apart: f64) -> (Vec<Point>, Vec<Vec<Vec<usize>>>) {
        let mut points = corners([0.0; 3], [1.0; 3]);
        points.push([1.0 - apart, 1.0, 1.0]);
        let mut faces = box_faces(0);
        faces[1] = vec![vec![4, 5, 7, 8, 6]];
        faces[3] = vec![vec![2, 6, 8, 7, 3]];
        (points, faces)
    }

    /// The same, with a sliver between the two corners, so that they can't be merged.
    fn slivered(apart: f64) -> (Vec<Point>, Vec<Vec<Vec<usize>>>) {
        let (points, mut faces) = doubled(apart);
        faces[3] = vec![vec![2, 6, 8, 3]];
        faces.push(vec![vec![3, 8, 7]]);
        (points, faces)
    }

    #[test]
    fn a_short_edge_that_every_face_can_drop_is_merged() {
        let (points, faces) = doubled(TINY);
        let (bodies, invalid) = read(&points, &faces);
        assert_eq!((bodies.len(), bodies[0].closed, invalid), (1, true, 0));
        let faces = &bodies[0].faces;
        assert_eq!(faces.len(), 6);
        assert!(faces.iter().all(|face| face.outer.len() == 4));
        assert_eq!(faces[1].outer, mm(&points, &[4, 5, 7, 6]));
        assert_eq!(faces[3].outer, mm(&points, &[2, 6, 7, 3]));
    }

    #[test]
    fn a_short_edge_of_a_sliver_leaves_the_body_open() {
        let (points, faces) = slivered(TINY);
        let (bodies, invalid) = read(&points, &faces);
        assert_eq!((bodies.len(), invalid), (1, 2));
        assert!(!bodies[0].closed);
        assert_eq!(bodies[0].open.unwrap().reason, OpenReason::ShortEdge);
        // Joined with the face beside it all the same, as that adds no touch.
        assert_eq!(bodies[0].faces.len(), 6);
        assert_eq!(bodies[0].faces[3].outer, mm(&points, &[2, 6, 8, 7, 3]));
    }

    #[test]
    fn a_cavity_with_such_an_edge_leaves_its_body_without_a_solid() {
        let mut points = corners([-5.0; 3], [5.0; 3]);
        let mut faces = box_faces(0);
        let (inner, mut own) = slivered(TINY);
        for around in own.iter_mut().map(|face| &mut face[0]) {
            around.reverse();
            around.iter_mut().for_each(|corner| *corner += 8);
        }
        points.extend(inner);
        faces.extend(own);
        let (bodies, _) = read(&points, &faces);
        assert_eq!(bodies.len(), 2);
        for body in &bodies {
            assert!(!body.closed && body.cavities.is_empty());
            assert_eq!(body.open.unwrap().reason, OpenReason::ShortEdge);
        }
        assert_eq!([0, 1].map(|i| bodies[i].faces.len()), [6, 6]);
    }

    /// A hollow box of 10 inches, from the box of [`doubled`] or [`slivered`], with its corner 0
    /// raised by `mm`.
    fn hollow(points: Vec<Point>, mut faces: Vec<Vec<Vec<usize>>>, mm: f64) -> Document {
        let mut points: Vec<Point> = points.iter().map(|p| p.map(|v| v * 10.0 - 5.0)).collect();
        points[0][2] += mm / MM_PER_INCH;
        faces.extend(box_faces(points.len()).into_iter().map(|mut face| {
            face[0].reverse();
            face
        }));
        points.extend(corners([-1.0; 3], [1.0; 3]));
        let mut model = openskp::SkpModel::default();
        *model.root_mut() = shape(&points, &faces);
        crate::map::document(&model, &Limits::default(), &Options::default()).unwrap()
    }

    #[test]
    fn a_hollow_body_with_a_bent_face_and_a_short_edge_lets_its_cavity_go() {
        let (points, faces) = slivered(TINY / 10.0);
        let doc = hollow(points, faces, 1.0);
        let bodies = &doc.parts[0].bodies;
        assert_eq!(bodies.len(), 2);
        assert_eq!(bodies[0].open.unwrap().reason, OpenReason::BentFace);
        assert!(bodies[1].closed && bodies[1].open.is_none());
        assert_eq!([0, 1].map(|i| bodies[i].faces.len()), [6, 6]);
        assert!(bodies.iter().all(|body| body.cavities.is_empty()));
        assert_eq!(
            (doc.thin_faces, doc.bent_faces, doc.invalid_faces),
            (0, 1, 2)
        );
    }

    #[test]
    fn a_hollow_body_stays_one_when_both_faults_can_be_mended() {
        let (points, faces) = doubled(TINY / 10.0);
        let doc = hollow(points, faces, 0.2);
        let bodies = &doc.parts[0].bodies;
        assert_eq!((bodies.len(), bodies[0].closed), (1, true));
        assert_eq!(bodies[0].faces.len(), 7);
        assert_eq!(bodies[0].cavities[0].faces.len(), 6);
        assert_eq!((doc.bent_faces, doc.invalid_faces), (1, 0));
    }

    fn flat(points: &[[f64; 2]]) -> Vec<Point> {
        points.iter().map(|&[x, y]| [x, y, 0.0]).collect()
    }

    #[test]
    fn a_face_pinched_at_a_corner_becomes_two() {
        let points = flat(&[
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 4.0],
            [8.0, 4.0],
            [8.0, 8.0],
            [4.0, 8.0],
            [0.0, 4.0],
            [5.0, 5.0],
            [6.0, 5.0],
            [6.0, 6.0],
        ]);
        let outer = vec![0, 1, 2, 3, 4, 5, 2, 6];
        let (bodies, invalid) = read(&points, &[vec![outer, vec![7, 8, 9]]]);
        assert_eq!((bodies.len(), invalid), (2, 0));
        let face = |i: usize| &bodies[i].faces[0];
        assert_eq!(face(0).outer, mm(&points, &[0, 1, 2, 6]));
        assert_eq!(face(1).outer, mm(&points, &[2, 3, 4, 5]));
        assert_eq!([face(0).holes.len(), face(1).holes.len()], [0, 1]);
    }

    #[test]
    fn a_hole_that_touches_the_outer_loop_is_counted_and_kept() {
        let points = flat(&[
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 4.0],
            [0.0, 4.0],
            [2.0, 1.0],
            [1.0, 2.0],
        ]);
        // As a loop of its own, and as a part of the outer loop.
        for loops in [
            vec![vec![0, 1, 2, 3], vec![0, 5, 4]],
            vec![vec![0, 1, 2, 3, 0, 5, 4]],
        ] {
            let (bodies, invalid) = read(&points, std::slice::from_ref(&loops));
            assert_eq!((bodies.len(), invalid), (1, 1));
            assert_eq!(bodies[0].faces[0].outer, mm(&points, &loops[0]));
        }
    }

    fn checked(loops: &[&[[f64; 2]]]) -> Check {
        let face = Face {
            outer: flat(loops[0]),
            holes: loops[1..].iter().map(|hole| flat(hole)).collect(),
            ..Face::default()
        };
        check(&face, SHORT, &Cell::new(MOST_COMPARED))
    }

    #[test]
    fn loops_that_cross_touch_or_stray_are_invalid() {
        let square: &[[f64; 2]] = &[[0.0, 0.0], [9.0, 0.0], [9.0, 9.0], [0.0, 9.0]];
        let hole: &[[f64; 2]] = &[[1.0, 1.0], [1.0, 3.0], [3.0, 3.0], [3.0, 1.0]];
        let beside: &[[f64; 2]] = &[[5.0, 5.0], [5.0, 7.0], [7.0, 7.0]];
        assert_eq!(checked(&[square]), Check::Valid);
        assert_eq!(checked(&[square, hole, beside]), Check::Valid);
        let crossing: &[[f64; 2]] = &[[0.0, 0.0], [2.0, 2.0], [2.0, 0.0], [0.0, 1.0]];
        let spike: &[[f64; 2]] = &[[0.0, 0.0], [2.0, 0.0], [1.0, 0.0], [1.0, 1.0]];
        let twice: &[[f64; 2]] = &[[0.0, 0.0], [0.0, 0.0], [1.0, 0.0], [1.0, 1.0]];
        for around in [crossing, spike, twice] {
            assert_eq!(checked(&[around]), Check::Invalid, "{around:?}");
        }
        let outside: &[[f64; 2]] = &[[11.0, 1.0], [11.0, 3.0], [13.0, 3.0]];
        let on_a_side: &[[f64; 2]] = &[[4.0, 0.0], [3.0, 2.0], [5.0, 2.0]];
        let nested: &[[f64; 2]] = &[[1.5, 1.5], [1.5, 2.0], [2.0, 2.0]];
        let over: &[[f64; 2]] = &[[2.0, 2.0], [2.0, 4.0], [4.0, 4.0]];
        assert_eq!(checked(&[square, outside]), Check::Invalid);
        assert_eq!(checked(&[square, on_a_side]), Check::Invalid);
        assert_eq!(checked(&[square, hole, nested]), Check::Invalid);
        assert_eq!(checked(&[square, hole, over]), Check::Invalid);
    }

    /// A square with `count` corners each doubled, far nearer than the limit.
    fn stuttering(count: usize) -> Face {
        let outer = (0..count).flat_map(|i| {
            let x = i as f64;
            [[x, 0.0, 0.0], [x + 1e-6, 0.0, 0.0]]
        });
        let far = count as f64;
        let outer = outer.chain([[far, 9.0, 0.0], [0.0, 9.0, 0.0]]).collect();
        Face {
            outer,
            ..Face::default()
        }
    }

    #[test]
    fn a_join_of_faces_with_very_many_touches_is_made() {
        let old = stuttering(2000);
        // A touch that the source did not have.
        let mut joined = old.clone();
        joined.outer.push([0.0, 9.0, 0.0]);
        let left = Cell::new(MOST_COMPARED);
        let made = |old: &Face, joined: &Face, left: &Cell<usize>| {
            adds_no_touch(joined, std::iter::once(old), SHORT, left)
        };
        assert_eq!(made(&old, &joined, &left), Some(Check::Invalid));
        assert_eq!(judge(&joined, SHORT, &left), Check::Unchecked);
        // With one touch in the source, the new one is seen.
        let few = stuttering(1);
        let mut joined = few.clone();
        joined.outer.push([0.0, 9.0, 0.0]);
        assert_eq!(made(&few, &joined, &left), None);
        // With nothing left to compare, the join is made.
        let none = Cell::new(0);
        assert_eq!(made(&few, &joined, &none), Some(Check::Unchecked));
        assert_eq!(judge(&joined, SHORT, &none), Check::Unchecked);
    }

    /// Three to six corners on a coarse grid, so that many lie on one another's sides, some a
    /// little off: nearer than the limit, about at it, or out of the plane.
    fn random_face(state: &mut u64) -> Face {
        let mut next = |choices: u64| {
            *state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (*state >> 33) % choices
        };
        let outer = (0..3 + next(4))
            .map(|_| {
                let mut point = [next(4) as f64, next(4) as f64, 0.0];
                let axis = next(3) as usize;
                point[axis] += [0.0, 0.0, 0.0, 3e-5, 3e-4, 0.01, 0.5][next(7) as usize];
                point
            })
            .collect();
        Face {
            outer,
            ..Face::default()
        }
    }

    /// [`check`] the long way: every side against every other.
    fn every_pair(face: &Face, limit: f64) -> Check {
        let outer = &face.outer;
        let next = outer.iter().cycle().skip(1);
        let sides: Vec<(Point, Point)> = outer.iter().copied().zip(next.copied()).collect();
        if sides.iter().any(|&(a, b)| length(minus(a, b)) < limit) {
            return Check::Invalid;
        }
        let Ok((base, axes)) = seen_along(&[outer], limit) else {
            return Check::Valid;
        };
        let flat = |p: Point| axes.map(|axis| dot(minus(p, base), axis));
        let segments: Vec<Segment> = sides
            .iter()
            .enumerate()
            .map(|(position, &(a, b))| {
                let ([ax, ay], [bx, by]) = (flat(a), flat(b));
                Segment {
                    a,
                    b,
                    flat: [[ax, ay], [bx, by]],
                    low: [ax.min(bx), ay.min(by)],
                    high: [ax.max(bx), ay.max(by)],
                    ring: 0,
                    position,
                    of: sides.len(),
                }
            })
            .collect();
        let touching = segments.iter().enumerate().any(|(at, one)| {
            let mut after = segments.iter().skip(at + 1);
            after.any(|two| touches(one, two, 1, limit, &mut |_| true))
        });
        if touching {
            Check::Invalid
        } else {
            Check::Valid
        }
    }

    #[test]
    fn small_faces_get_the_same_answer_the_long_way() {
        let mut state = 1;
        let mut answers = [0; 2];
        for _ in 0..20_000 {
            let face = random_face(&mut state);
            let left = Cell::new(MOST_COMPARED);
            let check = judge(&face, SHORT, &left);
            assert_eq!(check, every_pair(&face, SHORT), "{:?}", face.outer);
            answers[usize::from(check == Check::Valid)] += 1;
            // What a scaled copy is not asked again about.
            // Powers of two, which scale without rounding.
            for scale in [0.25, 4.0] {
                if judge(&face, SHORT / scale, &left) != Check::Valid
                    || !spans(&face, SHORT / scale)
                {
                    continue;
                }
                for larger in [scale, scale * 8.0] {
                    let outer = face.outer.iter().map(|p| p.map(|v| v * larger)).collect();
                    let copy = Face {
                        outer,
                        ..face.clone()
                    };
                    assert_eq!(judge(&copy, SHORT, &left), Check::Valid, "{:?}", face.outer);
                }
            }
        }
        assert!(answers.iter().all(|&count| count > 1000), "{answers:?}");
    }

    fn below(state: &mut u64, choices: usize) -> usize {
        *state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*state >> 33) as usize % choices
    }

    /// The sides of some small loops on a coarse grid in a field of some size, in the order they
    /// are swept, so that some touch or cross, and in a large field few.
    fn random_sides(state: &mut u64) -> Vec<Segment> {
        let (wide, high) = (4 + below(state, 200), 4 + below(state, 200));
        let mut sides = Vec::new();
        for ring in 0..2 + below(state, 60) {
            let (x, y) = (below(state, wide) as f64, below(state, high) as f64);
            let reach = [2, 3, 3, 3, wide][below(state, 5)];
            let corners: Vec<[f64; 2]> = (0..3 + below(state, 5))
                .map(|_| {
                    let off = [0.0, 0.25, 0.5, 3e-5][below(state, 4)];
                    let (a, b) = (below(state, reach) as f64, below(state, 3) as f64);
                    [x + a + off, y + b]
                })
                .collect();
            let next = corners.iter().cycle().skip(1);
            for (position, (&a, &b)) in corners.iter().zip(next).enumerate() {
                sides.push(Segment {
                    a: [a[0], a[1], 0.0],
                    b: [b[0], b[1], 0.0],
                    flat: [a, b],
                    low: [a[0].min(b[0]), a[1].min(b[1])],
                    high: [a[0].max(b[0]), a[1].max(b[1])],
                    ring,
                    position,
                    of: corners.len(),
                });
            }
        }
        sides.sort_by(|a, b| a.low[0].total_cmp(&b.low[0]));
        sides
    }

    #[test]
    fn sides_in_strips_are_compared_as_those_in_a_plain_sweep() {
        let mut state = 11;
        // By answer: valid, invalid, and unchecked.
        let mut answers = [0; 3];
        for _ in 0..4000 {
            let sides = random_sides(&mut state);
            let spans = sides.iter().map(|side| (side.low[1], side.high[1]));
            let Some(strips) = Strips::new(spans.collect()) else {
                continue;
            };
            let outers = below(&mut state, 3);
            let most = [usize::MAX, 10_000, 1000, 100][below(&mut state, 4)];
            let limits = (1 + below(&mut state, most), 1 + below(&mut state, most));
            // Which place counts, if any, and what each one takes itself, as in `adds_no_touch`.
            let counts = [usize::MAX, 1, 5, 50][below(&mut state, 4)];
            let extra = below(&mut state, 3);
            let run = |in_strips: bool| {
                let (own, left) = (Cell::new(limits.0), Cell::new(limits.1));
                let mut places: Vec<Point> = Vec::new();
                let mut found = |place: Point| {
                    places.push(place);
                    spend(&left, extra) && places.len() >= counts
                };
                let (bounds, lefts) = ((outers, SHORT), (&own, &left));
                let check = if in_strips {
                    sweep_strips(&sides, &strips, bounds, lefts, &mut found)
                } else {
                    sweep(&sides, bounds, lefts, &mut found)
                };
                (check, places, left.get())
            };
            let plain = run(false);
            assert_eq!(run(true), plain);
            answers[match plain.0 {
                Check::Valid => 0,
                Check::Invalid => 1,
                Check::Unchecked => 2,
            }] += 1;
        }
        assert!(answers.iter().all(|&count| count > 100), "{answers:?}");
    }

    #[test]
    fn a_loop_in_strips_holds_the_same_points() {
        let mut state = 13;
        let (mut within, mut in_strips) = ([0; 2], 0);
        for _ in 0..300 {
            // Around a middle, so that there is an inside, with many corners at one height.
            let count = 40 + below(&mut state, 200);
            let corners: Vec<[f64; 2]> = (0..count)
                .map(|i| {
                    let angle = i as f64 * std::f64::consts::TAU / count as f64;
                    let radius = 10.0 + below(&mut state, 30) as f64;
                    [radius * angle.cos(), (radius * angle.sin()).round()]
                })
                .collect();
            let mut ring = Ring::new(corners.clone());
            for _ in 0..50 {
                let at = [0, 1].map(|_| below(&mut state, 180) as f64 / 2.0 - 45.0);
                let wanted = inside(at, &corners);
                assert_eq!(ring.holds(at), wanted, "{at:?}");
                within[usize::from(wanted)] += 1;
            }
            in_strips += usize::from(ring.strips.is_some());
        }
        assert!(within.iter().all(|&count| count > 1000), "{within:?}");
        assert!(in_strips > 200, "{in_strips}");
    }

    /// A plate with a field of round holes, one of them moved.
    fn drilled(across: usize, moved: f64) -> Face {
        let far = across as f64 * 10.0;
        let hole = |i: usize| {
            let (x, y) = ((i % across) as f64, (i / across) as f64);
            let x = x * 10.0 + 5.0 + if i == across + 1 { moved } else { 0.0 };
            let around = (0..24).rev().map(move |k| {
                let (sin, cos) = (f64::from(k) * std::f64::consts::TAU / 24.0).sin_cos();
                [x + 3.0 * cos, y * 10.0 + 5.0 + 3.0 * sin, 0.0]
            });
            around.collect::<Vec<Point>>()
        };
        Face {
            outer: flat(&[[0.0, 0.0], [far, 0.0], [far, far], [0.0, far]]),
            holes: (0..across * across).map(hole).collect(),
            color: None,
            material: None,
        }
    }

    #[test]
    fn a_plate_with_many_holes_is_checked_in_strips() {
        for (moved, wanted) in [(0.0, Check::Valid), (5.0, Check::Invalid)] {
            let left = Cell::new(MOST_COMPARED);
            assert_eq!(check(&drilled(20, moved), SHORT, &left), wanted);
            // Every pair the plain sweep looks at still counts.
            assert!(MOST_COMPARED - left.get() > 100_000 || moved > 0.0);
        }
    }

    #[test]
    fn a_face_told_at_once_takes_no_less_when_little_is_left() {
        let outer = flat(&[[0.0, 0.0], [9.0, 0.0], [9.0, 9.0], [0.0, 9.0]]);
        let face = Face {
            outer,
            ..Face::default()
        };
        for most in 0..12 {
            let (short, full) = (Cell::new(most), Cell::new(most));
            let check = check(&face, SHORT, &short);
            let bounds = (SHORT, &full);
            let (wanted, _) = check_loops(&[&face.outer], 1, bounds, &mut |_| true);
            assert_eq!((check, short.get()), (wanted, full.get()), "{most}");
        }
    }

    #[test]
    fn a_face_with_very_many_corners_is_checked() {
        let around: Vec<[f64; 2]> = (0..100_000)
            .map(|i| {
                let (sin, cos) = (f64::from(i) * std::f64::consts::TAU / 100_000.0).sin_cos();
                [cos * 1000.0, sin * 1000.0]
            })
            .collect();
        assert_eq!(checked(&[&around]), Check::Valid);
    }

    #[test]
    fn a_panel_with_many_long_slots_is_checked() {
        let outer = [
            [-10.0, -10.0],
            [1010.0, -10.0],
            [1010.0, 1010.0],
            [-10.0, 1010.0],
        ];
        for turned in [false, true] {
            let (sin, cos) = if turned {
                0.7_f64.sin_cos()
            } else {
                (0.0, 1.0)
            };
            let turn = |[x, y]: [f64; 2]| [x * cos - y * sin, x * sin + y * cos];
            let slot = |i: u32| {
                let y = f64::from(i) * 2.0;
                [[0.0, y], [0.0, y + 1.0], [1000.0, y + 1.0], [1000.0, y]].map(turn)
            };
            let outer = outer.map(turn);
            let slots: Vec<_> = (0..500).map(slot).collect();
            let mut loops: Vec<&[[f64; 2]]> = vec![&outer];
            loops.extend(slots.iter().map(|slot| slot.as_slice()));
            assert_eq!(checked(&loops), Check::Valid, "{turned}");
        }
    }

    /// A model with `boxed` as definition 2, placed at each of `scales` by way of another
    /// component.
    fn placed(mut boxed: openskp::Definition, scales: &[[f64; 2]]) -> Document {
        let mut model = openskp::SkpModel::default();
        let place = |of, s| openskp::Instance {
            ref_idx: Some(of),
            matrix: vec![
                1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, s,
            ],
            ..Default::default()
        };
        boxed.id = 2;
        model.definitions.insert(2, boxed);
        for (id, &[outer, inner]) in (10..).zip(scales) {
            let holder = openskp::Definition {
                id,
                instances: vec![place(2, inner)],
                ..Default::default()
            };
            model.definitions.insert(id, holder);
            model.root_mut().instances.push(place(id, outer));
        }
        crate::map::document(&model, &Limits::default(), &Options::default()).unwrap()
    }

    #[test]
    fn a_copy_at_its_own_size_is_checked_when_a_larger_one_lowered_the_limit() {
        // 0.00005 mm, which is kept for the copy at ten times the size.
        let apart = 5e-5 / MM_PER_INCH;
        let scales = [[1.0, 1.0], [10.0, 1.0]];
        let made = |(points, faces): (Vec<Point>, Vec<Vec<Vec<usize>>>)| shape(&points, &faces);
        // Hidden, the sliver is not joined into the face beside it. Otherwise it is, and then every
        // face can drop a corner.
        let mut hidden = made(slivered(apart));
        hidden
            .faces
            .get_mut(&6)
            .into_iter()
            .for_each(|f| f.hidden = true);
        for (boxed, closed, invalid) in [
            (made(doubled(apart)), true, 0),
            (made(slivered(apart)), true, 0),
            (hidden, false, 2),
        ] {
            let doc = placed(boxed, &scales);
            assert_eq!(doc.invalid_faces, 0);
            let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
            let boxes: Vec<_> = rigid
                .parts
                .iter()
                .filter(|p| !p.bodies.is_empty())
                .collect();
            assert_eq!(boxes.len(), 2);
            assert_eq!(boxes[0].bodies[0].closed, closed);
            assert!(boxes[1].bodies[0].closed);
            assert_eq!(rigid.invalid_faces, invalid);
        }
    }

    #[test]
    fn the_limit_is_for_the_size_a_part_is_placed_at() {
        // Under the limit as drawn.
        let placed = |scales| {
            let (points, faces) = doubled(9e-5 / MM_PER_INCH);
            placed(shape(&points, &faces), &[scales])
        };
        let corners = |doc: &Document| doc.parts[1].bodies[0].faces[1].outer.len();
        for scales in [[1.0, 1.0], [0.001, 1.0], [1000.0, 0.001]] {
            assert_eq!(corners(&placed(scales)), 4, "{scales:?}");
        }
        for scales in [[1000.0, 1.0], [1.0, 1000.0], [40.0, 25.0]] {
            let doc = placed(scales);
            assert_eq!(corners(&doc), 5, "{scales:?}");
            assert!(doc.parts[1].bodies[0].closed);
            assert_eq!(doc.invalid_faces, 0);
        }
    }

    /// A closed body with a tag, placed at a thousandth of its size.
    fn shrunk((points, faces): (Vec<Point>, Vec<Vec<Vec<usize>>>)) -> Document {
        let (mut bodies, invalid) = read(&points, &faces);
        assert_eq!((bodies.len(), bodies[0].closed, invalid), (1, true, 0));
        bodies[0].layer = Some("Legs".into());
        for cavity in &mut bodies[0].cavities {
            (cavity.layer, cavity.hidden) = (Some("Inner".into()), true);
        }
        let s = 0.001;
        let transform = [
            s, 0.0, 0.0, 0.0, //
            0.0, s, 0.0, 0.0, //
            0.0, 0.0, s, 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ];
        let doc = Document {
            parts: vec![Part {
                bodies,
                ..Part::default()
            }],
            instances: vec![crate::Instance {
                part: 0,
                parent: None,
                name: None,
                transform,
                layer: None,
                hidden: false,
                color: None,
                material: None,
                attributes: Vec::new(),
            }],
            ..Document::default()
        };
        doc.with_rigid_placements(&Limits::default()).unwrap()
    }

    #[test]
    fn corners_that_a_scale_brings_together_are_merged() {
        let rigid = shrunk(doubled(0.001));
        let body = &rigid.parts[rigid.instances[0].part].bodies[0];
        assert!(body.closed);
        assert!(body.faces.iter().all(|face| face.outer.len() == 4));
        assert_eq!(rigid.invalid_faces, 0);

        // A thin wedge: both faces on its short edge are triangles.
        let points = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 1.0, 0.001],
        ];
        let faces = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]];
        let rigid = shrunk((points, faces.map(|face| vec![face.to_vec()]).to_vec()));
        let body = &rigid.parts[rigid.instances[0].part].bodies[0];
        assert_eq!(body.open.unwrap().reason, OpenReason::ShortEdge);
        assert_eq!(rigid.invalid_faces, 2);
    }

    #[test]
    fn a_scaled_copy_lets_a_cavity_go_when_its_body_turns_open() {
        let mut points = corners([-5.0; 3], [5.0; 3]);
        let mut faces = box_faces(0);
        points.extend([
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 1.0, 0.001],
        ]);
        // The thin wedge, looking inward.
        let wedge = [[0, 1, 2], [0, 3, 1], [1, 3, 2], [0, 2, 3]];
        faces.extend(wedge.map(|face| vec![face.map(|corner| corner + 8).to_vec()]));
        let rigid = shrunk((points, faces));
        let bodies = &rigid.parts[rigid.instances[0].part].bodies;
        assert_eq!(bodies.len(), 2);
        for body in bodies {
            assert!(!body.closed && body.cavities.is_empty());
            assert_eq!(body.open.unwrap().reason, OpenReason::ShortEdge);
        }
        let looks = [0, 1].map(|i| (bodies[i].layer.as_deref(), bodies[i].hidden));
        assert_eq!(looks, [(Some("Legs"), false), (Some("Inner"), true)]);
        assert_eq!([0, 1].map(|i| bodies[i].faces.len()), [6, 4]);
    }
}
