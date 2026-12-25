//! Joins neighboring faces that lie in one plane. SketchUp files are full of flat areas cut into
//! slivers, by triangulation or by lines drawn across them.

use std::cell::Cell;
use std::collections::HashMap;

use openskp::EntityId;

use crate::flat;
use crate::loops;
use crate::map::{area_vector, dot, length, minus, Bounded, Side};
use crate::Point;

/// How far a face's corners may be from the plane, in millimeters.
const OFF_PLANE: f64 = 1e-4;

/// The most the squared sine of the angle between two faces may be. The facets of a round shape
/// stay apart unless they turn less than 0.0001 radians each.
const TILT: f64 = 1e-8;

/// How many planes a face may be compared with, so that a face with very many corners and
/// neighbors can't take forever. It is then left as it is.
const MOST_TRIES: u8 = 8;

/// For each side of each face, the face across its edge, when just two walks go along it.
struct Across {
    /// Where the sides of each face start in `other`.
    starts: Vec<usize>,
    /// The face across, which is the face itself when it walks the edge twice, and whether both
    /// walks go the same way.
    other: Vec<Option<(usize, bool)>>,
}

impl Across {
    fn new(faces: &[Bounded]) -> Across {
        let mut starts = Vec::with_capacity(faces.len());
        let count = faces.iter().map(|face| face.edges.len()).sum();
        let mut uses: Vec<(EntityId, usize, usize, bool)> = Vec::with_capacity(count);
        for (index, face) in faces.iter().enumerate() {
            starts.push(uses.len());
            for side in &face.edges {
                uses.push((side.edge, uses.len(), index, side.forward));
            }
        }
        uses.sort_unstable();
        let mut other = vec![None; uses.len()];
        for users in uses.chunk_by(|a, b| a.0 == b.0) {
            let &[(_, one, a, way), (_, two, b, back)] = users else {
                continue;
            };
            for (side, face) in [(one, b), (two, a)] {
                if let Some(slot) = other.get_mut(side) {
                    *slot = Some((face, way == back));
                }
            }
        }
        Across { starts, other }
    }

    /// The faces across the sides of one face, in the order of its sides.
    fn of(&self, face: usize) -> impl Iterator<Item = Option<(usize, bool)>> + '_ {
        let from = self.starts.get(face).copied();
        let others = from.and_then(|from| self.other.get(from..));
        others.unwrap_or_default().iter().copied()
    }
}

/// Joins what can be joined, as [`find_joins`] sees it.
pub(crate) fn coplanar(
    faces: Vec<Bounded>,
    closed: bool,
    limit: f64,
    left: &Cell<usize>,
) -> Vec<Bounded> {
    find_joins(&faces, closed, limit, left).made(faces)
}

/// Joined faces, each by the place of its first face, and the places of the others, which go.
#[derive(Default)]
pub(crate) struct Joins {
    joined: HashMap<usize, Bounded>,
    /// For each face, whether it goes. Nothing when no face is joined.
    gone: Vec<bool>,
}

impl Joins {
    fn stays(&self, index: usize) -> bool {
        self.gone.get(index) != Some(&true)
    }

    /// The faces there are once these joins are made in `faces`.
    pub(crate) fn seen<'a>(
        &'a self,
        faces: &'a [Bounded],
    ) -> impl Iterator<Item = &'a Bounded> + Clone {
        let kept = faces.iter().enumerate();
        let kept = kept.filter(move |&(index, _)| self.stays(index));
        kept.map(move |(index, face)| self.joined.get(&index).unwrap_or(face))
    }

    /// Makes these joins in `faces`.
    pub(crate) fn made(mut self, faces: Vec<Bounded>) -> Vec<Bounded> {
        if self.joined.is_empty() {
            return faces;
        }
        let mut out = Vec::with_capacity(faces.len());
        for (index, face) in faces.into_iter().enumerate() {
            if self.stays(index) {
                out.push(self.joined.remove(&index).unwrap_or(face));
            }
        }
        out
    }
}

/// What can be joined, each result in the place of its first face. Faces with different paint, tags,
/// or visibility stay apart. When the joined loops would touch themselves or each other where the
/// faces didn't, within `limit`, the faces are left as they were.
pub(crate) fn find_joins(faces: &[Bounded], closed: bool, limit: f64, left: &Cell<usize>) -> Joins {
    if faces.len() < 2 {
        return Joins::default();
    }
    let areas: Vec<Point> = faces.iter().map(|f| area_vector(&f.face.outer)).collect();
    let over = Across::new(faces);
    // Largest first, as the largest face gives the steadiest plane.
    let mut order: Vec<usize> = (0..faces.len()).collect();
    let sizes: Vec<f64> = areas.iter().map(|&area| length(area)).collect();
    let size = |index: &usize| sizes.get(*index).copied().unwrap_or(0.0);
    order.sort_by(|a, b| size(b).total_cmp(&size(a)));
    let mut tries = vec![(0_u8, usize::MAX); faces.len()];
    let mut taken = vec![None; faces.len()];
    let mut joined: HashMap<usize, Bounded> = HashMap::new();
    let mut gone = Vec::new();
    for seed in order {
        let Some(region) = region(seed, faces, &areas, &over, closed, &mut tries, &mut taken)
        else {
            continue;
        };
        let first = region.iter().copied().min();
        let within = (&over, taken.as_slice());
        let face = join(&region, faces, &areas, within, (limit, left));
        if let Some((first, face)) = first.zip(face) {
            joined.insert(first, face);
            gone.resize(faces.len(), false);
            for index in region.into_iter().filter(|&index| index != first) {
                if let Some(gone) = gone.get_mut(index) {
                    *gone = true;
                }
            }
        }
    }
    Joins { joined, gone }
}

/// The faces around `seed` that lie in its plane, or nothing when it is alone. `taken` gets the
/// seed for each of them, and has that of the region of every other face that is in one.
fn region(
    seed: usize,
    faces: &[Bounded],
    areas: &[Point],
    over: &Across,
    closed: bool,
    tries: &mut [(u8, usize)],
    taken: &mut [Option<usize>],
) -> Option<Vec<usize>> {
    let claim = |taken: &mut [Option<usize>], index: usize| match taken.get_mut(index) {
        Some(slot) if slot.is_none() => {
            *slot = Some(seed);
            true
        }
        _ => false,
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
    // Those from here on are not looked around yet.
    let mut at = 0;
    while let Some(&index) = region.get(at) {
        at += 1;
        let sides = faces.get(index)?.edges.len();
        for (next, _) in over.of(index).take(sides).flatten() {
            if next == index || taken.get(next) != Some(&None) {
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
            // Once for each plane, however many edges lead here.
            match tries.get_mut(next) {
                Some((tries, last)) if *tries < MOST_TRIES && *last != seed => {
                    *tries += 1;
                    *last = seed;
                }
                _ => continue,
            }
            let off = |&point: &Point| dot(minus(point, base), normal).abs() > OFF_PLANE;
            if !face.loops().flatten().any(off) && claim(taken, next) {
                region.push(next);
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
    (over, taken): (&Across, &[Option<usize>]),
    (limit, left): (f64, &Cell<usize>),
) -> Option<Bounded> {
    let within = |face: usize| taken.get(face).copied().flatten() == region.first().copied();
    // Each side of the region with its face and the one across.
    let sides = region
        .iter()
        .filter_map(|&index| Some((index, faces.get(index)?)))
        .flat_map(|(index, face)| {
            let sides = face.edges.iter().zip(over.of(index));
            sides.map(move |(side, other)| (side, other.filter(|&(other, _)| other != index)))
        });
    let mut from: HashMap<EntityId, Side> = HashMap::new();
    let mut order = Vec::new();
    for (side, other) in sides {
        if let Some((_, alike)) = other.filter(|&(other, _)| within(other)) {
            // Both faces must walk the edge they share in opposite directions.
            if alike {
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
    let mut joined = look.outlined(outer?, holes);
    // Joining must not make a face without a plane out of faces that each have one, nor one that a
    // kernel would refuse for the join, such as where two openings come to touch.
    let sources = region.iter().filter_map(|&index| faces.get(index));
    let flawed = sources.clone().map(|source| (&source.face, source.flaw()));
    let flat = flat::adds_no_flaw((&joined.face, joined.flaw()), flawed);
    let sources = sources.map(|source| &source.face);
    if !flat {
        return None;
    }
    let before = left.get();
    let check = loops::adds_no_touch(&joined.face, sources, limit, left)?;
    let sound = check == loops::Check::Valid;
    joined.sound = sound.then(|| before - left.get());
    Some(joined)
}

pub(crate) fn points(sides: &[Side]) -> Vec<Point> {
    sides.iter().map(|side| side.from.1).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::flat::flaw;
    use crate::loops::MOST_COMPARED;
    use crate::loops::{Check, SHORT};
    use crate::map::Paint;
    use crate::Face;

    fn join_all(faces: Vec<Bounded>, closed: bool) -> Vec<Bounded> {
        coplanar(faces, closed, SHORT, &Cell::new(MOST_COMPARED))
    }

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
        let paint = |color| Paint { color, material: 0 };
        let mut out = Vec::new();
        for (loops, (front, back, tag, hidden)) in loops {
            let look = Bounded {
                face: Face::default(),
                edges: Vec::new(),
                tag: *tag,
                hidden: *hidden,
                front: front.map(paint),
                back: back.map(paint),
                placed: None,
                flipped: false,
                known: Default::default(),
                sound: None,
                source: 0,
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
    fn the_face_across_each_side_is_the_other_one_of_two() {
        let mut state = 3_u64;
        let mut below = |count: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % count
        };
        let points = grid(0.0);
        // By how many walks an edge has.
        let mut seen = [0; 4];
        for _ in 0..500 {
            let loops: Vec<Vec<usize>> = (0..1 + below(8))
                .map(|_| (0..3 + below(3)).map(|_| below(9)).collect())
                .collect();
            let loops: Vec<[&[usize]; 1]> = loops.iter().map(|l| [l.as_slice()]).collect();
            let loops: Vec<_> = loops.iter().map(|l| (l.as_slice(), PLAIN)).collect();
            let faces = faces(&points, &loops);
            let mut uses: HashMap<EntityId, Vec<(usize, bool)>> = HashMap::new();
            for (index, face) in faces.iter().enumerate() {
                for side in &face.edges {
                    let users = uses.entry(side.edge).or_default();
                    users.push((index, side.forward));
                }
            }
            let across = Across::new(&faces);
            for (index, face) in faces.iter().enumerate() {
                for (side, other) in face.edges.iter().zip(across.of(index)) {
                    let users = &uses[&side.edge];
                    let wanted = match users.as_slice() {
                        &[(a, way), (b, back)] => {
                            Some((if a == index { b } else { a }, way == back))
                        }
                        _ => None,
                    };
                    assert_eq!(other, wanted);
                    seen[users.len().min(3)] += 1;
                }
            }
        }
        assert!(seen[1..].iter().all(|&count| count > 100), "{seen:?}");
    }

    #[test]
    fn neighbors_in_one_plane_become_one_face() {
        let before = faces(&grid(0.0), &[(LEFT, PLAIN), (RIGHT, PLAIN)]);
        let area = total(&before);
        let after = join_all(before, true);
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
            assert_eq!(join_all(bent, true).len(), wanted, "{lift}");
        }
    }

    #[test]
    fn faces_are_not_joined_into_one_too_thin_for_a_plane() {
        // Each has a plane, and the two together are twice as long for twice the area.
        let narrow: Vec<Point> = grid(0.0)
            .iter()
            .map(|&[x, y, z]| [x * 1000.0, y * 7e-9, z])
            .collect();
        let pair = faces(&narrow, &[(LEFT, PLAIN), (RIGHT, PLAIN)]);
        assert!(pair.iter().all(|face| flaw(&face.face).is_none()));
        assert_eq!(join_all(pair, true).len(), 2);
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
            assert_eq!(join_all(pair, closed).len(), wanted, "{look:?} {closed}");
        }
    }

    #[test]
    fn neighbors_that_face_opposite_ways_stay_apart() {
        let turned: &[&[usize]] = &[&[4, 5, 2, 1]];
        let pair = faces(&grid(0.0), &[(LEFT, PLAIN), (turned, PLAIN)]);
        assert_eq!(join_all(pair, false).len(), 2);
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
        let after = join_all(faces(&points, &loops), true);
        assert_eq!(after.len(), 1);
        let face = &after[0].face;
        assert_eq!((face.outer.len(), face.holes.len()), (4, 1));
        assert_eq!(face.holes[0].len(), 4);
        assert_eq!(total(&after), [0.0, 0.0, 12.0]);
    }

    #[test]
    fn a_wide_bend_is_seen_by_its_height_when_its_angle_is_tiny() {
        for (lift, wanted) in [(5e-5, 1), (0.05, 2)] {
            let wide: Vec<Point> = grid(lift)
                .iter()
                .map(|&[x, y, z]| [x * 1000.0, y * 1000.0, z])
                .collect();
            let bent = faces(&wide, &[(LEFT, PLAIN), (RIGHT, PLAIN)]);
            assert_eq!(join_all(bent, true).len(), wanted, "{lift}");
        }
    }

    #[test]
    fn many_edges_to_a_face_off_the_plane_do_not_keep_it_from_its_own() {
        // A level face, then a narrow and a wide one on the same slight slope. The first two
        // share nine edges.
        let slope = |x: f64| x * 5e-5;
        let mut points: Vec<Point> = (0..10).map(|y| [0.0, f64::from(y), 0.0]).collect();
        points.extend([[-100.0, 9.0, 0.0], [-100.0, 0.0, 0.0]]);
        for x in [10.0, 60.0] {
            points.extend([[x, 0.0, slope(x)], [x, 9.0, slope(x)]]);
        }
        let level: Vec<usize> = (0..12).collect();
        let narrow: Vec<usize> = [12, 13].into_iter().chain((0..10).rev()).collect();
        let three = faces(
            &points,
            &[
                (&[&level], PLAIN),
                (&[&narrow], PLAIN),
                (&[&[12, 14, 15, 13]], PLAIN),
            ],
        );
        assert_eq!(join_all(three, true).len(), 2);
    }

    #[test]
    fn an_outline_that_touches_itself_is_left_alone() {
        // Four by four squares without two that meet at a corner, so that two openings touch.
        let points: Vec<Point> = (0..25)
            .map(|i| [f64::from(i % 5), f64::from(i / 5), 0.0])
            .collect();
        let squares = (0..16).map(|i| i / 4 * 5 + i % 4);
        let squares = squares.map(|a| vec![a, a + 1, a + 6, a + 5]);
        let squares: Vec<Vec<usize>> = squares.collect();
        let count = |without: &[usize]| {
            let kept = squares.iter().enumerate();
            let kept = kept.filter(|(index, _)| !without.contains(index));
            let loops: Vec<[&[usize]; 1]> = kept.map(|(_, square)| [square.as_slice()]).collect();
            let loops: Vec<_> = loops.iter().map(|l| (l.as_slice(), PLAIN)).collect();
            let after = join_all(faces(&points, &loops), true);
            assert_eq!(total(&after), [0.0, 0.0, (16 - without.len()) as f64]);
            after.len()
        };
        assert_eq!(count(&[5]), 1);
        assert_eq!(count(&[5, 10]), 14);
    }

    #[test]
    fn a_join_that_would_bring_an_outline_to_touch_itself_is_not_made() {
        // A rectangle, and a face on its right side that reaches back to just above its top.
        for (gap, wanted) in [(5e-5, 2), (0.01, 1)] {
            let points: Vec<Point> = [
                [0.0, 0.0],
                [4.0, 0.0],
                [4.0, 2.0],
                [0.0, 2.0],
                [6.0, 0.0],
                [6.0, 4.0],
                [1.0, 4.0],
                [1.0, 2.0 + gap],
                [2.0, 2.0 + gap],
                [2.0, 3.0],
                [4.0, 3.0],
            ]
            .map(|[x, y]| [x, y, 0.0])
            .to_vec();
            let pair = faces(
                &points,
                &[
                    (&[&[0, 1, 2, 3]], PLAIN),
                    (&[&[1, 4, 5, 6, 7, 8, 9, 10, 2]], PLAIN),
                ],
            );
            assert!(pair.iter().all(|face| loops::check(
                &face.face,
                SHORT,
                &Cell::new(MOST_COMPARED)
            ) == Check::Valid));
            assert_eq!(join_all(pair, false).len(), wanted, "{gap}");
        }
    }

    #[test]
    fn a_join_too_large_to_check_is_made() {
        // A star of long thin points, cut in two along a line through its middle.
        let half = 10_000;
        let points: Vec<Point> = (0..2 * half)
            .map(|i| {
                let angle = i as f64 * std::f64::consts::PI / half as f64;
                let radius = if i % 2 == 0 { 100.0 } else { 1000.0 };
                [radius * angle.cos(), radius * angle.sin(), 0.0]
            })
            .collect();
        let upper: Vec<usize> = (0..=half).collect();
        let lower: Vec<usize> = (half..2 * half).chain([0]).collect();
        let pair = faces(&points, &[(&[&upper], PLAIN), (&[&lower], PLAIN)]);
        let after = join_all(pair, false);
        assert_eq!(after.len(), 1);
        assert_eq!(
            loops::check(&after[0].face, SHORT, &Cell::new(MOST_COMPARED)),
            Check::Unchecked
        );
    }
}
