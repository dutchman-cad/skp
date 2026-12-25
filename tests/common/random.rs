//! Models made at random from a seed, with what a reader has to find in them. Everything is known
//! by the way it was made, not worked out from a file: a shape is a ring of corners pulled up, so
//! its volume is that of the ring, whatever way it is turned afterward.
//!
//! Lengths are in millimeters. The same seed gives the same model on every system, so nothing here
//! takes a sine or a cosine: turns come from `turn.rs` and from square roots.

// Each test uses only a part of this.
#![allow(dead_code)]

use crate::turn::TURN;
use std::collections::BTreeSet;

pub type Point = [f64; 3];
/// RGBA.
pub type Paint = [u8; 4];
/// A linear map by rows.
pub type Linear = [[f64; 3]; 3];

/// Corners around a center, counterclockwise seen from above.
pub type Ring = Vec<[f64; 2]>;

pub const IDENTITY: Linear = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

// ── numbers ─────────────────────────────────────────────────────────────

/// xorshift64*, after one step of splitmix64, as seeds are mostly small and next to each other.
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Random {
        let mut mixed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        Random((mixed ^ (mixed >> 31)).max(1))
    }

    fn bits(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn below(&mut self, limit: usize) -> usize {
        (self.bits() >> 32) as usize % limit
    }

    /// True once in `times`.
    pub fn once_in(&mut self, times: usize) -> bool {
        self.below(times) == 0
    }

    pub fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * ((self.bits() >> 11) as f64 / (1_u64 << 53) as f64)
    }

    pub fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for last in (1..items.len()).rev() {
            items.swap(last, self.below(last + 1));
        }
    }
}

// ── what a model holds ──────────────────────────────────────────────────

/// What a model may hold beside its shapes.
#[derive(Debug, Clone, Copy, Default)]
pub struct Wanted {
    /// Components in components, placed several times, mirrored, and scaled.
    pub trees: bool,
    /// Tags, folders, colors, and hidden things.
    pub looks: bool,
    /// Flat areas cut into several faces, which the reader joins where they look the same.
    pub cuts: bool,
    /// Lines that no face uses.
    pub lines: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Material {
    pub color: [u8; 3],
    pub opacity: Option<f64>,
}

#[derive(Debug, Clone, Copy)]
pub struct Folder {
    pub hidden: bool,
    /// A folder that comes earlier.
    pub parent: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Tag {
    pub name: String,
    pub hidden: bool,
    pub folder: Option<usize>,
}

/// How a face looks. Tags and materials are by their place in the [`Model`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Look {
    pub tag: Option<usize>,
    pub hidden: bool,
    /// The paint on the side away from the material of the solid.
    pub outside: Option<usize>,
    pub inside: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Face {
    /// The outline and then the holes, as corners of the [`Shell`]. The outline runs
    /// counterclockwise seen from the side away from the material, and the holes the other way.
    pub loops: Vec<Vec<usize>>,
    /// Faces of one shell with the same number here lie in one plane, and others do not.
    pub plane: usize,
    pub look: Look,
    /// The file has the face the other way around.
    pub flipped: bool,
}

impl Face {
    /// The loops as the file has them.
    pub fn written(&self) -> Vec<Vec<usize>> {
        let mut loops = self.loops.clone();
        if self.flipped {
            loops.iter_mut().for_each(|around| around.reverse());
        }
        loops
    }

    pub fn front(&self) -> Option<usize> {
        if self.flipped {
            self.look.inside
        } else {
            self.look.outside
        }
    }

    pub fn back(&self) -> Option<usize> {
        if self.flipped {
            self.look.outside
        } else {
            self.look.inside
        }
    }

    /// Each side, with its lower corner first.
    fn sides(&self) -> BTreeSet<(usize, usize)> {
        let walk = |around: &Vec<usize>| {
            let next = around.iter().copied().cycle().skip(1);
            let sides = around.iter().copied().zip(next);
            sides.map(|(a, b)| (a.min(b), a.max(b))).collect::<Vec<_>>()
        };
        self.loops.iter().flat_map(walk).collect()
    }
}

/// Faces that hang together.
#[derive(Debug, Clone)]
pub struct Shell {
    pub corners: Vec<Point>,
    pub faces: Vec<Face>,
    pub closed: bool,
    /// What the shell encloses, if it is closed.
    pub volume: f64,
    /// The shell this one is a hollow in.
    pub holder: Option<usize>,
    /// It is a closed ring pulled straight up, with nothing hollow in it.
    pub pushed: bool,
}

impl Shell {
    /// Whether the fronts of an open shell clearly look out: none is the other way around, and the
    /// volume the faces bound is above zero from every point of the box around them.
    pub fn fronts_look_out(&self) -> bool {
        if self.faces.iter().any(|face| face.flipped) {
            return false;
        }
        let at = |corner: usize| self.corners[corner];
        let used = || {
            let loops = self.faces.iter().flat_map(|face| &face.loops);
            loops.flatten().map(|&corner| at(corner))
        };
        let end = |axis: usize, pick: fn(f64, f64) -> f64| {
            used().map(|point| point[axis]).reduce(pick).unwrap()
        };
        let low: Point = std::array::from_fn(|axis| end(axis, f64::min));
        let high: Point = std::array::from_fn(|axis| end(axis, f64::max));
        let from_middle = |corner: usize| -> Point {
            std::array::from_fn(|axis| at(corner)[axis] - (low[axis] + high[axis]) / 2.0)
        };
        // Six times the volume seen from the middle, and twice the area that nothing is across from.
        let (mut volume, mut left) = (0.0, [0.0; 3]);
        for around in self.faces.iter().flat_map(|face| &face.loops) {
            let first = from_middle(around[0]);
            for (&a, &b) in around.iter().zip(around.iter().cycle().skip(1)) {
                let (a, b) = (from_middle(a), from_middle(b));
                for axis in 0..3 {
                    let (next, last) = ((axis + 1) % 3, (axis + 2) % 3);
                    let area = a[next] * b[last] - a[last] * b[next];
                    volume += first[axis] * area;
                    left[axis] += area;
                }
            }
        }
        let most: f64 = (0..3)
            .map(|axis| (high[axis] - low[axis]) / 2.0 * left[axis].abs())
            .sum();
        volume > 1.1 * most
    }
}

/// A line of edges that no face uses. No two of them share a point.
#[derive(Debug, Clone)]
pub struct Line {
    /// The corners in order, without the first one again at the end of a closed line.
    pub points: Vec<Point>,
    pub closed: bool,
    pub tag: Option<usize>,
    pub hidden: bool,
}

impl Line {
    /// How many edges it has.
    pub fn sides(&self) -> usize {
        self.points.len() - usize::from(!self.closed)
    }
}

#[derive(Debug, Clone)]
pub struct Place {
    /// The part that is placed.
    pub part: usize,
    pub linear: Linear,
    pub to: Point,
    pub name: Option<String>,
    /// Placed as a group, not as a component.
    pub group: bool,
    pub tag: Option<usize>,
    pub paint: Option<usize>,
    pub hidden: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Definition {
    pub name: String,
    pub shells: Vec<Shell>,
    /// Every face as its shell and its place in there, in the order the file has them.
    pub order: Vec<(usize, usize)>,
    pub lines: Vec<Line>,
    pub places: Vec<Place>,
}

impl Definition {
    /// Whether it holds anything itself, beside what is placed in it.
    pub fn holds_any(&self) -> bool {
        !self.shells.is_empty() || !self.lines.is_empty()
    }

    /// The shells in the order of their first faces in the file.
    pub fn shells_in_order(&self) -> Vec<usize> {
        let mut seen = Vec::new();
        for &(shell, _) in &self.order {
            if !seen.contains(&shell) {
                seen.push(shell);
            }
        }
        seen
    }
}

#[derive(Debug, Clone)]
pub struct Model {
    pub materials: Vec<Material>,
    pub folders: Vec<Folder>,
    pub tags: Vec<Tag>,
    /// A part holds only parts that come earlier.
    pub parts: Vec<Definition>,
    pub root: Definition,
}

impl Model {
    pub fn paint(&self, material: Option<usize>) -> Option<Paint> {
        let Material { color, opacity } = self.materials[material?];
        let [red, green, blue] = color;
        let alpha = opacity.map_or(255.0, |opacity| (opacity * 255.0).round());
        Some([red, green, blue, alpha as u8])
    }

    pub fn tag_name(&self, tag: Option<usize>) -> Option<String> {
        tag.map(|tag| self.tags[tag].name.clone())
    }

    /// Whether a tag hides what has it, by itself or through a folder.
    pub fn hides(&self, tag: Option<usize>) -> bool {
        let Some(tag) = tag.map(|tag| &self.tags[tag]) else {
            return false;
        };
        let mut hidden = tag.hidden;
        let mut above = tag.folder;
        while let Some(folder) = above.map(|folder| self.folders[folder]) {
            hidden |= folder.hidden;
            above = folder.parent;
        }
        hidden
    }

    pub fn is_hidden(&self, face: &Face) -> bool {
        face.look.hidden || self.hides(face.look.tag)
    }

    /// Every placement with the one it is in, each before what is nested in it.
    pub fn placed(&self) -> Vec<(Option<usize>, &Place)> {
        fn walk<'a>(
            model: &'a Model,
            of: &'a Definition,
            above: Option<usize>,
            out: &mut Vec<(Option<usize>, &'a Place)>,
        ) {
            for place in &of.places {
                let index = out.len();
                out.push((above, place));
                walk(model, &model.parts[place.part], Some(index), out);
            }
        }
        let mut out = Vec::new();
        walk(self, &self.root, None, &mut out);
        out
    }

    /// Faces of the shell that stay after those in one plane that look the same are joined, one
    /// for each that is left.
    pub fn joined<'a>(&self, shell: &'a Shell) -> Vec<&'a Face> {
        let alike = |a: &Face, b: &Face| {
            let look = |face: &Face| {
                let sides = if shell.closed {
                    // The inside can't be seen, and the reader turns the faces outward.
                    (face.look.outside, None, false)
                } else {
                    (face.front(), face.back(), face.flipped)
                };
                (face.plane, face.look.tag, self.is_hidden(face), sides)
            };
            look(a) == look(b)
        };
        let sides: Vec<_> = shell.faces.iter().map(Face::sides).collect();
        let mut group: Vec<usize> = (0..shell.faces.len()).collect();
        for (i, a) in shell.faces.iter().enumerate() {
            for (j, b) in shell.faces.iter().enumerate().take(i) {
                if group[i] != group[j] && alike(a, b) && !sides[i].is_disjoint(&sides[j]) {
                    let (from, to) = (group[i], group[j]);
                    let moved = group.iter_mut().filter(|group| **group == from);
                    moved.for_each(|group| *group = to);
                }
            }
        }
        let different: BTreeSet<usize> = group.into_iter().collect();
        different
            .into_iter()
            .map(|index| &shell.faces[index])
            .collect()
    }

    pub fn random(seed: u64, wanted: Wanted) -> Model {
        let random = &mut Random::new(seed);
        let mut model = Model {
            materials: Vec::new(),
            folders: Vec::new(),
            tags: Vec::new(),
            parts: Vec::new(),
            root: Definition::default(),
        };
        if wanted.looks {
            model.add_looks(random);
        }
        let parts = if wanted.trees { 1 + random.below(4) } else { 1 };
        for index in 0..parts {
            // The first has nothing to hold but shapes.
            let empty = index > 0 && random.once_in(4);
            let most = if index == 0 { 0 } else { random.below(3) };
            let places = if empty { most.max(1) } else { most };
            let name = random.pick(&["Block", "Größe", "A part"]);
            let part = model.definition(random, wanted, !empty, places);
            model.parts.push(Definition {
                name: format!("{name} {index}"),
                ..part
            });
        }
        let loose = random.once_in(3);
        let places = if loose && random.once_in(2) {
            0
        } else if wanted.trees {
            1 + random.below(3)
        } else {
            1
        };
        model.root = model.definition(random, wanted, loose, places);
        model
    }

    fn add_looks(&mut self, random: &mut Random) {
        for _ in 0..1 + random.below(4) {
            self.materials.push(Material {
                // Few enough that two materials can have one color.
                color: random.pick(&[[200, 10, 20], [10, 200, 20], [10, 20, 200]]),
                opacity: random.pick(&[None, None, Some(0.25), Some(0.5), Some(0.75)]),
            });
        }
        for index in 0..random.below(5) {
            let inside = index > 0 && random.once_in(2);
            self.folders.push(Folder {
                hidden: random.once_in(3),
                parent: inside.then(|| random.below(index)),
            });
        }
        for index in 0..1 + random.below(5) {
            let inside = !self.folders.is_empty() && random.once_in(2);
            self.tags.push(Tag {
                name: format!("Tag{index}"),
                hidden: random.once_in(4),
                folder: inside.then(|| random.below(self.folders.len())),
            });
        }
    }

    /// A definition with or without shapes, and with this many of the parts there are so far.
    fn definition(
        &self,
        random: &mut Random,
        wanted: Wanted,
        shapes: bool,
        places: usize,
    ) -> Definition {
        let mut shells = if shapes {
            shells(random, wanted)
        } else {
            Vec::new()
        };
        if wanted.looks {
            shells
                .iter_mut()
                .for_each(|shell| self.paint_shell(random, shell));
        }
        let faces = shells.iter().enumerate();
        let mut order: Vec<_> = faces
            .flat_map(|(index, shell)| (0..shell.faces.len()).map(move |face| (index, face)))
            .collect();
        if random.once_in(2) {
            random.shuffle(&mut order);
        }
        // Without lines no number is drawn for them, so that the other models stay as they are.
        let lines = if wanted.lines {
            self.lines(random, &shells)
        } else {
            Vec::new()
        };
        Definition {
            name: String::new(),
            shells,
            order,
            lines,
            places: (0..places).map(|_| self.place(random, wanted)).collect(),
        }
    }

    /// Up to three lines. The first one may start at a corner of a shape.
    fn lines(&self, random: &mut Random, shells: &[Shell]) -> Vec<Line> {
        let mut out = Vec::new();
        for index in 0..random.below(4) {
            let closed = random.once_in(2);
            let least = if closed { 3 } else { 2 };
            let count = least + random.below(5);
            let mut points: Vec<Point> = (0..count)
                .map(|_| std::array::from_fn(|_| random.between(-300.0, 300.0)))
                .collect();
            if let Some(shell) = shells.first().filter(|_| index == 0) {
                if random.once_in(2) {
                    points[0] = shell.corners[random.below(shell.corners.len())];
                }
            }
            out.push(Line {
                points,
                closed,
                tag: Self::some(random, &self.tags),
                hidden: random.once_in(4),
            });
        }
        out
    }

    fn some<T>(random: &mut Random, of: &[T]) -> Option<usize> {
        (!of.is_empty() && random.once_in(2)).then(|| random.below(of.len()))
    }

    fn look(&self, random: &mut Random) -> Look {
        Look {
            tag: Self::some(random, &self.tags),
            hidden: random.once_in(4),
            outside: Self::some(random, &self.materials),
            inside: Self::some(random, &self.materials),
        }
    }

    /// One look for the whole shell, a look for each face, or one face that is different.
    fn paint_shell(&self, random: &mut Random, shell: &mut Shell) {
        let whole = self.look(random);
        shell.faces.iter_mut().for_each(|face| face.look = whole);
        match random.below(4) {
            0 => {
                for face in &mut shell.faces {
                    face.look = self.look(random);
                }
            }
            1 => {
                let one = random.below(shell.faces.len());
                shell.faces[one].look = self.look(random);
            }
            _ => {}
        }
    }

    /// Any of the parts there are so far, turned and moved, and stretched if there are trees.
    pub fn place(&self, random: &mut Random, wanted: Wanted) -> Place {
        let mut linear = rotation(random);
        if wanted.trees {
            let mut factor = || random.between(0.5, 2.5);
            let even = factor();
            let uneven = [factor(), factor(), factor()];
            let mut stretch = match random.below(4) {
                0 => [even; 3],
                1 => uneven,
                _ => [1.0; 3],
            };
            if random.once_in(4) {
                stretch[random.below(3)] *= -1.0;
            }
            linear = linear.map(|row| std::array::from_fn(|axis| row[axis] * stretch[axis]));
        }
        Place {
            part: random.below(self.parts.len()),
            linear,
            to: std::array::from_fn(|_| random.between(-1000.0, 1000.0)),
            name: random
                .once_in(2)
                .then(|| format!("Placed {}", random.below(100))),
            group: random.once_in(3),
            tag: Self::some(random, &self.tags),
            paint: Self::some(random, &self.materials),
            hidden: wanted.looks && random.once_in(5),
        }
    }
}

// ── shapes ──────────────────────────────────────────────────────────────

/// A turn about any axis, from four numbers that are not all small. One in four is none.
pub fn rotation(random: &mut Random) -> Linear {
    if random.once_in(4) {
        return IDENTITY;
    }
    loop {
        let [a, b, c, d]: [f64; 4] = std::array::from_fn(|_| random.between(-1.0, 1.0));
        let size = (a * a + b * b + c * c + d * d).sqrt();
        if size < 0.1 {
            continue;
        }
        let [a, b, c, d] = [a, b, c, d].map(|value| value / size);
        return [
            [
                1.0 - 2.0 * (c * c + d * d),
                2.0 * (b * c - a * d),
                2.0 * (b * d + a * c),
            ],
            [
                2.0 * (b * c + a * d),
                1.0 - 2.0 * (b * b + d * d),
                2.0 * (c * d - a * b),
            ],
            [
                2.0 * (b * d - a * c),
                2.0 * (c * d + a * b),
                1.0 - 2.0 * (b * b + c * c),
            ],
        ];
    }
}

pub fn apply(linear: &Linear, [x, y, z]: Point) -> Point {
    linear.map(|[a, b, c]| a * x + b * y + c * z)
}

/// Corners at even angles around `center`, each at its own distance from it. No three in a row are
/// nearly on one line, so that the walls on them stay apart.
pub fn star(random: &mut Random, center: [f64; 2], (near, far): (f64, f64)) -> Ring {
    let sides = random.pick(&[3, 4, 6, 8, 12, 24]);
    loop {
        let regular = random.once_in(3);
        let corner = |i: usize| {
            let (sin, cos) = TURN[i * TURN.len() / sides];
            let away = if regular {
                far
            } else {
                random.between(near, far)
            };
            [center[0] + away * cos, center[1] + away * sin]
        };
        let ring: Ring = (0..sides).map(corner).collect();
        let bends = |i: usize| {
            let [a, b, c] = [0, 1, 2].map(|k| ring[(i + k) % sides]);
            let (along, up) = (minus(c, a), minus(b, a));
            let length = (along[0] * along[0] + along[1] * along[1]).sqrt();
            (along[0] * up[1] - along[1] * up[0]).abs() > 0.01 * length
        };
        if (0..sides).all(bends) {
            return ring;
        }
    }
}

fn minus([a, b]: [f64; 2], [x, y]: [f64; 2]) -> [f64; 2] {
    [a - x, b - y]
}

/// The area inside a ring, below zero when it runs clockwise.
pub fn area(ring: &[[f64; 2]]) -> f64 {
    let next = ring.iter().cycle().skip(1);
    let pairs = ring.iter().zip(next);
    pairs.map(|(a, b)| a[0] * b[1] - a[1] * b[0]).sum::<f64>() / 2.0
}

/// A ring pulled up from `low` to `high`, where it is `taper` times as large about the origin.
struct Pulled {
    /// The outline and then the holes.
    rings: Vec<Ring>,
    /// A point from which the whole outline is in sight.
    center: [f64; 2],
    low: f64,
    high: f64,
    taper: f64,
}

impl Pulled {
    fn shell(&self) -> Shell {
        let flat: Ring = self.rings.concat();
        let count = flat.len();
        let level = |z: f64, scale: f64| {
            let at = flat.iter().map(move |&[x, y]| [x * scale, y * scale, z]);
            at.collect::<Vec<Point>>()
        };
        let corners = [level(self.low, 1.0), level(self.high, self.taper)].concat();
        let (mut bottom, mut top, mut walls) = (Vec::new(), Vec::new(), Vec::new());
        let mut first = 0;
        for ring in &self.rings {
            let low: Vec<usize> = (first..first + ring.len()).collect();
            let high: Vec<usize> = low.iter().map(|corner| corner + count).collect();
            for (i, &a) in low.iter().enumerate() {
                let b = low[(i + 1) % low.len()];
                // Around a hole the material is on the other side.
                let (a, b) = if first == 0 { (a, b) } else { (b, a) };
                walls.push(vec![a, b, b + count, a + count]);
            }
            let back = |ring: &[usize]| ring.iter().rev().copied().collect::<Vec<_>>();
            if first == 0 {
                bottom.push(back(&low));
                top.push(high);
            } else {
                bottom.push(low);
                top.push(back(&high));
            }
            first += ring.len();
        }
        let loops = [bottom, top].into_iter();
        let loops = loops.chain(walls.into_iter().map(|wall| vec![wall]));
        let faces = loops.enumerate().map(|(plane, loops)| Face {
            loops,
            plane,
            look: Look::default(),
            flipped: false,
        });
        let holes: f64 = self.rings[1..].iter().map(|ring| area(ring)).sum();
        let grown = 1.0 + self.taper + self.taper * self.taper;
        Shell {
            corners,
            faces: faces.collect(),
            closed: true,
            volume: (area(&self.rings[0]) - holes) * (self.high - self.low) * grown / 3.0,
            holder: None,
            pushed: self.taper == 1.0,
        }
    }

    /// The same with some walls cut from corner to corner, and an end cut into triangles around
    /// its center.
    fn cut_shell(&self, random: &mut Random) -> Shell {
        let mut shell = self.shell();
        let mut faces = Vec::new();
        for face in std::mem::take(&mut shell.faces) {
            let whole = face.loops.len() > 1 || !random.once_in(3);
            let around = &face.loops[0];
            let pieces: Vec<Vec<usize>> = if whole {
                Vec::new()
            } else if face.plane < 2 {
                let (z, scale) = [(self.low, 1.0), (self.high, self.taper)][face.plane];
                let middle = shell.corners.len();
                let [x, y] = self.center;
                shell.corners.push([x * scale, y * scale, z]);
                let next = around.iter().cycle().skip(1);
                let sides = around.iter().zip(next);
                sides.map(|(&a, &b)| vec![middle, a, b]).collect()
            } else {
                let &[a, b, c, d] = around.as_slice() else {
                    panic!("a wall has four corners");
                };
                vec![vec![a, b, c], vec![a, c, d]]
            };
            if pieces.is_empty() {
                faces.push(face);
                continue;
            }
            faces.extend(pieces.into_iter().map(|piece| Face {
                loops: vec![piece],
                ..face
            }));
        }
        shell.faces = faces;
        shell
    }
}

/// A solid, an open shell, or a solid with hollows, around the origin and within 60 mm of it.
fn shape(random: &mut Random, cuts: bool) -> Vec<Shell> {
    let taper = if random.once_in(3) {
        random.between(0.5, 0.95)
    } else {
        1.0
    };
    let hollow = random.once_in(4);
    let open = !hollow && random.once_in(4);
    let high = random.between(if hollow { 20.0 } else { 5.0 }, 40.0);
    let mut body = Pulled {
        rings: Vec::new(),
        center: [0.0; 2],
        low: 0.0,
        high,
        taper,
    };
    if !hollow && random.once_in(3) {
        let (x, y) = (random.between(5.0, 30.0), random.between(5.0, 30.0));
        body.rings = vec![vec![[0.0, 0.0], [x, 0.0], [x, y], [0.0, y]]];
        body.center = [x / 2.0, y / 2.0];
    } else {
        // Every point within 10 mm of the origin is inside.
        body.rings.push(star(random, [0.0; 2], (20.0, 30.0)));
        if !hollow && random.once_in(2) {
            let holes = 1 + random.below(3);
            let rings = (0..holes).map(|i| opening(random, i, holes));
            body.rings.extend(rings);
        }
    }
    let made = |random: &mut Random, pulled: &Pulled| {
        if cuts {
            pulled.cut_shell(random)
        } else {
            pulled.shell()
        }
    };
    let mut shells = vec![made(random, &body)];
    if open {
        let shell = &mut shells[0];
        let gone = random.below(shell.faces.len());
        shell.faces.remove(gone);
        (shell.closed, shell.volume, shell.pushed) = (false, 0.0, false);
    }
    if hollow {
        shells[0].pushed = false;
        let hollows = 1 + random.below(2);
        for index in 0..hollows {
            let ring = opening(random, index, hollows);
            let small = ring.into_iter().map(|p| p.map(|value| value * taper));
            let center = if hollows == 1 {
                [0.0; 2]
            } else {
                around(index, hollows).map(|value| value * taper)
            };
            let cavity = Pulled {
                rings: vec![small.collect()],
                center,
                low: 0.3 * high,
                high: 0.7 * high,
                taper: 1.0,
            };
            let mut shell = made(random, &cavity);
            // The material is around it, not in it.
            let loops = shell.faces.iter_mut().flat_map(|face| &mut face.loops);
            loops.for_each(|around| around.reverse());
            (shell.holder, shell.pushed) = (Some(0), false);
            shells.push(shell);
        }
        if hollows == 1 && random.once_in(2) {
            // A solid that floats in the hollow.
            let square = [0, 6, 12, 18].map(|i| [TURN[i].1 * taper, TURN[i].0 * taper]);
            let island = Pulled {
                rings: vec![square.to_vec()],
                center: [0.0; 2],
                low: 0.4 * high,
                high: 0.6 * high,
                taper: 1.0,
            };
            shells.push(made(random, &island));
        }
    }
    flip(random, &mut shells);
    shells
}

/// Where one of a few openings is.
fn around(index: usize, count: usize) -> [f64; 2] {
    let (sin, cos) = TURN[index * TURN.len() / count];
    [5.0 * cos, 5.0 * sin]
}

/// The ring of a hole or a hollow, one of `count`. They stay clear of each other, and within 9 mm
/// of the origin.
fn opening(random: &mut Random, index: usize, count: usize) -> Ring {
    if count == 1 {
        star(random, [0.0; 2], (3.0, 8.0))
    } else {
        star(random, around(index, count), (2.0, 3.5))
    }
}

/// Writes some faces the other way around. One face is always less than half of its shell, and a
/// file with more than that turned over has a hollow for a solid and a solid for a hollow. Only for
/// a shell by itself that makes no difference.
fn flip(random: &mut Random, shells: &mut [Shell]) {
    let alone = shells.len() == 1;
    for shell in shells {
        match random.below(4) {
            0 => {
                let one = random.below(shell.faces.len());
                let sides: usize = shell.faces.iter().map(|face| face.sides().len()).sum();
                // The reader still finds the outside of a large open shell with so few edges
                // turned, and `Shell::fronts_look_out` doesn't.
                if shell.closed || shell.faces[one].sides().len() * 33 > sides {
                    shell.faces[one].flipped = true;
                }
            }
            1 if alone => shell.faces.iter_mut().for_each(|face| face.flipped = true),
            2 if alone => {
                for face in &mut shell.faces {
                    face.flipped = random.once_in(3);
                }
            }
            _ => {}
        }
    }
}

/// Up to three shapes, each turned, in a row and clear of each other.
pub fn shells(random: &mut Random, wanted: Wanted) -> Vec<Shell> {
    let mut out: Vec<Shell> = Vec::new();
    for index in 0..1 + random.below(3) {
        let first = out.len();
        let scale = random.between(0.5, 4.0);
        let turn = rotation(random);
        let to = [
            500.0 * index as f64,
            random.between(-50.0, 50.0),
            random.between(-50.0, 50.0),
        ];
        for mut shell in shape(random, wanted.cuts) {
            for corner in &mut shell.corners {
                let turned = apply(&turn, corner.map(|value| value * scale));
                *corner = std::array::from_fn(|axis| turned[axis] + to[axis]);
            }
            shell.volume *= scale * scale * scale;
            shell.holder = shell.holder.map(|holder| first + holder);
            out.push(shell);
        }
    }
    out
}
