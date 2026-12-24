//! From a `.skp` file to triangles and to solids: the code that `docs/using.md` explains. Run it
//! with `cargo run -q --release --example using -- <file.skp>`.
//!
//! It prints counts and sizes only, and no names from the file.

use std::collections::BTreeMap;

use dutchman_skp::{read, Body, Document, Error, Face, Limits, Point, Unit};

pub type Matrix = [f64; 16];
pub type Color = [u8; 4];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let (Some(file), None) = (args.next(), args.next()) else {
        return Err("usage: using <file.skp>".into());
    };
    let limits = Limits::default();
    let doc = read(&std::fs::read(file)?, &limits)?;
    print_triangles(&doc);
    print_solids(&doc, &limits)?;
    Ok(())
}

// ── placements ──────────────────────────────────────────────────────────

/// What a placement hands down to its part and to everything nested in it.
#[derive(Clone, Copy)]
pub struct Place {
    /// From the part's own coordinates to those of the model.
    pub matrix: Matrix,
    pub hidden: bool,
    pub color: Option<Color>,
}

const MODEL_ROOT: Place = Place {
    matrix: [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ],
    hidden: false,
    color: None,
};

/// The place of each instance, in their order. A parent always comes before what is nested in it.
pub fn places(doc: &Document) -> Vec<Place> {
    let mut places: Vec<Place> = Vec::with_capacity(doc.instances.len());
    for instance in &doc.instances {
        let above = instance.parent.map_or(MODEL_ROOT, |parent| places[parent]);
        places.push(Place {
            matrix: multiply(&above.matrix, &instance.transform),
            hidden: above.hidden || instance.hidden,
            // The paint nearest to the face counts.
            color: instance.color.or(above.color),
        });
    }
    places
}

/// Both are column-major, and `b` is applied first.
fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|i| {
        let (row, column) = (i % 4, i / 4 * 4);
        (0..4).map(|k| a[row + 4 * k] * b[column + k]).sum()
    })
}

pub fn apply(m: &Matrix, [x, y, z]: Point) -> Point {
    std::array::from_fn(|axis| {
        let turned = m[axis] * x + m[axis + 4] * y + m[axis + 8] * z;
        turned + m[axis + 12]
    })
}

/// Whether a placement mirrors its part, which turns every loop the other way around.
pub fn mirrors(m: &Matrix) -> bool {
    let [a, b, c, _, d, e, f, _, g, h, i, ..] = *m;
    dot(cross([a, b, c], [d, e, f]), [g, h, i]) < 0.0
}

// ── triangles ───────────────────────────────────────────────────────────

pub struct Triangle {
    pub corners: [Point; 3],
    pub color: Option<Color>,
}

/// The triangles of one part that show, and how many of its faces could not be cut into any.
pub fn part_triangles(bodies: &[Body]) -> (Vec<Triangle>, usize) {
    let (mut triangles, mut failed) = (Vec::new(), 0);
    for body in bodies {
        let hollows = body.cavities.iter().map(|c| (c.hidden, &c.faces));
        let shells = std::iter::once((body.hidden, &body.faces)).chain(hollows);
        for face in shells.filter(|shell| !shell.0).flat_map(|shell| shell.1) {
            match triangulate(face) {
                Some(cut) => triangles.extend(cut.into_iter().map(|corners| Triangle {
                    corners,
                    color: face.color,
                })),
                None => failed += 1,
            }
        }
    }
    (triangles, failed)
}

/// Every triangle that shows, in the model's coordinates.
fn print_triangles(doc: &Document) {
    // Each part is cut once, however often it is placed.
    let parts = doc.parts.iter().map(|part| part_triangles(&part.bodies));
    let parts: Vec<_> = parts.collect();
    let loose = doc.root.map(|part| (part, MODEL_ROOT));
    let placed = doc.instances.iter().map(|i| i.part).zip(places(doc));

    let mut colors: BTreeMap<Option<Color>, usize> = BTreeMap::new();
    let mut area = 0.0;
    for (part, place) in loose.into_iter().chain(placed) {
        if place.hidden {
            continue;
        }
        for triangle in &parts[part].0 {
            let [a, mut b, mut c] = triangle.corners.map(|p| apply(&place.matrix, p));
            if mirrors(&place.matrix) {
                std::mem::swap(&mut b, &mut c);
            }
            // Here a caller would keep the triangle. We add up what there is.
            let color = triangle.color.or(place.color);
            *colors.entry(color).or_default() += 1;
            area += length(cross(minus(b, a), minus(c, a))) / 2.0;
        }
    }
    println!("Triangles that show: {}", colors.values().sum::<usize>());
    println!("Their area: {area:.2} square mm");
    for (color, count) in &colors {
        match color {
            Some([r, g, b, a]) => println!("  #{r:02x}{g:02x}{b:02x}, opacity {a}/255: {count}"),
            None => println!("  not painted: {count}"),
        }
    }
    let failed: usize = parts.iter().map(|part| part.1).sum();
    println!("Faces that could not be cut into triangles: {failed}");
}

/// A corner of a face, seen along the axis its plane is turned to most.
#[derive(Clone, Copy)]
struct Corner {
    at: [f64; 2],
    point: Point,
}

/// Cuts a face into triangles on its own corners, all running the way the face does. `None` when
/// that fails, as it can for a face that crosses or touches itself. Slow for faces with thousands
/// of corners: a program that needs speed takes a triangulation library here.
pub fn triangulate(face: &Face) -> Option<Vec<[Point; 3]>> {
    if face.outer.len() < 3 {
        return None;
    }
    let normal = area_vector(&face.outer);
    let axis = (0..3).max_by(|&a, &b| normal[a].abs().total_cmp(&normal[b].abs()))?;
    let (mut u, mut v) = ((axis + 1) % 3, (axis + 2) % 3);
    if normal[axis] < 0.0 {
        std::mem::swap(&mut u, &mut v);
    }
    // The outline now runs counterclockwise, and the holes clockwise.
    let seen = |points: &Vec<Point>| -> Vec<Corner> {
        let corner = |&point: &Point| Corner {
            at: [point[u], point[v]],
            point,
        };
        points.iter().map(corner).collect()
    };
    let mut ring = seen(&face.outer);
    let mut holes: Vec<_> = face.holes.iter().map(seen).collect();

    // Each hole becomes a part of the outline, through a bridge that is walked there and back.
    while !holes.is_empty() {
        let open = |index: usize| Some((index, bridge(&ring, &holes, index)?));
        let (index, (from, to)) = (0..holes.len()).find_map(open)?;
        let hole = holes.swap_remove(index);
        let (before, after) = ring.split_at(from + 1);
        ring = [before, &hole[to..], &hole[..=to], &ring[from..=from], after].concat();
    }

    let mut out = Vec::with_capacity(ring.len() - 2);
    while ring.len() >= 3 {
        let ear = (0..ring.len()).find(|&i| is_ear(&ring, i))?;
        out.push(around(&ring, ear).map(|corner| corner.point));
        ring.remove(ear);
    }
    Some(out)
}

/// A corner of the outline and one of the hole that a line can join without meeting anything.
fn bridge(ring: &[Corner], holes: &[Vec<Corner>], hole: usize) -> Option<(usize, usize)> {
    for (to, end) in holes[hole].iter().enumerate() {
        for from in 0..ring.len() {
            let [before, start, after] = around(ring, from).map(|corner| corner.at);
            let one = turn(before, start, end.at) > 0.0;
            let two = turn(start, after, end.at) > 0.0;
            // Whether the line leaves the corner on the inside of the outline.
            let inside = if turn(before, start, after) >= 0.0 {
                one && two
            } else {
                one || two
            };
            let rest = holes.iter().map(Vec::as_slice);
            let mut loops = std::iter::once(ring).chain(rest);
            if inside && loops.all(|around| is_clear(start, end.at, around)) {
                return Some((from, to));
            }
        }
    }
    None
}

/// Whether a line meets nothing of a loop but at its own two ends.
fn is_clear(a: [f64; 2], b: [f64; 2], points: &[Corner]) -> bool {
    let next = points.iter().cycle().skip(1);
    points.iter().zip(next).all(|(c, d)| {
        let ([ax, ay], [bx, by], [x, y]) = (a, b, c.at);
        let between = (ax - x) * (bx - x) + (ay - y) * (by - y) <= 0.0;
        let on_it = c.at != a && c.at != b && turn(a, b, c.at) == 0.0 && between;
        !on_it && !crosses(a, b, c.at, d.at)
    })
}

/// Whether the corner can be cut off: it turns the right way, and nothing is in its triangle.
fn is_ear(ring: &[Corner], index: usize) -> bool {
    let [a, b, c] = around(ring, index).map(|corner| corner.at);
    let within = |p: [f64; 2]| {
        let own = p == a || p == b || p == c;
        !own && turn(a, b, p) >= 0.0 && turn(b, c, p) >= 0.0 && turn(c, a, p) >= 0.0
    };
    let next = ring.iter().cycle().skip(1);
    let mut sides = ring.iter().zip(next);
    turn(a, b, c) > 0.0 && !sides.any(|(p, q)| within(p.at) || crosses(a, c, p.at, q.at))
}

/// A corner between the one before it and the one after it.
fn around(ring: &[Corner], index: usize) -> [Corner; 3] {
    let count = ring.len();
    [index + count - 1, index, index + 1].map(|i| ring[i % count])
}

/// Above zero when the three points run counterclockwise.
fn turn([ax, ay]: [f64; 2], [bx, by]: [f64; 2], [cx, cy]: [f64; 2]) -> f64 {
    (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
}

/// Whether two lines cross at a place inside both.
fn crosses(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    turn(a, b, c) * turn(a, b, d) < 0.0 && turn(c, d, a) * turn(c, d, b) < 0.0
}

// ── solids ──────────────────────────────────────────────────────────────

/// Every placed solid, as a CAD kernel would take it: no placement scales any more, so each needs
/// only a rotation, which may be mirrored, and a move.
fn print_solids(doc: &Document, limits: &Limits) -> Result<(), Error> {
    let rigid = doc.with_rigid_placements(limits)?;
    let (mut solids, mut open, mut volume) = (0, 0, 0.0_f64);
    let placed = rigid.instances.iter().map(|instance| instance.part);
    for part in rigid.root.into_iter().chain(placed) {
        for body in &rigid.parts[part].bodies {
            if body.closed {
                solids += 1;
                volume += body_volume(body);
            } else {
                open += 1;
            }
        }
    }
    println!("Placed solids: {solids}, of {volume:.2} cubic mm");
    println!("Placed open bodies: {open}");
    let edge = volume.cbrt();
    let (shown, unit) = shown(edge, doc.unit);
    println!("A cube of that volume has sides of {shown:.3} {unit}");
    Ok(())
}

/// The volume of a closed body. Its faces look outward and those of its cavities into the hollows,
/// so the hollows are taken off.
pub fn body_volume(body: &Body) -> f64 {
    let Some(&base) = body.faces.first().and_then(|face| face.outer.first()) else {
        return 0.0;
    };
    let loops = body
        .all_faces()
        .flat_map(|face| std::iter::once(&face.outer).chain(&face.holes));
    loops
        .map(|points| dot(area_vector(points), minus(points[0], base)) / 3.0)
        .sum()
}

/// A length in the unit the file shows lengths in, or in millimeters when it doesn't say.
pub fn shown(mm: f64, unit: Option<Unit>) -> (f64, &'static str) {
    match unit {
        Some(Unit::Inch) => (mm / 25.4, "in"),
        Some(Unit::Foot) => (mm / 304.8, "ft"),
        Some(Unit::Yard) => (mm / 914.4, "yd"),
        Some(Unit::Centimeter) => (mm / 10.0, "cm"),
        Some(Unit::Meter) => (mm / 1000.0, "m"),
        Some(Unit::Millimeter) | None => (mm, "mm"),
    }
}

// ── vectors ─────────────────────────────────────────────────────────────

/// The area of a loop, along the direction it runs counterclockwise about.
fn area_vector(points: &[Point]) -> Point {
    let mut sum = [0.0; 3];
    for pair in points.windows(2) {
        let turned = cross(minus(pair[0], points[0]), minus(pair[1], points[0]));
        sum = std::array::from_fn(|axis| sum[axis] + turned[axis] / 2.0);
    }
    sum
}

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
