//! Shapes turned about an axis, made at random from a seed: rods with steps and tapers, some with a
//! bore, and some of those with a countersink. Every rim is a circle that the file states, and
//! every line along a round side is soft. So it is known which cylinders and cones there are to
//! find. Lengths are in millimeters.

// Each test uses only a part of this.
#![allow(dead_code)]

use crate::random::{rotation, Linear, Point, Random};
use openskp::create::{
    create, CircleOptions, DefinitionOptions, FaceOptions, InstanceOptions, Matrix3x3,
};
use openskp::create_vff::{create_vff, VffCreateOptions, VffCurveOptions};
use std::f64::consts::{PI, TAU};

/// The fewest sides that are taken for round.
const ROUND: u32 = 12;

/// The radii that a shape can have on its outside, each a quarter larger than the one before.
/// Within a gap of that size, a true surface never comes near another one.
const RADII: [f64; 7] = [10.0, 12.5, 15.625, 19.53125, 24.4, 30.5, 38.1];

/// A cylinder or a cone.
#[derive(Debug, Clone, Copy)]
pub struct Surface {
    /// The smaller one first.
    pub radii: [f64; 2],
    pub height: f64,
    pub outward: bool,
}

#[derive(Debug, Clone)]
pub struct Lathe {
    pub sides: u32,
    /// From the axis out, and along it: the corners of the outline that is turned. The outside
    /// comes first, on its way up. With a bore, the outline goes on down along it, and is closed.
    profile: Vec<[f64; 2]>,
    bored: bool,
    /// Where the axis is.
    center: [f64; 2],
    pub linear: Linear,
    pub to: Point,
}

/// The points of one circle, as the file has them, in inches.
type Rim = Vec<[f64; 3]>;

impl Lathe {
    pub fn random(seed: u64) -> Lathe {
        let random = &mut Random::new(seed);
        let mut radii = RADII.to_vec();
        random.shuffle(&mut radii);
        // There are more of them than a shape can use.
        let mut radii = radii.into_iter().cycle();
        let mut other = || radii.next().unwrap_or(RADII[0]);
        let (mut radius, mut height) = (other(), 0.0);
        let mut profile = vec![[radius, height]];
        let mut last = None;
        for _ in 0..1 + random.below(3) {
            let tapered = random.once_in(2);
            // Two cylinders or two cones do not go on from one another without a step.
            if last == Some(tapered) || (last.is_some() && random.once_in(2)) {
                radius = other();
                profile.push([radius, height]);
            }
            if tapered {
                radius = other();
            }
            height += random.between(5.0, 20.0);
            profile.push([radius, height]);
            last = Some(tapered);
        }
        let bored = random.once_in(2);
        if bored {
            let bore = random.between(2.0, 4.0);
            if random.once_in(2) {
                profile.push([random.between(5.0, 7.5), height]);
                profile.push([bore, height - random.between(1.0, 3.0)]);
            } else {
                profile.push([bore, height]);
            }
            profile.push([bore, 0.0]);
        }
        let size = random.between(0.5, 2.0);
        let mirrored = random.once_in(4);
        Lathe {
            sides: random.pick(&[6, 8, 12, 16, 24, 36]),
            profile,
            bored,
            center: std::array::from_fn(|_| random.between(-100.0, 100.0)),
            linear: rotation(random).map(|[a, b, c]| {
                let [a, b, c] = [a, b, c].map(|value| value * size);
                [if mirrored { -a } else { a }, b, c]
            }),
            to: std::array::from_fn(|_| random.between(-1000.0, 1000.0)),
        }
    }

    /// Neighboring corners of the outline, by their places.
    fn steps(&self) -> Vec<(usize, usize)> {
        let count = self.profile.len();
        let last = if self.bored { count } else { count - 1 };
        (0..last).map(|at| (at, (at + 1) % count)).collect()
    }

    /// Each round side, even with too few sides to be taken for one.
    fn sides_around(&self) -> Vec<Surface> {
        let sides = self.steps().into_iter().filter_map(|(from, to)| {
            let ([r, low], [s, high]) = (self.profile[from], self.profile[to]);
            (low != high).then(|| Surface {
                radii: [r.min(s), r.max(s)],
                height: (high - low).abs(),
                outward: high > low,
            })
        });
        sides.collect()
    }

    /// The cylinders and the cones there are to find.
    pub fn surfaces(&self) -> (Vec<Surface>, Vec<Surface>) {
        if self.sides < ROUND {
            return (Vec::new(), Vec::new());
        }
        let sides = self.sides_around().into_iter();
        sides.partition(|side| side.radii[0] == side.radii[1])
    }

    /// How many rims have a round surface on both sides.
    pub fn shared_rims(&self) -> usize {
        if self.sides < ROUND {
            return 0;
        }
        let steps = self.steps();
        let round = |&(from, to): &(usize, usize)| self.profile[from][1] != self.profile[to][1];
        let next = steps.iter().cycle().skip(1);
        let pairs = steps.iter().zip(next);
        // Without a bore the last step does not go on to the first one.
        let pairs = pairs.filter(|&(one, two)| one.1 == two.0);
        pairs.filter(|&(one, two)| round(one) && round(two)).count()
    }

    /// How many levels the shape has when it is outlines pushed along its axis, and how many rings
    /// each of them has. Nothing when it has a taper. Every step outside is between two levels, and
    /// a bore goes through all.
    pub fn levels(&self) -> Option<(usize, usize)> {
        let sides = self.sides_around();
        if sides.iter().any(|side| side.radii[0] != side.radii[1]) {
            return None;
        }
        let levels = sides.iter().filter(|side| side.outward).count();
        Some((levels, 1 + usize::from(self.bored)))
    }

    /// The volume with flat sides, and with true surfaces in place of those that count as round.
    pub fn volumes(&self) -> (f64, f64) {
        // For each side of the outline, a third of its height times the squares of its radii.
        let thirds = self.sides_around().into_iter().map(|side| {
            let [r, s] = side.radii;
            let third = side.height * (r * r + r * s + s * s) / 3.0;
            if side.outward {
                third
            } else {
                -third
            }
        });
        let thirds: f64 = thirds.sum();
        let sides = f64::from(self.sides);
        let flat = thirds * sides / 2.0 * (TAU / sides).sin();
        let round = thirds * PI;
        (flat, if self.sides < ROUND { flat } else { round })
    }

    /// The faces on these circles, each looking out: its loops, and whether it is a flat piece of a
    /// round side.
    fn faces(&self, rims: &[Rim]) -> Vec<(Vec<Rim>, bool)> {
        let count = self.sides as usize;
        let back = |rim: &Rim| -> Rim { rim.iter().rev().copied().collect() };
        let mut out = Vec::new();
        for (from, to) in self.steps() {
            let ([r, low], [s, high]) = (self.profile[from], self.profile[to]);
            let (one, two) = (&rims[from], &rims[to]);
            if low != high {
                for i in 0..count {
                    let next = (i + 1) % count;
                    out.push((vec![vec![one[i], one[next], two[next], two[i]]], true));
                }
            } else if r > s {
                out.push((vec![one.clone(), back(two)], false));
            } else {
                out.push((vec![back(two), one.clone()], false));
            }
        }
        if let ([bottom, .., top], false) = (rims, self.bored) {
            out.push((vec![back(bottom)], false));
            out.push((vec![top.clone()], false));
        }
        out
    }

    /// The center in inches and the radius of the circle at each corner of the outline.
    fn circles(&self) -> Vec<([f64; 3], f64)> {
        let [x, y] = self.center;
        let circles = self.profile.iter().map(|&[radius, height]| {
            let center = [x, y, height].map(|value| value / 25.4);
            (center, radius / 25.4)
        });
        circles.collect()
    }

    fn placed(&self) -> InstanceOptions {
        let [[a, b, c], [d, e, f], [g, h, i]] = self.linear;
        let matrix: Matrix3x3 = [a, b, c, d, e, f, g, h, i];
        InstanceOptions {
            translation: self.to.map(|value| value / 25.4),
            matrix3x3: Some(matrix),
            ..Default::default()
        }
    }

    /// The file in the format since SketchUp 2021, with OpenSKP's writer.
    pub fn packed(&self) -> Vec<u8> {
        let options = VffCreateOptions {
            guid_seed: Some(1),
            save_time: Some(1_700_000_000),
            definition_time: Some(1_700_000_000),
            ..Default::default()
        };
        let mut skp = create_vff(options).unwrap();
        let mut part = skp
            .add_component_definition("Turned", &DefinitionOptions::default())
            .unwrap();
        let circle = VffCurveOptions {
            num_segments: self.sides,
            ..Default::default()
        };
        let mut rims = Vec::new();
        for (center, radius) in self.circles() {
            let made = part.add_circle_curve(center, UP, radius, &circle);
            rims.push(made.unwrap().points);
        }
        for (loops, soft) in self.faces(&rims) {
            part.add_face(&loops[0], &face(&loops, soft)).unwrap();
        }
        let part = part.close().unwrap();
        skp.add_instance(&part, &self.placed()).unwrap();
        skp.to_bytes().unwrap()
    }

    /// The file in the format from before SketchUp 2021. Its writer makes a face for each circle,
    /// so this is only for a shape with one round side, whose two ends are such faces.
    pub fn old(&self) -> Option<Vec<u8>> {
        if self.profile.len() > 2 {
            return None;
        }
        let mut skp = create();
        skp.use_deterministic_ids(1_700_000_000);
        let mut part = skp
            .add_component_definition("Turned", &DefinitionOptions::default())
            .unwrap();
        let circle = CircleOptions {
            num_segments: self.sides,
            ..Default::default()
        };
        let mut rims = Vec::new();
        for (center, radius) in self.circles() {
            part.add_circle(center, UP, radius, &circle).unwrap();
            // The corners the writer puts on it, to the last bit, so that the sides share them.
            let corner = |i: u32| {
                let angle = 2.0 * PI * f64::from(i) / f64::from(self.sides);
                let (sin, cos) = angle.sin_cos();
                let [x, y, z] = center;
                [x + radius * cos, y + radius * sin, z]
            };
            rims.push((0..self.sides).map(corner).collect::<Rim>());
        }
        for (loops, soft) in self.faces(&rims) {
            if soft {
                part.add_face(&loops[0], &face(&loops, soft)).unwrap();
            }
        }
        let part = part.close().unwrap();
        skp.add_instance(part, &self.placed()).unwrap();
        Some(skp.to_bytes().unwrap())
    }
}

const UP: [f64; 3] = [0.0, 0.0, 1.0];

/// The options for a face with these loops. The circles are there before it, so only the lines
/// between them can become soft.
fn face(loops: &[Rim], soft: bool) -> FaceOptions {
    FaceOptions {
        soft_edges: soft,
        smooth_edges: soft,
        holes: loops[1..].to_vec(),
        ..Default::default()
    }
}
