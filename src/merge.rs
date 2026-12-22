//! Joins neighboring faces that lie in one plane. SketchUp files are full of flat areas cut into
//! slivers, by triangulation or by lines drawn across them.

use std::collections::{HashMap, HashSet, VecDeque};

use openskp::EntityId;

use crate::map::{area_vector, dot, length, minus, Bounded, Side};
use crate::Point;

/// How far a face's corners may be from the plane, in millimeters.
const OFF_PLANE: f64 = 1e-4;

/// The most the squared sine of the angle between two faces may be. The facets of a round shape
/// stay apart unless they turn less than 0.0001 radians each.
const TILT: f64 = 1e-8;

/// How often a face may be compared with a plane, so that a face with very many corners and
/// neighbors can't take forever. It is then left as it is.
const MOST_TRIES: u8 = 8;

/// Joins what can be joined, each result in the place of its first face. Faces with different
/// paint, tags, or visibility stay apart. When the joined outline touches itself, the faces are
/// left as they were.
pub(crate) fn coplanar(faces: Vec<Bounded>, closed: bool) -> Vec<Bounded> {
    if faces.len() < 2 {
        return faces;
    }
    let areas: Vec<Point> = faces.iter().map(|f| area_vector(&f.face.outer)).collect();
    let mut uses: HashMap<EntityId, Vec<usize>> = HashMap::new();
    for (index, face) in faces.iter().enumerate() {
        for side in &face.edges {
            uses.entry(side.edge).or_default().push(index);
        }
    }
    // Largest first, as the largest face gives the steadiest plane.
    let mut order: Vec<usize> = (0..faces.len()).collect();
    let size = |index: &usize| areas.get(*index).map_or(0.0, |&area| length(area));
    order.sort_by(|a, b| size(b).total_cmp(&size(a)));
    let mut tries = vec![0_u8; faces.len()];
    let mut taken = vec![false; faces.len()];
    let mut joined: HashMap<usize, Bounded> = HashMap::new();
    let mut gone: HashSet<usize> = HashSet::new();
    for seed in order {
        let Some(region) = region(seed, &faces, &areas, &uses, closed, &mut tries, &mut taken)
        else {
            continue;
        };
        let first = region.iter().copied().min();
        if let Some((first, face)) = first.zip(join(&region, &faces, &areas, &uses)) {
            joined.insert(first, face);
            gone.extend(region.into_iter().filter(|&index| index != first));
        }
    }
    let kept = faces.into_iter().enumerate();
    let kept = kept.filter(|(index, _)| !gone.contains(index));
    kept.map(|(index, face)| joined.remove(&index).unwrap_or(face))
        .collect()
}

/// The faces around `seed` that lie in its plane, or nothing when it is alone.
fn region(
    seed: usize,
    faces: &[Bounded],
    areas: &[Point],
    uses: &HashMap<EntityId, Vec<usize>>,
    closed: bool,
    tries: &mut [u8],
    taken: &mut [bool],
) -> Option<Vec<usize>> {
    let claim = |taken: &mut [bool], index: usize| {
        let slot = taken.get_mut(index);
        slot.is_some_and(|slot| !std::mem::replace(slot, true))
    };
    let area = *areas.get(seed)?;
    let size = length(area);
    if size <= 0.0 || !size.is_finite() || !claim(taken, seed) {
        return None;
    }
    let normal = area.map(|value| value / size);
    let look = faces.get(seed)?;
    let base = *look.face.outer.first()?;
    let mut region = vec![seed];
    let mut queue = VecDeque::from([seed]);
    while let Some(index) = queue.pop_front() {
        for side in &faces.get(index)?.edges {
            let Some(&[a, b]) = uses.get(&side.edge).map(Vec::as_slice) else {
                continue;
            };
            let next = if a == index { b } else { a };
            if next == index || taken.get(next) != Some(&false) {
                continue;
            }
            let (Some(face), Some(&other)) = (faces.get(next), areas.get(next)) else {
                continue;
            };
            let along = dot(other, normal);
            let across = dot(other, other) - along * along;
            let level = along > 0.0 && across <= TILT * along * along;
            if !level || !face.looks_like(look, closed) {
                continue;
            }
            match tries.get_mut(next) {
                Some(tries) if *tries < MOST_TRIES => *tries += 1,
                _ => continue,
            }
            let off = |&point: &Point| dot(minus(point, base), normal).abs() > OFF_PLANE;
            if !face.loops().flatten().any(off) && claim(taken, next) {
                region.push(next);
                queue.push_back(next);
            }
        }
    }
    (region.len() > 1).then_some(region)
}

/// One face with the outline of all of `region`, or nothing when there is no plain outline.
fn join(
    region: &[usize],
    faces: &[Bounded],
    areas: &[Point],
    uses: &HashMap<EntityId, Vec<usize>>,
) -> Option<Bounded> {
    let within: HashSet<usize> = region.iter().copied().collect();
    let inner = |side: &Side| {
        let users = uses.get(&side.edge).map(Vec::as_slice);
        matches!(users, Some([a, b]) if a != b && within.contains(a) && within.contains(b))
    };
    let mut crossed: HashMap<EntityId, bool> = HashMap::new();
    let mut from: HashMap<EntityId, Side> = HashMap::new();
    let mut order = Vec::new();
    for side in region
        .iter()
        .flat_map(|&index| faces.get(index))
        .flat_map(|f| &f.edges)
    {
        if inner(side) {
            // Both faces must walk the edge they share in opposite directions.
            if crossed.insert(side.edge, side.forward) == Some(side.forward) {
                return None;
            }
        } else if from.insert(side.from.0, *side).is_some() {
            return None; // The outline touches itself here.
        } else {
            order.push(side.from.0);
        }
    }
    let up = region.iter().filter_map(|&index| areas.get(index));
    let up = up.fold([0.0; 3], |[a, b, c], [x, y, z]| [a + x, b + y, c + z]);
    let mut outer: Option<Vec<Side>> = None;
    let mut holes: Vec<Vec<Side>> = Vec::new();
    for start in order {
        let mut around = Vec::new();
        let mut at = start;
        while let Some(side) = from.remove(&at) {
            at = side.to.0;
            around.push(side);
        }
        if around.is_empty() {
            continue; // Walked already, as part of an earlier loop.
        }
        if at != start || around.len() < 3 {
            return None;
        }
        let turn = dot(area_vector(&points(&around)), up);
        if turn < 0.0 {
            holes.push(around);
        } else if turn == 0.0 || outer.replace(around).is_some() {
            return None;
        }
    }
    let look = faces.get(*region.first()?)?;
    Some(look.outlined(outer?, holes))
}

pub(crate) fn points(sides: &[Side]) -> Vec<Point> {
    sides.iter().map(|side| side.from.1).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::Face;

    type Look = (Option<[u8; 4]>, Option<[u8; 4]>, Option<usize>, bool);
    const PLAIN: Look = (None, None, None, false);

    /// Faces over shared numbered corners.
    fn faces(corners: &[Point], loops: &[(&[&[usize]], Look)]) -> Vec<Bounded> {
        let side = |a: usize, b: usize| Side {
            edge: (a.min(b) * 1000 + a.max(b)) as EntityId,
            forward: a < b,
            from: (a as EntityId, corners[a]),
            to: (b as EntityId, corners[b]),
        };
        let walk = |around: &[usize]| {
            let next = around.iter().cycle().skip(1);
            around
                .iter()
                .zip(next)
                .map(|(&a, &b)| side(a, b))
                .collect::<Vec<_>>()
        };
        let mut out = Vec::new();
        for (loops, (front, back, tag, hidden)) in loops {
            let look = Bounded {
                face: Face {
                    outer: Vec::new(),
                    holes: Vec::new(),
                    color: None,
                },
                edges: Vec::new(),
                tag: *tag,
                hidden: *hidden,
                front: *front,
                back: *back,
            };
            let holes = loops[1..].iter().map(|hole| walk(hole)).collect();
            out.push(look.outlined(walk(loops[0]), holes));
        }
        out
    }

    fn total(faces: &[Bounded]) -> Point {
        let loops = faces.iter().flat_map(Bounded::loops);
        loops.fold([0.0; 3], |sum, points| {
            let area = area_vector(points);
            [0, 1, 2].map(|i| sum[i] + area[i])
        })
    }

    /// A 3 x 3 grid of points, one apart, numbered along x and then y.
    fn grid(lift: f64) -> Vec<Point> {
        let mut points: Vec<Point> = (0..9)
            .map(|i| [f64::from(i % 3), f64::from(i / 3), 0.0])
            .collect();
        points[2][2] = lift;
        points[5][2] = lift;
        points[8][2] = lift;
        points
    }

    const LEFT: &[&[usize]] = &[&[0, 1, 4, 3]];
    const RIGHT: &[&[usize]] = &[&[1, 2, 5, 4]];

    #[test]
    fn neighbors_in_one_plane_become_one_face() {
        let before = faces(&grid(0.0), &[(LEFT, PLAIN), (RIGHT, PLAIN)]);
        let area = total(&before);
        let after = coplanar(before, true);
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].face.outer.len(), 6);
        assert_eq!(total(&after), area);
        // Each side still starts at its own corner.
        assert_eq!(points(&after[0].edges), after[0].face.outer);
    }

    #[test]
    fn a_bend_keeps_faces_apart_however_slight() {
        for (lift, wanted) in [(0.0, 1), (1e-6, 1), (1e-3, 2), (0.5, 2)] {
            let bent = faces(&grid(lift), &[(LEFT, PLAIN), (RIGHT, PLAIN)]);
            assert_eq!(coplanar(bent, true).len(), wanted, "{lift}");
        }
    }

    #[test]
    fn faces_that_look_different_stay_apart() {
        let red = Some([255, 0, 0, 255]);
        for (look, closed, wanted) in [
            ((red, None, None, false), true, 2),
            ((None, None, Some(1), false), true, 2),
            ((None, None, None, true), true, 2),
            // The inside of a closed body can't be seen.
            ((None, red, None, false), true, 1),
            ((None, red, None, false), false, 2),
        ] {
            let pair = faces(&grid(0.0), &[(LEFT, PLAIN), (RIGHT, look)]);
            assert_eq!(coplanar(pair, closed).len(), wanted, "{look:?} {closed}");
        }
    }

    #[test]
    fn neighbors_that_face_opposite_ways_stay_apart() {
        let turned: &[&[usize]] = &[&[4, 5, 2, 1]];
        let pair = faces(&grid(0.0), &[(LEFT, PLAIN), (turned, PLAIN)]);
        assert_eq!(coplanar(pair, false).len(), 2);
    }

    /// A ring of eight triangles around a square opening.
    fn ring() -> (Vec<Point>, Vec<Vec<usize>>) {
        let square = |r: f64| [[-r, -r, 0.0], [r, -r, 0.0], [r, r, 0.0], [-r, r, 0.0]];
        let points = [square(2.0), square(1.0)].concat();
        let sides = (0..4).flat_map(|i| {
            let j = (i + 1) % 4;
            [vec![i, j, j + 4], vec![i, j + 4, i + 4]]
        });
        (points, sides.collect())
    }

    #[test]
    fn slivers_around_an_opening_become_one_face_with_a_hole() {
        let (points, triangles) = ring();
        let loops: Vec<[&[usize]; 1]> = triangles.iter().map(|t| [t.as_slice()]).collect();
        let loops: Vec<_> = loops.iter().map(|l| (l.as_slice(), PLAIN)).collect();
        let after = coplanar(faces(&points, &loops), true);
        assert_eq!(after.len(), 1);
        let face = &after[0].face;
        assert_eq!((face.outer.len(), face.holes.len()), (4, 1));
        assert_eq!(face.holes[0].len(), 4);
        assert_eq!(total(&after), [0.0, 0.0, 12.0]);
    }

    #[test]
    fn an_outline_that_touches_itself_is_left_alone() {
        // Three of the four squares around the middle, and a triangle that meets it from the
        // fourth: the outline would pass the middle twice.
        let mut points = grid(0.0);
        points.extend([[1.2, 1.8, 0.0], [1.8, 1.2, 0.0], [3.0, 1.0, 0.0]]);
        let after = coplanar(
            faces(
                &points,
                &[
                    (LEFT, PLAIN),
                    (RIGHT, PLAIN),
                    (&[&[3, 4, 7, 6]], PLAIN),
                    (&[&[4, 10, 9]], PLAIN),
                    (&[&[5, 11, 10]], PLAIN),
                    (&[&[4, 5, 10]], (None, None, None, true)),
                    (&[&[9, 10, 7]], PLAIN),
                ],
            ),
            true,
        );
        let area = total(&after)[2];
        assert!((area - 4.0).abs() < 1.0, "{area}");
        for face in &after {
            let corners: HashSet<_> = face.edges.iter().map(|side| side.from.0).collect();
            assert_eq!(corners.len(), face.edges.len());
        }
    }
}
