//! Loops a CAD kernel can take. It refuses a face with the same corner twice in a row, or with a
//! loop that crosses or touches itself or another, or a hole outside the outer loop, and one such
//! face can keep a whole solid from opening. SketchUp allows some of these.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use openskp::EntityId;

use crate::map::{area_vector, cross, dot, length, minus, Bounded, Side};
use crate::{Body, Face, Open, OpenReason, Part, Point};

/// Corners nearer than this, in millimeters, count as one place.
const SHORT: f64 = 1e-4;

/// The most corners that may be merged into one.
const MOST_MERGED: usize = 16;

/// Bounds the comparisons of one face. Past it, the face counts as unchecked.
const MOST_PAIRS: usize = 50_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check {
    Valid,
    Invalid,
    /// Too many corners close together to compare them all.
    Unchecked,
}

/// Merges the corners of short edges among the faces of one definition, and splits faces whose
/// outer loop touches itself. Also returns the edges that are still too short.
pub(crate) fn clean(mut faces: Vec<Bounded>) -> (Vec<Bounded>, HashSet<EntityId>) {
    let short = merge_corners(&mut faces);
    let mut out = Vec::with_capacity(faces.len());
    for face in faces {
        match split(&face) {
            Some(pieces) => out.extend(pieces),
            None => out.push(face),
        }
    }
    (out, short)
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

fn merge_corners(faces: &mut [Bounded]) -> HashSet<EntityId> {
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
    let (stands, short) = collapse(&points, &loops);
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
fn collapse(points: &[Point], loops: &[Vec<usize>]) -> (Vec<usize>, HashSet<(usize, usize)>) {
    let mut stands: Vec<usize> = (0..points.len()).collect();
    let close = |a: usize, b: usize| match (points.get(a), points.get(b)) {
        (Some(&a), Some(&b)) => length(minus(a, b)) < SHORT,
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
fn split(face: &Bounded) -> Option<Vec<Bounded>> {
    let mut loops = sides_of(face);
    let outer = loops.next()?;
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
    let (check, within) = check_loops(&all, outers.len());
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

/// Which shells stay open for a short edge, with a place to look. A body with one, outside or in
/// a cavity, is no solid, so its cavities are taken out of it.
pub(crate) fn stay_open<'a>(
    shells: impl Iterator<Item = &'a [Bounded]>,
    short: &HashSet<EntityId>,
    holders: &mut [Option<usize>],
) -> Vec<Option<Point>> {
    let mut at: Vec<Option<Point>> = shells
        .map(|faces| {
            let mut sides = faces.iter().flat_map(|face| &face.edges);
            let side = sides.find(|side| short.contains(&side.edge));
            side.map(|side| halfway(side.from.1, side.to.1))
        })
        .collect();
    let mut open: HashMap<usize, Point> = HashMap::new();
    for (index, holder) in holders.iter().enumerate() {
        if let Some(holder) = *holder {
            let place = |shell: usize| at.get(shell).copied().flatten();
            if let Some(place) = place(holder).or_else(|| place(index)) {
                open.entry(holder).or_insert(place);
            }
        }
    }
    for (index, holder) in holders.iter_mut().enumerate() {
        let Some((around, &place)) = holder.and_then(|h| Some((h, open.get(&h)?))) else {
            continue;
        };
        for shell in [index, around] {
            if let Some(slot) = at.get_mut(shell) {
                slot.get_or_insert(place);
            }
        }
        *holder = None;
    }
    at
}

fn halfway([a, b, c]: Point, [x, y, z]: Point) -> Point {
    [a / 2.0 + x / 2.0, b / 2.0 + y / 2.0, c / 2.0 + z / 2.0]
}

/// Merges the corners that a smaller scale brought together. Faces have no edge numbers by now,
/// so corners in exactly one place are one. A body where that can't be done is no longer closed.
pub(crate) fn rescaled(bodies: &mut Vec<Body>) {
    let mut out = Vec::with_capacity(bodies.len());
    for mut body in bodies.drain(..) {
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
        let (stands, short) = collapse(&points, &loops);
        let now = |corner: usize| stands.get(corner).copied().unwrap_or(corner);
        if stands.iter().enumerate().any(|(a, &b)| a != b) {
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
            let cavities = body.cavities.iter_mut().flatten();
            for Face { outer, holes, .. } in body.faces.iter_mut().chain(cavities) {
                merge(outer);
                holes.iter_mut().for_each(merge);
            }
            body.cylinders.retain(|cylinder| {
                let mut rims = cylinder.rims.iter().flatten();
                rims.all(|point| corner(point).is_some_and(|c| now(c) == c))
            });
        }
        let first = short.iter().min().and_then(|&(a, b)| {
            let (a, b) = (points.get(now(a))?, points.get(now(b))?);
            Some(halfway(*a, *b))
        });
        let Some(at) = first.filter(|_| body.closed) else {
            out.push(body);
            continue;
        };
        let open = Some(Open::whole(OpenReason::ShortEdge, at));
        (body.closed, body.open) = (false, open);
        let cavities = std::mem::take(&mut body.cavities);
        let faces = body.faces.len();
        body.cylinders
            .retain(|cylinder| cylinder.faces.iter().all(|&face| face < faces));
        let hidden = body.hidden;
        out.push(body);
        out.extend(cavities.into_iter().map(|faces| Body {
            faces,
            cavities: Vec::new(),
            cylinders: Vec::new(),
            closed: false,
            open,
            layer: None,
            hidden,
        }));
    }
    *bodies = out;
}

/// How many faces are invalid, and how many could not be checked, each part counted once.
pub(crate) fn count(parts: &[Part]) -> (usize, usize) {
    let (mut invalid, mut unchecked) = (0, 0);
    let bodies = parts.iter().flat_map(|part| &part.bodies);
    for face in bodies.flat_map(Body::all_faces) {
        match check(face) {
            Check::Valid => {}
            Check::Invalid => invalid += 1,
            Check::Unchecked => unchecked += 1,
        }
    }
    (invalid, unchecked)
}

/// Whether a kernel can take the loops of a face. A face without area is not judged here.
pub(crate) fn check(face: &Face) -> Check {
    let loops = std::iter::once(&face.outer).chain(&face.holes);
    let loops: Vec<&[Point]> = loops.map(Vec::as_slice).collect();
    check_loops(&loops, 1).0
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

/// Checks that the loops stay clear of themselves and of one another. The first `outers` are outer
/// boundaries, which may meet one another at corners, and the rest are holes, each inside one of
/// them. Also returns, for each hole, the outer boundary it is in.
fn check_loops(loops: &[&[Point]], outers: usize) -> (Check, Vec<Option<usize>>) {
    let mut within = vec![None; loops.len()];
    for around in loops {
        let next = around.iter().cycle().skip(1);
        if around
            .iter()
            .zip(next)
            .any(|(&a, &b)| length(minus(a, b)) < SHORT)
        {
            return (Check::Invalid, within);
        }
    }
    let (i, j) = match seen_along(loops) {
        Ok(axes) => axes,
        Err(check) => return (check, within),
    };
    let flat = |p: Point| {
        let axis = |i: usize| p.get(i).copied().unwrap_or_default();
        [axis(i), axis(j)]
    };
    let mut segments = Vec::new();
    for (ring, around) in loops.iter().enumerate() {
        let next = around.iter().cycle().skip(1);
        for (position, (&a, &b)) in around.iter().zip(next).enumerate() {
            let ([ax, ay], [bx, by]) = (flat(a), flat(b));
            segments.push(Segment {
                a,
                b,
                flat: [[ax, ay], [bx, by]],
                low: [ax.min(bx), ay.min(by)],
                high: [ax.max(bx), ay.max(by)],
                ring,
                position,
                of: around.len(),
            });
        }
    }
    segments.sort_by(|a, b| {
        let ([a, _], [b, _]) = (a.low, b.low);
        a.total_cmp(&b)
    });
    let mut work = segments.len().saturating_mul(512).saturating_add(4096);
    work = work.min(MOST_PAIRS);
    for (at, one) in segments.iter().enumerate() {
        let [right, top] = one.high;
        let [_, bottom] = one.low;
        for two in segments.iter().skip(at + 1) {
            let [from, low] = two.low;
            let [_, high] = two.high;
            if from > right + SHORT {
                break;
            }
            let Some(left) = work.checked_sub(1) else {
                return (Check::Unchecked, within);
            };
            work = left;
            if low <= top + SHORT && high >= bottom - SHORT && touches(one, two, outers) {
                return (Check::Invalid, within);
            }
        }
    }
    if loops.len() < 2 {
        return (Check::Valid, within);
    }

    // No two loops touch now, so one point tells whether a loop is inside another.
    let rings: Vec<Vec<[f64; 2]>> = loops
        .iter()
        .map(|around| around.iter().map(|&p| flat(p)).collect())
        .collect();
    let mut boxes: Vec<(usize, [f64; 2], [f64; 2])> = rings
        .iter()
        .enumerate()
        .map(|(ring, around)| {
            let start = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            let (low, high) = around.iter().fold(start, |(low, high), &[x, y]| {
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
            let Some(left) = work.checked_sub(1) else {
                return (Check::Unchecked, within);
            };
            work = left;
            for ((inner, low, high), (outer, from, to)) in [(one, two), (two, one)] {
                let ([a, b], [c, d], [e, f], [g, h]) = (low, high, from, to);
                if a < e || b < f || c > g || d > h {
                    continue;
                }
                let (Some(small), Some(big)) = (rings.get(inner), rings.get(outer)) else {
                    continue;
                };
                let Some(left) = work.checked_sub(big.len()) else {
                    return (Check::Unchecked, within);
                };
                work = left;
                let &[[a, b], [c, d], ..] = small.as_slice() else {
                    continue;
                };
                if inside([a / 2.0 + c / 2.0, b / 2.0 + d / 2.0], big) {
                    // Only a hole may be inside, only in an outer loop, and only in one.
                    let wrong = inner < outers || outer >= outers;
                    let Some(slot) = within.get_mut(inner) else {
                        continue;
                    };
                    if wrong || slot.replace(outer).is_some() {
                        return (Check::Invalid, within);
                    }
                }
            }
        }
    }
    let astray = within.iter().skip(outers).any(Option::is_none);
    let check = if astray { Check::Invalid } else { Check::Valid };
    (check, within)
}

/// The two axes to see the loops along, or what to answer when they span no plane.
fn seen_along(loops: &[&[Point]]) -> Result<(usize, usize), Check> {
    let points = || loops.iter().flat_map(|around| around.iter().copied());
    let longest = |a: &Point, b: &Point| length(*a).total_cmp(&length(*b));
    let base = points().next().ok_or(Check::Valid)?;
    let along = points().map(|p| minus(p, base)).max_by(longest);
    let along = along.ok_or(Check::Valid)?;
    let normal = points()
        .map(|p| cross(along, minus(p, base)))
        .max_by(longest)
        .ok_or(Check::Valid)?;
    if !length(normal).is_finite() {
        return Err(Check::Unchecked);
    }
    if length(normal) <= SHORT * length(along) {
        return Err(Check::Valid);
    }
    let [x, y, z] = normal.map(f64::abs);
    Ok(if x >= y && x >= z {
        (1, 2)
    } else if y >= z {
        (2, 0)
    } else {
        (0, 1)
    })
}

/// Whether two sides meet where they shouldn't.
fn touches(one: &Segment, two: &Segment, outers: usize) -> bool {
    let near = |p: Point, side: &Segment| {
        let along = minus(side.b, side.a);
        let from = minus(p, side.a);
        let t = (dot(from, along) / dot(along, along)).clamp(0.0, 1.0);
        length(minus(from, along.map(|value| value * t))) < SHORT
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
    let side = |[ax, ay]: [f64; 2], [bx, by]: [f64; 2], [x, y]: [f64; 2]| {
        (bx - ax) * (y - ay) - (by - ay) * (x - ax)
    };
    let ([a, b], [c, d]) = (one.flat, two.flat);
    let crosses = side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0;
    crosses || near(one.a, two) || near(one.b, two) || near(two.a, one) || near(two.b, one)
}

fn inside([x, y]: [f64; 2], around: &[[f64; 2]]) -> bool {
    let next = around.iter().cycle().skip(1);
    let crossed = around.iter().zip(next).filter(|&(&[ax, ay], &[bx, by])| {
        (ay > y) != (by > y) && x < ax + (y - ay) * (bx - ax) / (by - ay)
    });
    crossed.count() % 2 == 1
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::map::tests::{box_faces, corners, mapped, shape};
    use crate::map::MM_PER_INCH;
    use crate::{Document, Instance, Limits};

    /// Far less than [`SHORT`], in inches.
    const TINY: f64 = 1e-6;

    fn read(points: &[Point], faces: &[Vec<Vec<usize>>]) -> (Vec<Body>, usize) {
        let bodies = mapped(&shape(points, faces));
        let part = Part {
            name: String::new(),
            guid: None,
            bodies,
        };
        let (invalid, unchecked) = count(std::slice::from_ref(&part));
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
        // Not joined with the face beside it, which lies in its plane.
        assert_eq!(bodies[0].faces.len(), 7);
        assert_eq!(bodies[0].faces[6].outer, mm(&points, &[3, 8, 7]));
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
        assert_eq!([0, 1].map(|i| bodies[i].faces.len()), [6, 7]);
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
        check(&Face {
            outer: flat(loops[0]),
            holes: loops[1..].iter().map(|hole| flat(hole)).collect(),
            color: None,
        })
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

    /// A closed body, placed at a thousandth of its size.
    fn shrunk((points, faces): (Vec<Point>, Vec<Vec<Vec<usize>>>)) -> Document {
        let (bodies, invalid) = read(&points, &faces);
        assert_eq!((bodies[0].closed, invalid), (true, 0));
        let s = 0.001;
        let transform = [
            s, 0.0, 0.0, 0.0, //
            0.0, s, 0.0, 0.0, //
            0.0, 0.0, s, 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ];
        let doc = Document {
            parts: vec![Part {
                name: String::new(),
                guid: None,
                bodies,
            }],
            instances: vec![Instance {
                part: 0,
                parent: None,
                name: None,
                transform,
                layer: None,
                hidden: false,
                color: None,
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
}
