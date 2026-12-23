//! The loop checks for faces with three or four corners, told from the areas of a few triangles.
//! Most faces are like that, and clear of themselves by far. Any doubt is left to `loops`.

use crate::map::{cross, dot, length, minus};
use crate::Point;

/// A corner has to stay this many times the limit from the sides it is not on. Two would do for
/// what is concluded below, and the rest is more than rounding can take.
const CLEAR: f64 = 4.0;

/// The longest side, beside the limit. Rounding, about 1e-15 of the size of the face, is then no
/// more than 1e-5 of the limit.
const LONGEST: f64 = 1e10;

/// Limits outside these are left to the full check, so that no product here is too large or too
/// small to be a number.
const LIMITS: std::ops::RangeInclusive<f64> = 1e-12..=1e12;

/// The squared sine of the angle the triangles of a quad may be turned from the whole.
const TILT: f64 = 1e-8;

/// How far from meeting or parting two sides must be, beside the longest side, to say which.
const APART: f64 = 1e-5;

/// How many comparisons the full check of `loops` spends on a face with this outline and no holes,
/// when it is certain to find an area and nothing wrong. Nothing when it is not certain.
pub(crate) fn sound(outer: &[Point], limit: f64) -> Option<usize> {
    if !LIMITS.contains(&limit) {
        return None;
    }
    match *outer {
        [a, b, c] => triangle([a, b, c], limit),
        [a, b, c, d] => quad([a, b, c, d], limit),
        _ => None,
    }
}

fn square(p: Point) -> f64 {
    dot(p, p)
}

/// Whether a triangle with these two sides is so high over any side up to `longest`, both
/// squared, that its corners are clear of the lines across from them. A side ends at a corner that
/// is clear of another side, so it is longer than the limit too, and there is an area. Not "too
/// low", so that what is no number is not taken for high. With all corners in one place both
/// squares are zero, so `longest` has to be clear of the limit, too.
fn high(twice_area: Point, longest: f64, limit: f64) -> bool {
    let clear = CLEAR * CLEAR * limit * limit;
    longest >= clear && square(twice_area) >= clear * longest
}

fn small(longest: f64, limit: f64) -> bool {
    longest <= LONGEST * LONGEST * limit * limit
}

/// All that can go wrong with a triangle is a corner too near to the side across from it.
fn triangle([a, b, c]: [Point; 3], limit: f64) -> Option<usize> {
    let (ab, bc, ca) = (minus(b, a), minus(c, b), minus(a, c));
    let longest = square(ab).max(square(bc)).max(square(ca));
    // Its corners, and its three pairs of sides. Each pair shares a corner, so the sweep never
    // passes one over.
    (small(longest, limit) && high(cross(ab, bc), longest, limit)).then_some(6)
}

/// In a quad, each corner must be clear of the two sides it is not on, which the four triangles of
/// neighboring corners tell. When those also turn the same way, no two sides cross.
fn quad([a, b, c, d]: [Point; 4], limit: f64) -> Option<usize> {
    let sides = [minus(b, a), minus(c, b), minus(d, c), minus(a, d)];
    let [ab, bc, cd, da] = sides;
    // The last of the longest sides, as in the full check, which sweeps along it.
    let (mut size, mut along) = (0.0, ab);
    for side in sides {
        let long = length(side);
        if !long.is_finite() {
            return None;
        }
        if long >= size {
            (size, along) = (long, side);
        }
    }
    let longest = size * size;
    if !small(longest, limit) {
        return None;
    }
    let turns = [cross(ab, bc), cross(bc, cd), cross(cd, da), cross(da, ab)];
    let [[x, y, z], _, [u, v, w], _] = turns;
    let whole = [x + u, y + v, z + w];
    let level = |&turn: &Point| {
        let same = dot(turn, whole);
        high(turn, longest, limit)
            && same > 0.0
            && same * same >= (1.0 - TILT) * square(turn) * square(whole)
    };
    if !turns.iter().all(level) {
        return None;
    }
    // Sides with a corner in common are always compared, and the others when they overlap as seen
    // along the longest side. The full check first turns that side into the plane of the face,
    // which moves nothing by more than 1e-6 of its length when the face is this flat.
    let at = |p: Point| dot(minus(p, a), along);
    let (a, b, c, d) = (0.0_f64, at(b), at(c), at(d));
    let mut pairs = 4;
    for ((a, b), (c, d)) in [((a, b), (c, d)), ((b, c), (d, a))] {
        let overlap = (a.max(b) - c.min(d)).min(c.max(d) - a.min(b));
        if overlap >= APART * longest {
            pairs += 1;
        } else if overlap > -(APART * longest + 2.0 * limit * size) {
            return None;
        }
    }
    Some(4 + pairs)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::loops::SHORT;

    /// Numbers that look random and are the same each time.
    struct Random(u64);

    impl Random {
        fn below(&mut self, count: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as usize % count
        }

        fn unit(&mut self) -> f64 {
            self.below(1 << 20) as f64 / f64::from(1 << 20)
        }

        fn of(&mut self, choices: &[f64]) -> f64 {
            choices[self.below(choices.len())]
        }
    }

    /// An outline of three or four corners in some plane, near one of the limits more often than
    /// not.
    fn outline(random: &mut Random, limit: f64) -> Vec<Point> {
        let size = limit * random.of(&[1.0, 10.0, 1e3, 1e5, 1e7, 0.9e10, 1.1e10]);
        // A height about where a corner is clear, or any other.
        let low = limit * random.of(&[0.5, 0.999, 1.001, 2.0, 3.999, 4.001, 5.0]);
        let height = [low, size, size * random.unit()][random.below(3)];
        let lean = size * random.of(&[0.0, 0.0, 1e-6, 1e-5, 1.1e-5, 0.3, 1.0]);
        let mut flat = vec![
            [0.0, 0.0],
            [size, 0.0],
            [size + lean, height],
            [lean, height],
        ];
        match random.below(6) {
            // Any four corners, which may cross, and one that may lie on a side.
            0 => flat
                .iter_mut()
                .for_each(|p| *p = [size * random.unit(), height * random.unit()]),
            1 => flat[2] = [size * 0.5, low],
            // Sides that part, or meet, by about the limit as seen along the longest.
            2 => {
                let gap = limit * random.of(&[-1.001, -0.999, 0.0, 0.999, 1.001, 3.0]);
                flat = vec![
                    [0.0, 0.0],
                    [size * 0.5, -height],
                    [size, 0.0],
                    [size * 0.5 + gap, height],
                ];
            }
            _ => {}
        }
        if random.below(3) == 0 {
            flat.remove(random.below(4));
        }
        let start = random.below(flat.len());
        flat.rotate_left(start);
        let mut points: Vec<Point> = flat.iter().map(|&[x, y]| [x, y, 0.0]).collect();
        // Out of the plane, about as far as counts.
        if random.below(3) == 0 {
            let off = random.of(&[1e-9, 0.5e-4, 1e-4, 2e-4, 0.1]);
            let corner = random.below(points.len());
            points[corner][2] = off * height.min(size);
        }
        // All in one place, or about.
        if random.below(20) == 0 {
            let shrink = random.of(&[0.0, 1e-170, 1e-12]);
            let corners = points.iter_mut().flatten();
            corners.for_each(|value| *value *= shrink);
        }
        // Turned, and then moved away.
        let (s, c) = random.of(&[0.0, 0.7, 2.1]).sin_cos();
        let (t, e) = random.of(&[0.0, 0.4]).sin_cos();
        let away = size * random.of(&[0.0, 0.0, 1.0, 1e3]);
        for point in &mut points {
            let [x, y, z] = *point;
            let (x, y) = (x * c - y * s, x * s + y * c);
            let (y, z) = (y * e - z * t, y * t + z * e);
            *point = [x + away, y - away, z + away];
        }
        points
    }

    #[test]
    fn the_short_way_agrees_with_the_full_one() {
        let mut random = Random(7);
        // By corners, how many were told the short way and how many were not.
        let mut told = [[0; 2]; 2];
        let mut costs = [0; 11];
        for _ in 0..300_000 {
            let limit = random.of(&[SHORT, SHORT, SHORT / 25.4, SHORT * 1000.0, 1e-12, 1e-13]);
            let outer = outline(&mut random, limit);
            let short = sound(&outer, limit);
            told[outer.len() - 3][usize::from(short.is_some())] += 1;
            if let Some(cost) = short {
                costs[cost] += 1;
                let full = crate::loops::full_check(&outer, limit);
                assert_eq!(full, (true, true, cost), "{outer:?} at {limit}");
            }
        }
        let often = |&count: &i32| count > 5000;
        assert!(told.iter().flatten().all(often), "{told:?}");
        // In a convex quad, the sides next to the longest one never overlap along it.
        assert!(often(&costs[6]) && often(&costs[9]), "{costs:?}");
    }

    #[test]
    fn plain_faces_are_told_the_short_way() {
        let square = [[0.0; 3], [9.0, 0.0, 0.0], [9.0, 9.0, 0.0], [0.0, 9.0, 0.0]];
        assert_eq!(sound(&square, SHORT), Some(9));
        assert_eq!(sound(&square[..3], SHORT), Some(6));
    }

    #[test]
    fn what_is_wrong_or_no_number_is_not_told_the_short_way() {
        let [a, b, c, d] = [[0.0; 3], [9.0, 0.0, 0.0], [9.0, 9.0, 0.0], [0.0, 9.0, 0.0]];
        for outer in [
            &[a, c, b, d][..],
            &[a, b, b],
            &[a, a, a],
            &[b, b, b, b],
            // So near that the squares are too small to be a number.
            &[a, [1e-170, 0.0, 0.0], [0.0, 1e-170, 0.0]],
            &[a, b, c, a],
            &[a, b, [f64::NAN; 3]],
            &[a, b, c, [f64::INFINITY; 3]],
            &[a, b, c, [0.0, f64::MAX, 0.0]],
            &[a, b],
            &[],
        ] {
            assert_eq!(sound(outer, SHORT), None, "{outer:?}");
        }
        for limit in [0.0, f64::NAN, f64::INFINITY] {
            assert_eq!(sound(&[a, b, c], limit), None);
        }
    }
}
