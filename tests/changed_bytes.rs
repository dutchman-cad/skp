//! Files changed in many ways by a seeded generator, so that a failure repeats. Each one must end
//! in an error or in a document that holds together: see `check`. `tests/damaged.rs` has the cases
//! picked by hand.
//!
//! The model of a packed file is also changed inside its container, which is then rebuilt with the
//! right checksum, as a change to packed bytes mostly ends there.
//!
//! A failure names its file, seed, and step. To run longer, or to repeat a failure:
//!
//! - `CHANGED_BYTES_STEPS=100000` makes that many changes to each file.
//! - `CHANGED_BYTES_SEED=2` makes other changes.
//! - `CHANGED_BYTES_ONLY=name:step` runs one case, with the seed that failed.
//! - `CHANGED_BYTES_TRACE=1` names each case before it runs, for a crash that ends the process.

#[path = "common/bar.rs"]
mod bar;
mod common;

use common::{number, pack, record, shape, Entry, Polygon, Saved, HEADER};
use dutchman_skp::{
    read_with, AttributeSet, Body, DimensionText, Document, Error, Face, GuideShape, Label, Limits,
    Offset, Options, Point, Projection, SceneSection, Value, View, Wire,
};
use openskp::zip::ZipArchive;
use std::collections::HashMap;
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

/// Changes made to each file in a usual run.
const STEPS: u64 = 300;

/// Far longer than any case takes, so that a busy machine does not fail it. It is there to name a
/// case that hangs.
const CASE_TIME: Duration = Duration::from_secs(30);

fn limits() -> Limits {
    Limits {
        max_bytes: 1 << 20,
        max_unpacked_bytes: 1 << 20,
        max_instances: 1000,
        max_name_bytes: 4096,
        max_attributes: 200,
        max_copied_bytes: 1 << 20,
        max_depth: 8,
    }
}

/// Reads with the round surfaces.
fn read(bytes: &[u8], limits: &Limits) -> Result<Document, Error> {
    let options = Options {
        cylinders: true,
        ..Options::default()
    };
    read_with(bytes, limits, &options)
}

// ── changes ─────────────────────────────────────────────────────────────

/// xorshift64*, started from the seed, the file, and the step, so that one case can run alone.
struct Random(u64);

impl Random {
    fn new(seed: u64, name: &str, step: u64) -> Random {
        let mut hash = 0xcbf2_9ce4_8422_2325 ^ seed;
        for byte in name.bytes().chain(step.to_le_bytes()) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
        Random(hash.max(1))
    }

    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as usize % limit
    }
}

const KINDS: usize = 10;

/// One change of the given kind at a random place. Says what it did.
fn change(bytes: &mut Vec<u8>, kind: usize, random: &mut Random) -> String {
    let length = bytes.len();
    let at = random.below(length);
    // Mostly short ranges, and now and then a long one.
    let longest = if random.below(8) == 0 { length } else { 64 };
    let end = length.min(at + 1 + random.below(longest));
    // Half of the fills are of one byte.
    let filled = if random.below(2) == 0 { at + 1 } else { end };
    match kind {
        0 => {
            let bit = random.below(8);
            bytes[at] ^= 1 << bit;
            format!("bit {bit} of byte {at} flipped")
        }
        1 => {
            bytes[at..filled].fill(0);
            format!("bytes {at}..{filled} set to 0")
        }
        2 => {
            bytes[at..filled].fill(0xff);
            format!("bytes {at}..{filled} set to 0xff")
        }
        3 => set_number(bytes, at, 2, random),
        4 => set_number(bytes, at, 4, random),
        5 => set_number(bytes, at, 8, random),
        6 => {
            bytes.truncate(at);
            format!("cut off after {at} bytes")
        }
        7 => {
            let again = bytes[at..end].to_vec();
            bytes.splice(end..end, again);
            format!("bytes {at}..{end} repeated")
        }
        8 => {
            bytes.drain(at..end);
            format!("bytes {at}..{end} removed")
        }
        _ => {
            let mut cuts: [usize; 4] = std::array::from_fn(|_| random.below(length + 1));
            cuts.sort_unstable();
            let [a, b, c, d] = cuts;
            let swapped = [&bytes[c..d], &bytes[b..c], &bytes[a..b]].concat();
            bytes[a..d].copy_from_slice(&swapped);
            format!("bytes {a}..{b} swapped with {c}..{d}")
        }
    }
}

/// Puts an edge value in a little-endian number of `width` bytes.
fn set_number(bytes: &mut [u8], at: usize, width: usize, random: &mut Random) -> String {
    let at = at.min(bytes.len() - width);
    let mut old = [0; 8];
    old[..width].copy_from_slice(&bytes[at..at + width]);
    let old = u64::from_le_bytes(old);
    let most = u64::MAX >> (64 - 8 * width);
    // As a length, what is left in the file, and one off from that.
    let left = (bytes.len() - at - width) as u64;
    let numbers = [
        0,
        1,
        2,
        most / 2,
        most / 2 + 1,
        most - 1,
        most,
        old.wrapping_add(1),
        old.wrapping_sub(1),
        left.wrapping_sub(1),
        left,
        left + 1,
    ];
    let doubles = [
        f64::NAN,
        f64::INFINITY,
        f64::MAX,
        f64::MAX / 32.0,
        -f64::MAX / 32.0,
        1e150,
        1e-320,
        -0.0,
    ];
    let value = if width == 8 && random.below(2) == 0 {
        doubles[random.below(doubles.len())].to_bits()
    } else {
        numbers[random.below(numbers.len())] & most
    };
    bytes[at..at + width].copy_from_slice(&value.to_le_bytes()[..width]);
    format!("bytes {at}..{} set to {value:#x}", at + width)
}

// ── files ───────────────────────────────────────────────────────────────

struct Target {
    name: String,
    /// What gets changed: a whole file, or the model of a packed one.
    whole: Vec<u8>,
    /// What to rebuild around a changed model: the bytes before the container, and its entries.
    around: Option<(Vec<u8>, Vec<Entry>)>,
}

impl Target {
    fn file(&self, changed: Vec<u8>) -> Vec<u8> {
        let Some((before, entries)) = &self.around else {
            return changed;
        };
        let mut entries = entries.clone();
        for (name, data) in &mut entries {
            if name == b"model.dat" {
                data.clone_from(&changed);
            }
        }
        pack(before, &entries)
    }

    /// The file for one step, and what was changed to make it.
    fn changed(&self, seed: u64, step: u64) -> (Vec<u8>, Vec<String>) {
        let mut random = Random::new(seed, &self.name, step);
        let mut bytes = self.whole.clone();
        let mut done = Vec::new();
        // The kinds take turns. Every fourth case or so has a few changes on top of each other.
        let mut kind = (step % KINDS as u64) as usize;
        let changes = if random.below(4) == 0 {
            2 + random.below(3)
        } else {
            1
        };
        for _ in 0..changes {
            // Too little is left to change.
            if bytes.len() < 16 {
                break;
            }
            done.push(change(&mut bytes, kind, &mut random));
            kind = random.below(KINDS);
        }
        (self.file(bytes), done)
    }
}

/// The file as it is, and for a packed one also its model.
fn targets_of(name: &str, file: Vec<u8>, out: &mut Vec<Target>) {
    let start = file.windows(4).take(4096).position(|w| w == b"PK\x03\x04");
    let zip = start.and_then(|start| {
        let zip = ZipArchive::new(&file[start..]).ok()?;
        Some((start, zip))
    });
    if let Some((start, zip)) = zip {
        let entries: Vec<Entry> = (0..zip.len() as u32)
            .map(|i| (zip.stat(i).unwrap().filename, zip.extract(i).unwrap()))
            .collect();
        if let Some((_, model)) = entries.iter().find(|(name, _)| name == b"model.dat") {
            out.push(Target {
                name: format!("{name}/model.dat"),
                whole: model.clone(),
                around: Some((file[..start].to_vec(), entries.clone())),
            });
        }
    }
    out.push(Target {
        name: name.to_owned(),
        whole: file,
        around: None,
    });
}

/// Every fixture, a packed file made here with more kinds of placement than they have, and a bar
/// with round sides.
fn targets() -> Vec<Target> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut paths: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "skp"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty());
    let mut out = Vec::new();
    for path in paths {
        let name = path.file_stem().unwrap().to_string_lossy();
        targets_of(&name, std::fs::read(&path).unwrap(), &mut out);
    }
    let entries = [(b"model.dat".to_vec(), model())];
    let made = pack(&HEADER, &entries);
    targets_of("made-packed", made, &mut out);
    targets_of("made-bent-bar", bar::bent_bar(), &mut out);
    out
}

/// The faces of a box, by corner: bit 0 is far in x, bit 1 in y, bit 2 in z. The top is last.
const BOX: [[usize; 4]; 6] = [
    [0, 2, 3, 1],
    [0, 1, 5, 4],
    [2, 6, 7, 3],
    [0, 4, 6, 2],
    [1, 3, 7, 5],
    [4, 5, 7, 6],
];

/// The vertices, edges, and faces of a box with these faces, with IDs from `first` on.
fn solid(first: u32, from: Point, size: Point, faces: &[Vec<usize>]) -> Vec<u8> {
    let corners: Vec<Point> = (0..8)
        .map(|i| {
            std::array::from_fn(|axis| {
                from[axis]
                    + if i & (1 << axis) != 0 {
                        size[axis]
                    } else {
                        0.0
                    }
            })
        })
        .collect();
    let faces: Vec<_> = faces.iter().map(|face| Polygon::plain(face)).collect();
    shape(first, first + 40, &corners, &faces)
}

/// A placement with a stretch along each axis, a move, and a scale.
fn placement(id: u32, definition: u32, stretch: Point, to: Point, scale: f64) -> Vec<u8> {
    let ([a, b, c], [x, y, z]) = (stretch, to);
    let matrix = [a, 0., 0., 0., b, 0., 0., 0., c, x, y, z, scale];
    common::placement(id, definition, &matrix)
}

/// A box placed as it is, mirrored, stretched, and inside another component at twice the size.
/// At the model root, a box with a hollow, its top cut into two triangles. Two scenes, and the view
/// the file was saved with.
fn model() -> Vec<u8> {
    let faces: Vec<Vec<usize>> = BOX.iter().map(|face| face.to_vec()).collect();
    let mut outside = faces[..5].to_vec();
    outside.extend([vec![4, 5, 7], vec![4, 7, 6]]);
    let mut inside = faces.clone();
    inside.iter_mut().for_each(|face| face.reverse());

    let block = [
        number(0xDE05, 1000),
        record(0x7E15, b"Box"),
        solid(100, [0.0; 3], [1.0, 2.0, 3.0], &faces),
    ];
    let pair = [
        number(0xDE05, 1100),
        record(0x7E15, b"Pair"),
        placement(2100, 1000, [1.0; 3], [0.0, 5.0, 0.0], 1.0),
    ];
    let root = [
        solid(200, [0.0, 0.0, 20.0], [10.0; 3], &outside),
        solid(300, [2.0, 2.0, 22.0], [6.0; 3], &inside),
        placement(2000, 1000, [1.0; 3], [0.0; 3], 1.0),
        placement(2001, 1000, [-1.0, 1.0, 1.0], [10.0, 0.0, 0.0], 1.0),
        placement(2002, 1000, [2.0, 1.0, 0.5], [20.0, 0.0, 0.0], 1.0),
        placement(2003, 1100, [1.0; 3], [30.0, 0.0, 0.0], 2.0),
    ];
    let camera = common::camera([0.0, -50.0, 20.0], [0.0; 3], [0.0, 0.0, 1.0], None);
    let plan = common::camera([0.0, 0.0, 90.0], [0.0; 3], [0.0, 1.0, 0.0], Some(40.0));
    let saved = [
        Saved {
            id: 5000,
            name: "Front",
            flags: 0x1ff,
            camera: camera.clone(),
            hidden: &[2001, 2100],
            hidden_tags: &[],
            hidden_folders: &[],
            cutting: None,
        },
        Saved {
            id: 5001,
            name: "Plan",
            flags: 0x001,
            camera: plan,
            hidden: &[],
            hidden_tags: &[],
            hidden_folders: &[],
            cutting: None,
        },
    ];
    let records = [
        record(0x7C15, &block.concat()),
        record(0x7C15, &pair.concat()),
        record(0xF601, &root.concat()),
        common::scenes(5001, &saved),
        record(0xFA01, &camera),
    ];
    record(0xF401, &records.concat())
}

// ── what must hold ──────────────────────────────────────────────────────

fn ensure(holds: bool, what: &str) -> Result<(), String> {
    holds.then_some(()).ok_or_else(|| what.to_owned())
}

/// Whether the faces close: every edge is walked as often one way as the other. A document has
/// points and no edge numbers, so an edge is its two end points, and two edges of a changed file
/// can lie in the same place. Each shell of an unchanged file walks each edge once each way.
fn closes(faces: &[Face]) -> bool {
    let mut walked: HashMap<([u64; 3], [u64; 3]), i64> = HashMap::new();
    for face in faces {
        for points in std::iter::once(&face.outer).chain(&face.holes) {
            for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
                let (a, b) = (a.map(f64::to_bits), b.map(f64::to_bits));
                let (edge, way) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
                if a != b {
                    *walked.entry(edge).or_default() += way;
                }
            }
        }
    }
    walked.values().all(|&ways| ways == 0)
}

/// Whether the points of a wire are usable, and its arcs are in order and within it.
fn check_wire(wire: &Wire) -> Result<(), String> {
    let least = if wire.closed { 3 } else { 2 };
    ensure(wire.points.len() >= least, "a wire with too few points")?;
    ensure(
        wire.points.iter().flatten().all(|value| value.is_finite()),
        "a point of a wire that is not finite",
    )?;
    let segments = wire.points.len() - usize::from(!wire.closed);
    let mut from = 0;
    for arc in &wire.arcs {
        let on = &arc.segments;
        ensure(
            from <= on.start && on.start < on.end && on.end <= segments,
            "an arc that is not within its wire",
        )?;
        from = on.end;
        let vectors = [arc.center, arc.axis, arc.start];
        let numbers = vectors.iter().flatten().chain([&arc.radius, &arc.sweep]);
        ensure(
            numbers.into_iter().all(|value| value.is_finite()) && arc.radius > 0.0,
            "an arc that is not finite",
        )?;
        ensure(
            arc.sweep > 0.0 && arc.sweep <= std::f64::consts::TAU,
            "an arc with an impossible sweep",
        )?;
    }
    Ok(())
}

/// What holds for the round surfaces of a body.
fn check_round(body: &Body) -> Result<(), String> {
    let count = body.all_faces().count();
    let mut standing = vec![false; count];
    let beside = body.turned.iter().flat_map(|turned| &turned.beside);
    let cylinders = body.cylinders.iter().chain(beside);
    let faces = cylinders.clone().map(|cylinder| &cylinder.faces);
    let faces = faces.chain(body.turned.iter().map(|turned| &turned.faces));
    let beside = body.turned.iter().flat_map(|turned| &turned.beside_cones);
    let cones = body.cones.iter().chain(beside);
    let faces = faces.chain(cones.clone().map(|cone| &cone.faces));
    for &face in faces.flatten() {
        ensure(face < count, "a round surface of a missing face")?;
        ensure(!standing[face], "a face on two round surfaces")?;
        standing[face] = true;
    }
    let round = |radius: f64| radius.is_finite() && radius > 0.0;
    for cylinder in cylinders {
        ensure(round(cylinder.radius), "a cylinder without a radius")?;
    }
    for cone in cones {
        let [from, to] = cone.radii;
        let tip = |radius: f64| radius == 0.0;
        ensure(
            (round(from) || tip(from)) && (round(to) || tip(to)) && from != to,
            "a cone without two radii",
        )?;
    }
    for turned in &body.turned {
        ensure(round(turned.profile_radius), "a profile without a radius")?;
        let ring = turned.ring_radius;
        // Below zero on a barrel, whose widest place is still on this side of the axis.
        ensure(
            ring.is_finite() && ring + turned.profile_radius > 0.0,
            "a ring without a radius",
        )?;
        let vectors = [turned.center, turned.axis, turned.start];
        let numbers = vectors.iter().flatten();
        ensure(
            numbers
                .chain([&turned.sweep])
                .all(|value| value.is_finite()),
            "a surface that is not finite",
        )?;
        ensure(turned.rims.len() >= 3, "a surface with too few rims")?;
    }
    Ok(())
}

fn check_view(view: &View) -> Result<(), String> {
    let mut numbers = view.eye.iter().chain(&view.target).chain(&view.up);
    let finite = numbers.all(|value| value.is_finite());
    ensure(finite, "a view that is not finite")?;
    let along: Point = std::array::from_fn(|axis| view.target[axis] - view.eye[axis]);
    let dot = |a: Point, b: Point| -> f64 { a.iter().zip(b).map(|(a, b)| a * b).sum() };
    // Divided first, as a square can overflow.
    let far = along
        .iter()
        .fold(0.0, |far: f64, value| far.max(value.abs()));
    ensure(far > 0.0, "an eye on its target")?;
    let along = along.map(|value| value / far);
    ensure((dot(view.up, view.up) - 1.0).abs() < 1e-9, "up is no unit")?;
    ensure(dot(view.up, along).abs() < 1e-6, "up is not perpendicular")?;
    let usable = match view.projection {
        Projection::Perspective { field_of_view } => field_of_view > 0.0 && field_of_view < 180.0,
        Projection::Parallel { height } => height > 0.0 && height.is_finite(),
    };
    ensure(usable, "a view that shows nothing")
}

/// Adds the attributes to the number and the bytes so far. False when a number is not finite.
fn count_value(value: &Value, number: &mut usize, bytes: &mut usize) -> bool {
    *number += 1;
    match value {
        Value::Text(text) => {
            *bytes += text.len();
            true
        }
        Value::Number(value) | Value::Length(value) => value.is_finite(),
        Value::Point(values) | Value::Vector(values) => values.iter().all(|v| v.is_finite()),
        Value::List(items) => items.iter().all(|item| count_value(item, number, bytes)),
        Value::Nothing | Value::Whole(_) | Value::Flag(_) | Value::Color(_) | Value::Time(_) => {
            true
        }
    }
}

/// The number of attributes in the document, and the bytes of their names and texts.
fn count_attributes(document: &Document) -> Result<(usize, usize), String> {
    let (mut number, mut bytes) = (0, 0);
    let parts = document.parts.iter().flat_map(|part| &part.attributes);
    let placed = document.instances.iter();
    let placed = placed.flat_map(|instance| &instance.attributes);
    let materials = document.materials.iter();
    let others = materials.flat_map(|material| &material.attributes);
    let others = others.chain(&document.attributes);
    for AttributeSet { name, values } in parts.chain(placed).chain(others) {
        number += 1;
        bytes += name.len();
        for (name, value) in values {
            bytes += name.len();
            let sound = count_value(value, &mut number, &mut bytes);
            ensure(sound, "an attribute with a number that is not finite")?;
        }
    }
    Ok((number, bytes))
}

/// What holds for every document, with or without rigid placements.
fn check(document: &Document, limits: &Limits) -> Result<(), String> {
    let parts = document.parts.len();
    let instances = &document.instances;
    ensure(
        instances.len() <= limits.max_instances,
        "too many instances",
    )?;
    ensure(parts <= instances.len() + 1, "a part that nothing places")?;
    ensure(
        document.root.is_none_or(|root| root < parts),
        "no root part",
    )?;

    // Parents come first, so there are no cycles.
    let mut depths: Vec<usize> = Vec::new();
    for (index, instance) in instances.iter().enumerate() {
        ensure(instance.part < parts, "an instance of a missing part")?;
        let depth = match instance.parent {
            Some(parent) => {
                ensure(parent < index, "a parent that does not come earlier")?;
                depths[parent] + 1
            }
            None => 1,
        };
        ensure(depth <= limits.max_depth, "nested too deep")?;
        depths.push(depth);
        let transform = &instance.transform;
        ensure(
            transform.iter().all(|value| value.is_finite()),
            "a transform that is not finite",
        )?;
        let last_row = [3, 7, 11, 15].map(|i| transform[i]);
        ensure(last_row == [0.0, 0.0, 0.0, 1.0], "not an affine transform")?;
    }

    for wire in document.parts.iter().flat_map(|part| &part.wires) {
        check_wire(wire)?;
    }
    let views = document.scenes.iter().filter_map(|scene| scene.view);
    for view in views.chain(document.view) {
        check_view(&view)?;
    }
    for hidden in document.scenes.iter().flat_map(|s| &s.hidden_instances) {
        let rising = hidden.windows(2).all(|pair| pair[0] < pair[1]);
        ensure(rising, "hidden instances out of order")?;
        let last = hidden.last().is_none_or(|&last| last < instances.len());
        ensure(last, "a scene that hides a missing instance")?;
    }
    let finite = |points: &[Point]| points.iter().flatten().all(|value| value.is_finite());
    let materials = document.materials.len();
    let known = |material: Option<usize>| material.is_none_or(|index| index < materials);
    for part in &document.parts {
        let faces = part.bodies.iter().flat_map(|body| body.all_faces());
        ensure(
            faces.into_iter().all(|face| known(face.material)),
            "a face with a material that is not there",
        )?;
        for note in &part.notes {
            ensure(finite(note.at.as_slice()), "a text about no point")?;
            let sound = match note.label {
                None => true,
                Some(Label::At(point)) => finite(&[point]),
                Some(Label::View(at) | Label::Screen(at)) => at.iter().all(|v| v.is_finite()),
            };
            ensure(sound, "a text that is at no place")?;
            ensure(
                known(note.material),
                "a text with a material that is not there",
            )?;
        }
        for dimension in &part.dimensions {
            let sound = finite(&dimension.ends)
                && finite(dimension.along.as_slice())
                && dimension.length.is_finite()
                && match dimension.offset {
                    None => true,
                    Some(Offset::By(by)) => finite(&[by]),
                    Some(Offset::Distance(distance)) => distance.is_finite(),
                };
            ensure(sound, "a dimension with a number that is not finite")?;
            ensure(
                known(dimension.material),
                "a dimension with a material that is not there",
            )?;
        }
        for guide in &part.guides {
            let sound = match guide.shape {
                GuideShape::Point(point) => finite(&[point]),
                GuideShape::Line {
                    through,
                    direction,
                    ends,
                } => {
                    let ends = ends.iter().flatten().all(|&end| finite(&[end]));
                    ends && finite(&[through, direction])
                }
            };
            ensure(sound, "a guide with a number that is not finite")?;
        }
        let mut active = 0;
        for plane in &part.section_planes {
            ensure(finite(&[plane.point, plane.normal]), "a plane at no place")?;
            active += usize::from(plane.active == Some(true));
            let mut cuts = plane.scenes.iter().map(|&scene| document.scenes.get(scene));
            let known = cuts.all(|scene| {
                scene.is_some_and(|scene| scene.section == SceneSection::Plane)
            });
            ensure(known, "a plane that cuts in a scene that doesn't say so")?;
        }
        ensure(active <= 1, "a part with two active section planes")?;
    }
    ensure(
        document
            .instances
            .iter()
            .all(|placed| known(placed.material)),
        "a placement with a material that is not there",
    )?;

    for body in document.parts.iter().flat_map(|part| &part.bodies) {
        check_round(body)?;
        ensure(!body.faces.is_empty(), "a body without faces")?;
        ensure(
            body.closed == body.open.is_none(),
            "a body that is closed and open",
        )?;
        ensure(
            body.open
                .iter()
                .all(|open| open.at.iter().all(|value| value.is_finite())),
            "a place to look that is not finite",
        )?;
        ensure(
            body.closed || body.cavities.is_empty(),
            "a cavity in an open body",
        )?;
        for face in body.all_faces() {
            for points in std::iter::once(&face.outer).chain(&face.holes) {
                ensure(points.len() >= 3, "a loop with fewer than three points")?;
                ensure(
                    points.iter().flatten().all(|value| value.is_finite()),
                    "a point that is not finite",
                )?;
            }
        }
        if body.closed {
            ensure(closes(&body.faces), "a closed body that does not close")?;
            for cavity in &body.cavities {
                ensure(!cavity.faces.is_empty(), "a cavity without faces")?;
                ensure(closes(&cavity.faces), "a cavity that does not close")?;
            }
        }
    }
    Ok(())
}

/// Checks a document as it was read, and then with rigid placements.
fn check_both(document: &Document) -> Result<(), String> {
    let limits = limits();
    check(document, &limits)?;
    let instances = document.instances.iter();
    let instance_names = instances
        .flat_map(|instance| [&instance.name, &instance.layer])
        .flatten();
    let bodies = document.parts.iter().flat_map(|part| &part.bodies);
    let body_names = bodies.flat_map(|body| {
        let cavities = body.cavities.iter().map(|cavity| &cavity.layer);
        std::iter::once(&body.layer).chain(cavities).flatten()
    });
    let scene_names = document.scenes.iter().flat_map(|scene| {
        let tags = scene.hidden_tags.iter().flatten();
        std::iter::once(&scene.name).chain(tags)
    });
    let wires = document.parts.iter().flat_map(|part| &part.wires);
    let texts = document.parts.iter().flat_map(|part| {
        let notes = part.notes.iter().map(|note| &note.text);
        let dimensions = part
            .dimensions
            .iter()
            .filter_map(|found| match &found.text {
                DimensionText::Typed(typed) => Some(typed),
                DimensionText::Length | DimensionText::Unknown => None,
            });
        notes.chain(dimensions).chain(&part.description)
    });
    let materials = document.materials.iter().map(|material| &material.name);
    let names = instance_names.chain(body_names).chain(scene_names);
    let names = names.chain(texts).chain(materials);
    let names = names.chain(wires.filter_map(|wire| wire.layer.as_ref()));
    let (number, bytes) = count_attributes(document)?;
    ensure(number <= limits.max_attributes, "too many attributes")?;
    let names = names.map(String::len).sum::<usize>() + bytes;
    ensure(names <= limits.max_name_bytes, "too many bytes of names")?;

    let rigid = catch_unwind(AssertUnwindSafe(|| document.with_rigid_placements(&limits)))
        .map_err(|_| "a panic got out of with_rigid_placements")?;
    let Ok(rigid) = rigid else {
        return Ok(());
    };
    ensure(
        rigid.instances.len() == document.instances.len(),
        "rigid placements lost an instance",
    )?;
    ensure(
        rigid.scenes == document.scenes && rigid.view == document.view,
        "rigid placements changed a scene",
    )?;
    check(&rigid, &limits).map_err(|why| format!("with rigid placements, {why}"))
}

/// Checks the same file with its pieces joined, which may take it past a limit.
fn check_sewn(bytes: &[u8], plain: &Document) -> Result<(), String> {
    let options = Options {
        sew: true,
        cylinders: true,
        ..Options::default()
    };
    let sewn = catch_unwind(|| read_with(bytes, &limits(), &options))
        .map_err(|_| "a panic got out of read_with, joining pieces")?;
    let Ok(sewn) = sewn else {
        return Ok(());
    };
    if sewn.sewn.pieces == 0 {
        return ensure(sewn == *plain, "nothing was joined, but something changed");
    }
    check_both(&sewn).map_err(|why| format!("with pieces joined, {why}"))
}

/// Whether one case was read (true) or refused.
fn one(target: &Target, seed: u64, step: u64, trace: bool) -> Result<bool, String> {
    let (bytes, changes) = target.changed(seed, step);
    if trace {
        // Written past the test harness, which would lose it in a crash.
        let _ = writeln!(std::io::stderr(), "{}:{step} {changes:?}", target.name);
    }
    let fail = |why: String| format!("{why}, after: {}", changes.join(", then "));
    // A changed face often leaves its edges without one.
    let options = Options {
        wires: true,
        // Every kind of change comes both ways.
        attributes: step / KINDS as u64 % 2 == 1,
        ..Options::default()
    };
    match catch_unwind(|| read_with(&bytes, &limits(), &options)) {
        Err(_) => return Err(fail("a panic got out of read_with".to_owned())),
        Ok(Err(_)) => {}
        Ok(Ok(document)) => {
            check_both(&document).map_err(|why| fail(format!("with wires, {why}")))?;
        }
    }
    match catch_unwind(|| read(&bytes, &limits())) {
        Err(_) => Err(fail("a panic got out of read".to_owned())),
        Ok(Err(_)) => Ok(false),
        Ok(Ok(document)) => {
            let checked = check_both(&document).and_then(|()| check_sewn(&bytes, &document));
            checked.map(|()| true).map_err(fail)
        }
    }
}

// ── tests ───────────────────────────────────────────────────────────────

fn setting(name: &str, default: u64) -> u64 {
    std::env::var(name).map_or(default, |value| {
        value
            .parse::<u64>()
            .unwrap_or_else(|_| panic!("{name} is not a number"))
    })
}

#[test]
fn the_files_to_change_read_and_hold_together() {
    for target in targets() {
        let bytes = target.file(target.whole.clone());
        let document = read(&bytes, &limits()).unwrap_or_else(|e| panic!("{}: {e}", target.name));
        check_both(&document).unwrap_or_else(|why| panic!("{}: {why}", target.name));
        if target.name.starts_with("made-packed") {
            assert_eq!(document.instances.len(), 5);
            assert_eq!(document.scenes.len(), 2);
            assert!(document.scenes.iter().all(|scene| scene.view.is_some()));
            assert!(document.view.is_some());
            let bodies = || document.parts.iter().flat_map(|part| &part.bodies);
            assert!(bodies().all(|body| body.closed));
            assert!(bodies().any(|body| body.cavities.len() == 1));
        }
    }
}

#[test]
fn whatever_is_read_from_a_changed_file_holds_together() {
    let seed = setting("CHANGED_BYTES_SEED", 1);
    let steps = setting("CHANGED_BYTES_STEPS", STEPS);
    let only = std::env::var("CHANGED_BYTES_ONLY").ok().map(|only| {
        let (name, step) = only.rsplit_once(':').expect("name:step");
        (name.to_owned(), step.parse::<u64>().expect("name:step"))
    });
    let trace = std::env::var_os("CHANGED_BYTES_TRACE").is_some();
    let (mut ran, mut read_some) = (0u64, 0u64);
    for target in targets() {
        let steps = match &only {
            Some((name, step)) if *name == target.name => *step..*step + 1,
            Some(_) => continue,
            None => 0..steps,
        };
        let name = target.name.clone();
        // On another thread, so that a case that hangs fails here instead.
        let (send, receive) = mpsc::channel();
        let range = steps.clone();
        std::thread::spawn(move || {
            for step in range {
                if send.send(one(&target, seed, step, trace)).is_err() {
                    return;
                }
            }
        });
        for step in steps {
            let case = format!("{name}, seed {seed}, step {step}");
            let result = receive
                .recv_timeout(CASE_TIME)
                .unwrap_or_else(|e| panic!("{case}: no answer ({e})"));
            let was_read = result.unwrap_or_else(|why| panic!("{case}: {why}"));
            ran += 1;
            read_some += u64::from(was_read);
        }
    }
    println!("{ran} cases, {read_some} read, {} refused", ran - read_some);
    assert!(ran > 0, "no such case");
    // If nothing is read, nothing was checked.
    assert!(only.is_some() || read_some > 0);
}
