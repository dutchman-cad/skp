//! What `Options` adds to a document, and how to use it: the code that `docs/options.md` explains.
//! Run it with `cargo run -q --release --example options -- <file.skp>`. With the name of an
//! attribute set and of an attribute after the file, it also counts the parts that have it.
//!
//! It prints counts and sizes only, and no names from the file.

use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

use dutchman_skp::{
    read_with, AttributeSet, Body, Cone, Cylinder, Document, Limits, Options, Outline, Point,
    Scene, Slabs, Turned, Value, Wire,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let (file, attribute) = match args.as_slice() {
        [file] => (file, None),
        [file, set, name] => (file, Some((set.to_string_lossy(), name.to_string_lossy()))),
        _ => return Err("usage: options <file.skp> [<attribute set> <attribute>]".into()),
    };
    let options = Options {
        cylinders: true,
        slabs: true,
        wires: true,
        attributes: attribute.is_some(),
        ..Options::default()
    };
    let limits = Limits::default();
    let doc = read_with(&std::fs::read(file)?, &limits, &options)?;
    // No placement scales any more, so what is round in a part is round in the model.
    let doc = doc.with_rigid_placements(&limits)?;

    print_bodies(&doc);
    print_wires(&doc);
    print_scenes(&doc);
    if let Some((set, name)) = attribute {
        let has = |sets: &[AttributeSet]| find(sets, &set, &name).is_some();
        let count = doc.parts.iter().filter(|part| has(&part.attributes));
        println!("Parts with that attribute: {}", count.count());
    }
    Ok(())
}

// ── paths ───────────────────────────────────────────────────────────────

/// A line of straight and round pieces. A closed one ends where it starts.
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub start: Point,
    pub pieces: Vec<Piece>,
}

/// One piece, from the end of the one before it. It is straight when it has no arc.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Piece {
    pub to: Point,
    pub arc: Option<Arc>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arc {
    pub center: Point,
    pub axis: Point,
    /// In radians, above zero when it is counterclockwise about the axis.
    pub sweep: f64,
}

/// An arc that stands for some straight sides in a row, from the corner `first` on.
struct Bend {
    first: usize,
    sides: usize,
    arc: Arc,
}

/// Puts the arcs in place of their sides.
fn path(points: &[Point], closed: bool, bends: &[Bend]) -> Option<Path> {
    let count = points.len();
    let sides = count.checked_sub(usize::from(!closed))?;
    // An arc can go on past the end of a closed ring, so we start where one starts.
    let bend = bends.first().filter(|_| closed);
    let first = bend.map_or(0, |bend| bend.first);
    let start = *points.get(first)?;
    let bends: HashMap<usize, &Bend> = bends.iter().map(|bend| (bend.first, bend)).collect();
    let mut pieces = Vec::new();
    let mut at = first;
    while at < first + sides {
        let bend = bends.get(&(at % count));
        at += bend.map_or(1, |bend| bend.sides);
        pieces.push(Piece {
            to: points[at % count],
            arc: bend.map(|bend| bend.arc),
        });
    }
    Some(Path { start, pieces })
}

/// How long a path is, along its arcs.
pub fn path_length(path: &Path) -> f64 {
    let mut from = path.start;
    let mut sum = 0.0;
    for piece in &path.pieces {
        sum += match piece.arc {
            Some(arc) => length(minus(from, arc.center)) * arc.sweep.abs(),
            None => length(minus(piece.to, from)),
        };
        from = piece.to;
    }
    sum
}

/// The area in a closed path that is flat across `axis`. It is below zero when the path runs
/// clockwise about the axis, as holes do.
pub fn path_area(path: &Path, axis: Point) -> f64 {
    let mut from = path.start;
    let mut sum = 0.0;
    for piece in &path.pieces {
        let (a, b) = (minus(from, path.start), minus(piece.to, path.start));
        sum += dot(cross(a, b), axis) / 2.0;
        if let Some(arc) = piece.arc {
            // The sliver between the arc and the straight line between its ends.
            let radius = length(minus(from, arc.center));
            let sweep = arc.sweep * dot(arc.axis, axis).signum();
            sum += radius * radius * (sweep - sweep.sin()) / 2.0;
        }
        from = piece.to;
    }
    sum
}

// ── slabs ───────────────────────────────────────────────────────────────

/// The outer path of an outline, and then those of its holes.
pub fn outline_paths(outline: &Outline, axis: Point) -> Option<Vec<Path>> {
    let rings = std::iter::once(&outline.outer).chain(&outline.holes);
    let mut rings: Vec<(&[Point], Vec<Bend>)> =
        rings.map(|ring| (ring.as_slice(), Vec::new())).collect();
    for arc in &outline.arcs {
        rings.get_mut(arc.ring)?.1.push(Bend {
            first: arc.first,
            // A full circle has a side back to its first corner.
            sides: arc.count - usize::from(arc.sweep.abs() < TAU),
            arc: Arc {
                center: arc.center,
                axis,
                sweep: arc.sweep,
            },
        });
    }
    let paths = rings.iter().map(|(ring, bends)| path(ring, true, bends));
    paths.collect()
}

/// The volume when every outline is pushed from the bottom of its level to the top.
pub fn slabs_volume(slabs: &Slabs) -> Option<f64> {
    let mut volume = 0.0;
    for level in &slabs.levels {
        for outline in &level.outlines {
            let paths = outline_paths(outline, slabs.axis)?;
            let area: f64 = paths.iter().map(|path| path_area(path, slabs.axis)).sum();
            volume += area * (level.to - level.from);
        }
    }
    Some(volume)
}

// ── round surfaces ──────────────────────────────────────────────────────

/// Round surfaces of one body that can all be used together.
pub struct Rounds<'a> {
    pub cylinders: Vec<&'a Cylinder>,
    pub cones: Vec<&'a Cone>,
    pub turned: &'a [Turned],
}

/// All round surfaces of a body, but those that share a rim with one that stays faceted.
pub fn rounds(body: &Body) -> Rounds<'_> {
    let mut cylinders: Vec<&Cylinder> = body.cylinders.iter().collect();
    let mut cones: Vec<&Cone> = body.cones.iter().collect();
    // One that is left out can take the next one with it, so this goes on until none is.
    loop {
        let before = cylinders.len() + cones.len();
        let mut found: HashMap<Vec<Place>, usize> = HashMap::new();
        let ends = cylinders.iter().map(|cylinder| &cylinder.rims);
        for rim in ends.chain(cones.iter().map(|cone| &cone.rims)).flatten() {
            *found.entry(corners(rim)).or_default() += 1;
        }
        let met = |rims: &[Vec<Point>; 2], shared: [bool; 2]| {
            let mut ends = rims.iter().zip(shared);
            ends.all(|(rim, shared)| !shared || found[&corners(rim)] > 1)
        };
        cylinders.retain(|cylinder| met(&cylinder.rims, cylinder.shared));
        cones.retain(|cone| met(&cone.rims, cone.shared));
        if cylinders.len() + cones.len() == before {
            break;
        }
    }
    Rounds {
        cylinders,
        cones,
        turned: &body.turned,
    }
}

/// The faces that are left once the round surfaces take the place of theirs: for each, its outer
/// path and those of its holes, with the arcs where it meets a round surface.
pub fn flat_faces(body: &Body, rounds: &Rounds) -> Option<Vec<Vec<Path>>> {
    let beside = rounds.turned.iter().flat_map(|turned| &turned.beside);
    let cylinders = || rounds.cylinders.iter().copied().chain(beside.clone());
    let beside_cones = rounds.turned.iter().flat_map(|turned| &turned.beside_cones);
    let cones = || rounds.cones.iter().copied().chain(beside_cones.clone());
    let mut replaced: HashSet<usize> = HashSet::new();
    replaced.extend(cylinders().flat_map(|cylinder| &cylinder.faces));
    replaced.extend(cones().flat_map(|cone| &cone.faces));
    replaced.extend(rounds.turned.iter().flat_map(|turned| &turned.faces));

    let mut arcs = Arcs::default();
    for cylinder in cylinders() {
        for (rim, center) in cylinder.rims.iter().zip(cylinder.centers) {
            arcs.add(rim, center, cylinder.axis, is_full(cylinder.sweep));
        }
    }
    for cone in cones() {
        for (rim, center) in cone.rims.iter().zip(cone.centers) {
            arcs.add(rim, center, cone.axis, is_full(cone.sweep));
        }
    }
    for turned in rounds.turned {
        arcs.add_turned(turned);
    }

    let kept = body.all_faces().enumerate();
    let kept = kept.filter(|(index, _)| !replaced.contains(index));
    let paths = kept.map(|(_, face)| {
        let rings = std::iter::once(&face.outer).chain(&face.holes);
        rings
            .map(|ring| arcs.path(ring))
            .collect::<Option<Vec<Path>>>()
    });
    paths.collect()
}

/// A point to look up. Neighboring faces have exactly the same corners.
type Place = [u64; 3];

fn place(point: Point) -> Place {
    // Adding zero makes one zero of the two there are.
    point.map(|value| (value + 0.0).to_bits())
}

fn corners(rim: &[Point]) -> Vec<Place> {
    let mut corners: Vec<Place> = rim.iter().copied().map(place).collect();
    corners.sort_unstable();
    corners
}

fn is_full(sweep: f64) -> bool {
    sweep > TAU - 1e-6
}

/// The arc for each straight side along a round surface, from one corner to the next.
#[derive(Default)]
struct Arcs(HashMap<[Place; 2], Arc>);

impl Arcs {
    /// Adds the sides along points on one circle. The last point joins the first when it is full.
    fn add(&mut self, points: &[Point], center: Point, axis: Point, full: bool) {
        let ends = points.last().zip(points.first());
        let last = ends.filter(|_| full && points.len() > 2);
        let sides = points.windows(2).map(|side| (side[0], side[1]));
        for (a, b) in sides.chain(last.map(|(&a, &b)| (a, b))) {
            let (p, q) = (minus(a, center), minus(b, center));
            let sweep = dot(cross(p, q), axis).atan2(dot(p, q));
            let arc = |sweep| Arc {
                center,
                axis,
                sweep,
            };
            self.0.insert([place(a), place(b)], arc(sweep));
            self.0.insert([place(b), place(a)], arc(-sweep));
        }
    }

    fn add_turned(&mut self, turned: &Turned) {
        let (axis, start) = (turned.axis, turned.start);
        let along = |by: f64, to: Point| -> Point {
            std::array::from_fn(|i| turned.center[i] + by * to[i])
        };
        for rim in &turned.rims {
            let Some(&first) = rim.first() else { continue };
            let height = dot(minus(first, turned.center), axis);
            self.add(rim, along(height, axis), axis, is_full(turned.sweep));
        }
        if is_full(turned.sweep) {
            return;
        }
        // At both ends of the sweep, the profile is an arc in a plane with the axis.
        let (sin, cos) = turned.sweep.sin_cos();
        let side = cross(axis, start);
        let end: Point = std::array::from_fn(|i| start[i] * cos + side[i] * sin);
        let firsts = turned.rims.iter().filter_map(|rim| rim.first().copied());
        let lasts = turned.rims.iter().filter_map(|rim| rim.last().copied());
        for (away, points) in [
            (start, firsts.collect::<Vec<_>>()),
            (end, lasts.collect::<Vec<_>>()),
        ] {
            let center = along(turned.ring_radius, away);
            let full = is_full(turned.profile_sweep);
            self.add(&points, center, cross(away, axis), full);
        }
    }

    /// The outline of a flat face, with an arc in place of each side that has one.
    fn path(&self, ring: &[Point]) -> Option<Path> {
        let next = ring.iter().cycle().skip(1);
        let pieces = ring.iter().zip(next).map(|(&from, &to)| Piece {
            to,
            arc: self.0.get(&[place(from), place(to)]).copied(),
        });
        Some(Path {
            start: *ring.first()?,
            pieces: pieces.collect(),
        })
    }
}

/// For each body, the first that fits: outlines to push, or flat faces and round surfaces.
fn print_bodies(doc: &Document) {
    let (mut pushed, mut levels, mut volume) = (0, 0, 0.0);
    let (mut others, mut flat, mut round, mut faceted) = (0, 0, 0, 0);
    for body in doc.parts.iter().flat_map(|part| &part.bodies) {
        if let Some(slabs) = &body.slabs {
            if let Some(found) = slabs_volume(slabs) {
                pushed += 1;
                levels += slabs.levels.len();
                volume += found;
                continue;
            }
        }
        let rounds = rounds(body);
        others += 1;
        flat += flat_faces(body, &rounds).map_or(0, |faces| faces.len());
        let used = rounds.cylinders.len() + rounds.cones.len();
        round += used;
        for turned in rounds.turned {
            round += 1 + turned.beside.len() + turned.beside_cones.len();
        }
        faceted += body.cylinders.len() + body.cones.len() - used;
    }
    println!("Bodies to push: {pushed}, in {levels} levels, of {volume:.2} cubic mm");
    println!("Other bodies: {others}, with {flat} flat faces and {round} round surfaces");
    println!("Round surfaces left faceted, as one beside them is: {faceted}");
}

// ── drawn lines ─────────────────────────────────────────────────────────

pub fn wire_path(wire: &Wire) -> Option<Path> {
    let bends = wire.arcs.iter().map(|arc| Bend {
        first: arc.segments.start,
        sides: arc.segments.len(),
        arc: Arc {
            center: arc.center,
            axis: arc.axis,
            sweep: arc.sweep,
        },
    });
    path(&wire.points, wire.closed, &bends.collect::<Vec<_>>())
}

fn print_wires(doc: &Document) {
    let wires = doc.parts.iter().flat_map(|part| &part.wires);
    let shown = wires.filter(|wire| !wire.hidden);
    let paths: Vec<Path> = shown.filter_map(wire_path).collect();
    let length: f64 = paths.iter().map(path_length).sum();
    println!("Drawn lines: {}, {length:.2} mm long", paths.len());
}

// ── scenes ──────────────────────────────────────────────────────────────

/// Whether each placement is out of sight in a scene, in the order of `Document::instances`. `None`
/// when the scene does not save what is hidden, so that it leaves everything as it is.
pub fn out_of_sight(doc: &Document, scene: &Scene) -> Option<Vec<bool>> {
    let tags = scene.hidden_tags.as_ref()?;
    let tags: HashSet<&str> = tags.iter().map(String::as_str).collect();
    let own = scene.hidden_instances.as_ref()?;
    let mut out: Vec<bool> = Vec::with_capacity(doc.instances.len());
    for (index, instance) in doc.instances.iter().enumerate() {
        let above = instance.parent.is_some_and(|parent| out[parent]);
        let itself = own.binary_search(&index).is_ok();
        let by_tag = hides_tag(&tags, instance.layer.as_deref());
        out.push(above || itself || by_tag);
    }
    Some(out)
}

/// Whether a scene hides what has this tag, or what has none.
fn hides_tag(hidden: &HashSet<&str>, tag: Option<&str>) -> bool {
    match tag {
        Some(tag) => hidden.contains(tag),
        None => hidden.contains("Layer0") || hidden.contains("Untagged"),
    }
}

fn print_scenes(doc: &Document) {
    println!("Scenes: {}", doc.scenes.len());
    for scene in &doc.scenes {
        match out_of_sight(doc, scene) {
            Some(out) => {
                let hidden = out.iter().filter(|hidden| **hidden).count();
                println!("  {hidden} of {} placements out of sight", out.len());
            }
            None => println!("  hides and shows nothing"),
        }
    }
}

// ── attributes ──────────────────────────────────────────────────────────

/// The value of one attribute.
pub fn find<'a>(sets: &'a [AttributeSet], set: &str, name: &str) -> Option<&'a Value> {
    let set = sets.iter().find(|found| found.name == set)?;
    let mut values = set.values.iter();
    values.find(|(own, _)| own == name).map(|(_, value)| value)
}

// ── vectors ─────────────────────────────────────────────────────────────

fn minus(a: Point, b: Point) -> Point {
    std::array::from_fn(|axis| a[axis] - b[axis])
}

fn cross([a, b, c]: Point, [x, y, z]: Point) -> Point {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}

fn dot([a, b, c]: Point, [x, y, z]: Point) -> f64 {
    a * x + b * y + c * z
}

fn length(p: Point) -> f64 {
    dot(p, p).sqrt()
}
