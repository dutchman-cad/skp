//! Says why each open body of some `.skp` files is open. Run it with
//! `cargo run --release --example why_open -- [--sew] [--cells] <file or folder>...`, or through
//! `tests/why_open.rs`. `--sew` joins pieces stored in separate groups first, so that what is left
//! are real gaps. `--cells` divides bodies with walls inside.
//!
//! Only the public API is used, so corners are matched by exact position, where the reader matches
//! the file's own edges. A body with nothing wrong by position is reported as "same place, not
//! shared": the file, or the parser, has two edges where the shape has one. Open bodies keep the
//! file's face directions, and neighboring faces in one plane are already joined.
//!
//! Each part is reported once, with locations in its own coordinates, in millimeters.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use dutchman_skp::{Body, Document, Face, Limits, OpenReason, Options, Point};

/// Corners this close, but not in one place, look like a join that was missed.
const NEAR: f64 = 0.1;

/// How far a corner may be from the middle of an edge and still be on it.
const ON_EDGE: f64 = 0.01;

/// As in the reader: the volume of a shell, beside its area times its size, below which it is flat.
const FLAT: f64 = 1e-9;

const EXAMPLES: usize = 3;

/// The reasons, the most telling first. The main reason of a body is the first it has.
const REASONS: [&str; 12] = [
    "edge also in another body",
    "near corners",
    "T-junction",
    "edge with three or more faces",
    "edge with one face",
    "edge twice in one face",
    "one-sided surface",
    "no volume",
    "face too thin or bent",
    "short edge",
    "same place, not shared",
    "same direction",
];
const OTHER_BODY: usize = 0;
const NEAR_CORNERS: usize = 1;
const T_JUNCTION: usize = 2;
const MANY_FACES: usize = 3;
const ONE_FACE: usize = 4;
const FACE_TWICE: usize = 5;
const ONE_SIDED: usize = 6;
const NO_VOLUME: usize = 7;
const NO_PLANE: usize = 8;
const SHORT_EDGE: usize = 9;
const NOT_SHARED: usize = 10;
/// Never the main reason: the reader turns faces around as needed.
const SAME_DIRECTION: usize = 11;

fn main() {
    let mut options = Options::default();
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut known = true;
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("--sew") => options.sew = true,
            Some("--cells") => options.cells = true,
            Some(other) if other.starts_with('-') => known = false,
            _ => paths.push(arg.into()),
        }
    }
    if paths.is_empty() || !known {
        eprintln!("usage: why_open [--sew] [--cells] <file or folder>...");
        std::process::exit(2);
    }
    report(&paths, &options);
}

/// Prints the open bodies of every file named, or found in a folder named.
pub fn report(paths: &[PathBuf], options: &Options) {
    let mut files = Vec::new();
    for path in paths {
        if path.is_dir() {
            collect(path, &mut files);
        } else {
            files.push(path.clone());
        }
    }
    files.sort();
    for file in &files {
        one_file(file, options);
    }
}

fn collect(folder: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        println!("{}: not read", folder.display());
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.is_dir() {
            collect(&path, files);
        } else if path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("skp"))
        {
            files.push(path);
        }
    }
}

#[derive(Default)]
struct Totals {
    bodies: usize,
    open: usize,
    open_placed: usize,
    with: [usize; REASONS.len()],
    main: [usize; REASONS.len()],
}

fn one_file(path: &Path, options: &Options) {
    let name = path.display();
    let read = std::fs::read(path)
        .map_err(|e| e.to_string())
        .and_then(|bytes| {
            dutchman_skp::read_with(&bytes, &Limits::default(), options).map_err(|e| e.to_string())
        });
    let doc: Document = match read {
        Ok(doc) => doc,
        Err(why) => return println!("SUMMARY {name}: refused: {why}"),
    };
    let mut placed = vec![0_usize; doc.parts.len()];
    for part in doc
        .root
        .into_iter()
        .chain(doc.instances.iter().map(|i| i.part))
    {
        placed[part] += 1;
    }
    if doc.sewn.pieces > 0 {
        let (pieces, bodies) = (doc.sewn.pieces, doc.sewn.bodies);
        println!("{name}: {pieces} pieces joined into {bodies} bodies");
    }
    let mut totals = Totals::default();
    for (part, placed) in doc.parts.iter().zip(placed) {
        totals.bodies += part.bodies.len();
        if part.bodies.iter().all(|body| body.closed) {
            continue;
        }
        let shape = Shape::new(&part.bodies);
        for (index, body) in part.bodies.iter().enumerate() {
            if body.closed {
                continue;
            }
            let found = shape.examine(index, body);
            totals.open += 1;
            totals.open_placed += placed;
            let mut counts = Vec::new();
            for (reason, &count) in found.count.iter().enumerate() {
                if count > 0 {
                    totals.with[reason] += 1;
                    counts.push(format!("{} {count}", REASONS[reason]));
                }
            }
            if let Some(main) = found.count.iter().position(|&count| count > 0) {
                totals.main[main] += 1;
            }
            println!(
                "{name}: part {:?} body {index} ({} faces): {}",
                part.name,
                body.faces.len(),
                counts.join(", ")
            );
            for (reason, text) in found.examples() {
                println!("    {}: {text}", REASONS[reason]);
            }
        }
    }
    let list = |counts: &[usize]| {
        let each = REASONS.iter().zip(counts).filter(|&(_, &count)| count > 0);
        let each: Vec<_> = each
            .map(|(reason, count)| format!("{reason} {count}"))
            .collect();
        each.join(", ")
    };
    let most = (0..REASONS.len())
        .rev()
        .filter(|&reason| totals.main[reason] > 0)
        .max_by_key(|&reason| totals.main[reason])
        .map_or("none", |reason| REASONS[reason]);
    println!(
        "SUMMARY {name}: {} of {} bodies open ({} placed); most common: {most}; \
         main reason: [{}]; bodies with: [{}]",
        totals.open,
        totals.bodies,
        totals.open_placed,
        list(&totals.main),
        list(&totals.with),
    );
}

/// An edge by its two corners, the lower number first.
type Ends = (usize, usize);

/// The faces that walk an edge, each with whether it goes from the lower corner to the higher.
type Edges = BTreeMap<Ends, Vec<(usize, bool)>>;

/// The corners and edges of every body of one part.
struct Shape {
    corners: Vec<Point>,
    /// A body and face with each corner, and whether there are others.
    owner: Vec<(usize, usize, bool)>,
    bodies: Vec<Edges>,
    /// How many bodies have each edge.
    shared: HashMap<Ends, usize>,
    /// Corners by the cell of side [`NEAR`] they are in.
    cells: HashMap<[i64; 3], Vec<usize>>,
    /// Corners in order along each axis.
    sorted: [Vec<usize>; 3],
}

impl Shape {
    fn new(bodies: &[Body]) -> Shape {
        let mut shape = Shape {
            corners: Vec::new(),
            owner: Vec::new(),
            bodies: Vec::new(),
            shared: HashMap::new(),
            cells: HashMap::new(),
            sorted: Default::default(),
        };
        let mut known: HashMap<[u64; 3], usize> = HashMap::new();
        for (body_index, body) in bodies.iter().enumerate() {
            let mut edges = Edges::new();
            for (face_index, face) in body.all_faces().enumerate() {
                for points in loops(face) {
                    let around: Vec<usize> = points
                        .iter()
                        .map(|&point| {
                            // Adding zero makes -0.0 and 0.0 one place.
                            let key = point.map(|value| (value + 0.0).to_bits());
                            let next = shape.corners.len();
                            let id = *known.entry(key).or_insert(next);
                            if id == next {
                                shape.corners.push(point);
                                shape.owner.push((body_index, face_index, false));
                                shape.cells.entry(cell(point)).or_default().push(id);
                            } else if (shape.owner[id].0, shape.owner[id].1)
                                != (body_index, face_index)
                            {
                                shape.owner[id].2 = true;
                            }
                            id
                        })
                        .collect();
                    for (&a, &b) in around.iter().zip(around.iter().cycle().skip(1)) {
                        if a != b {
                            let users = edges.entry((a.min(b), a.max(b))).or_default();
                            users.push((face_index, a < b));
                        }
                    }
                }
            }
            for &ends in edges.keys() {
                *shape.shared.entry(ends).or_default() += 1;
            }
            shape.bodies.push(edges);
        }
        for (axis, sorted) in shape.sorted.iter_mut().enumerate() {
            let corners = &shape.corners;
            *sorted = (0..corners.len()).collect();
            sorted.sort_by(|&a, &b| corners[a][axis].total_cmp(&corners[b][axis]));
        }
        shape
    }

    fn examine(&self, index: usize, body: &Body) -> Found {
        let mut found = Found::default();
        let edges = &self.bodies[index];
        let at = |corner: usize| place(self.corners[corner]);
        let line = |(a, b): Ends| format!("{} to {}", at(a), at(b));
        let mut neighbors = vec![Vec::new(); body.faces.len()];
        let mut unpaired = Vec::new();
        let mut paired = true;
        for (&ends, users) in edges {
            match users.as_slice() {
                [(a, one), (b, other)] if a != b => {
                    if one == other {
                        found.add(SAME_DIRECTION, || line(ends));
                    }
                    neighbors[*a].push((*b, one == other));
                    neighbors[*b].push((*a, one == other));
                    continue;
                }
                [_] => found.add(ONE_FACE, || line(ends)),
                [_, _] => found.add(FACE_TWICE, || line(ends)),
                _ => found.add(MANY_FACES, || {
                    format!("{} faces, {}", users.len(), line(ends))
                }),
            }
            paired = false;
            if users.len() < 3 {
                unpaired.push((ends, users[0].0));
            }
        }
        let mut seen: HashSet<Ends> = HashSet::new();
        for &(ends, face) in &unpaired {
            if self.shared[&ends] > 1 {
                found.add(OTHER_BODY, || line(ends));
            }
            for corner in [ends.0, ends.1] {
                for (other, distance) in self.near(corner) {
                    let pair = (corner.min(other), corner.max(other));
                    // A short edge of the model is not a missed join.
                    if !self.shared.contains_key(&pair) && seen.insert(pair) {
                        found.add(NEAR_CORNERS, || {
                            format!("{distance:.3e} mm between {} and {}", at(corner), at(other))
                        });
                    }
                }
            }
            if let Some(corner) = self.on_middle(ends, index, face) {
                found.add(T_JUNCTION, || {
                    format!("corner {} on edge {}", at(corner), line(ends))
                });
            }
        }
        if paired {
            let whole = || format!("body with a corner at {}", place(body.faces[0].outer[0]));
            let reason = body.open.map(|open| open.reason);
            match turns(&neighbors) {
                _ if matches!(reason, Some(OpenReason::ThinFace | OpenReason::BentFace)) => {
                    found.add(NO_PLANE, whole)
                }
                _ if reason == Some(OpenReason::ShortEdge) => found.add(SHORT_EDGE, whole),
                None => found.add(ONE_SIDED, whole),
                Some(flips) if flat(&body.faces, &flips) => found.add(NO_VOLUME, whole),
                Some(_) => found.add(NOT_SHARED, whole),
            }
        }
        found
    }

    /// Other corners within [`NEAR`], with their distance.
    fn near(&self, corner: usize) -> Vec<(usize, f64)> {
        let point = self.corners[corner];
        let [x, y, z] = cell(point);
        let mut out = Vec::new();
        for step in 0..27_i64 {
            let key = [
                x.saturating_add(step % 3 - 1),
                y.saturating_add(step / 3 % 3 - 1),
                z.saturating_add(step / 9 - 1),
            ];
            for &other in self.cells.get(&key).into_iter().flatten() {
                let distance = length(minus(self.corners[other], point));
                if other != corner && distance <= NEAR {
                    out.push((other, distance));
                }
            }
        }
        out
    }

    /// A corner of another face on the middle of an edge of `face` in body `body`.
    fn on_middle(&self, (a, b): Ends, body: usize, face: usize) -> Option<usize> {
        let (from, to) = (self.corners[a], self.corners[b]);
        let along = minus(to, from);
        let size = length(along);
        if size <= 2.0 * ON_EDGE {
            return None;
        }
        // Look through the corners in the edge's range along the axis that holds the fewest.
        let range = |axis: usize| {
            let low = from[axis].min(to[axis]) - ON_EDGE;
            let high = from[axis].max(to[axis]) + ON_EDGE;
            let sorted = &self.sorted[axis];
            let start = sorted.partition_point(|&i| self.corners[i][axis] < low);
            let end = sorted.partition_point(|&i| self.corners[i][axis] <= high);
            &sorted[start..end]
        };
        let fewest = [range(0), range(1), range(2)]
            .into_iter()
            .min_by_key(|corners| corners.len())?;
        fewest.iter().copied().find(|&corner| {
            let (owner_body, owner_face, others) = self.owner[corner];
            if corner == a || corner == b || (!others && (owner_body, owner_face) == (body, face)) {
                return false;
            }
            let offset = minus(self.corners[corner], from);
            let t = dot(offset, along) / (size * size);
            let off = [0, 1, 2].map(|i| offset[i] - t * along[i]);
            t * size > ON_EDGE && (1.0 - t) * size > ON_EDGE && length(off) <= ON_EDGE
        })
    }
}

/// How often each reason was found in one body, with the first few places.
#[derive(Default)]
struct Found {
    count: [usize; REASONS.len()],
    places: [Vec<String>; REASONS.len()],
}

impl Found {
    fn add(&mut self, reason: usize, text: impl FnOnce() -> String) {
        self.count[reason] += 1;
        if self.places[reason].len() < EXAMPLES {
            self.places[reason].push(text());
        }
    }

    /// One of each reason first, then more of the same.
    fn examples(&self) -> impl Iterator<Item = (usize, &String)> {
        (0..EXAMPLES)
            .flat_map(move |round| {
                let places = self.places.iter().enumerate();
                places.filter_map(move |(reason, list)| Some((reason, list.get(round)?)))
            })
            .take(EXAMPLES)
    }
}

/// Which faces to flip so that all face one side, or nothing for a one-sided surface.
fn turns(neighbors: &[Vec<(usize, bool)>]) -> Option<Vec<bool>> {
    let mut turned: Vec<Option<bool>> = vec![None; neighbors.len()];
    for first in 0..neighbors.len() {
        if turned[first].is_some() {
            continue;
        }
        turned[first] = Some(false);
        let mut queue = vec![(first, false)];
        while let Some((face, flip)) = queue.pop() {
            for &(next, opposed) in &neighbors[face] {
                let wanted = flip != opposed;
                match turned[next] {
                    Some(have) if have != wanted => return None,
                    Some(_) => {}
                    None => {
                        turned[next] = Some(wanted);
                        queue.push((next, wanted));
                    }
                }
            }
        }
    }
    Some(turned.into_iter().map(|flip| flip == Some(true)).collect())
}

/// Whether the shell encloses no volume, measured as the reader does.
fn flat(faces: &[Face], flips: &[bool]) -> bool {
    let Some(&base) = faces.first().and_then(|face| face.outer.first()) else {
        return true;
    };
    let (mut volume, mut size) = (0.0, 0.0);
    for (face, &flip) in faces.iter().zip(flips) {
        let sign = if flip { -1.0 } else { 1.0 };
        for points in loops(face) {
            let Some(&first) = points.first() else {
                continue;
            };
            let mut area = [0.0; 3];
            for pair in points.windows(2) {
                let (a, b) = (minus(pair[0], first), minus(pair[1], first));
                let cross = [
                    a[1] * b[2] - a[2] * b[1],
                    a[2] * b[0] - a[0] * b[2],
                    a[0] * b[1] - a[1] * b[0],
                ];
                area = [0, 1, 2].map(|i| area[i] + cross[i] / 2.0);
            }
            let from_base = minus(first, base);
            volume += sign * dot(area, from_base) / 3.0;
            size += length(area) * length(from_base);
        }
    }
    f64::abs(volume) <= size * FLAT
}

fn loops(face: &Face) -> impl Iterator<Item = &Vec<Point>> {
    std::iter::once(&face.outer).chain(&face.holes)
}

fn cell(point: Point) -> [i64; 3] {
    point.map(|value| (value / NEAR).floor() as i64)
}

fn place([x, y, z]: Point) -> String {
    format!("({x:.4}, {y:.4}, {z:.4})")
}

fn minus([a, b, c]: Point, [x, y, z]: Point) -> Point {
    [a - x, b - y, c - z]
}

fn dot([a, b, c]: Point, [x, y, z]: Point) -> f64 {
    a * x + b * y + c * z
}

fn length(p: Point) -> f64 {
    dot(p, p).sqrt()
}
