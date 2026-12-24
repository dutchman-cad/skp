//! The test files we make in the format of SketchUp 2021 and later, written record by record, not
//! with OpenSKP's writer. Each one in `tests/fixtures/` must match what this code writes;
//! `UPDATE_FIXTURES=1 cargo test --test make_packed_fixtures` writes them. The expected values
//! beside them are worked out by hand from the dimensions here.

mod common;
#[path = "common/turn.rs"]
mod turn;

use common::{number, pack, record, shape, Entry, Polygon};
use std::path::Path;
use turn::TURN;

type Point = [f64; 3];

/// Millimeters to the inches SketchUp stores.
fn mm(point: Point) -> Point {
    point.map(|value| value / 25.4)
}

/// The faces of a box, by corner: bit 0 is far in x, bit 1 in y, bit 2 in z. The bottom and the
/// top come first, and all are seen counterclockwise from outside.
const BOX: [[usize; 4]; 6] = [
    [0, 2, 3, 1],
    [4, 5, 7, 6],
    [0, 1, 5, 4],
    [2, 6, 7, 3],
    [0, 4, 6, 2],
    [1, 3, 7, 5],
];

/// The corners of a box from the origin to `size`, in millimeters.
fn corners(size: Point) -> Vec<Point> {
    (0..8)
        .map(|i| {
            mm(std::array::from_fn(|axis| {
                if i & (1 << axis) != 0 {
                    size[axis]
                } else {
                    0.0
                }
            }))
        })
        .collect()
}

fn solid_box(size: Point) -> Vec<u8> {
    let faces: Vec<_> = BOX.iter().map(|face| Polygon::plain(face)).collect();
    shape(100, 500, &corners(size), &faces)
}

/// What SketchUp calls a definition's kind.
const COMPONENT: u32 = 0;
const GROUP: u32 = 1;

fn definition(id: u32, name: &str, kind: u32, contents: &[u8]) -> Vec<u8> {
    let parts = [
        number(0xDE05, id),
        record(0x7E15, name.as_bytes()),
        number(0x8315, kind),
        contents.to_vec(),
    ];
    record(0x7C15, &parts.concat())
}

/// A placement with a stretch along each axis and a move in millimeters.
fn placement(id: u32, definition: u32, stretch: Point, to: Point) -> Vec<u8> {
    let ([a, b, c], [x, y, z]) = (stretch, mm(to));
    let matrix = [a, 0., 0., 0., b, 0., 0., 0., c, x, y, z, 1.0];
    common::placement(id, definition, &matrix)
}

/// A placement by where the x, y, and z axes point, and a move in millimeters.
fn turned(id: u32, definition: u32, axes: [Point; 3], to: Point) -> Vec<u8> {
    // Each axis is a column, and the file has the matrix by rows.
    let ([[a, d, g], [b, e, h], [c, f, i]], [x, y, z]) = (axes, mm(to));
    common::placement(id, definition, &[a, b, c, d, e, f, g, h, i, x, y, z, 1.0])
}

/// The records that give the number that faces use for a tag or a material.
fn id_of(id: u32) -> Vec<u8> {
    record(0xDC05, &number(0xDE05, id))
}

/// A material's own entry. A tag has one too, which is what gives it its place in the model.
fn material(name: &str, [red, green, blue]: [u8; 3]) -> Entry {
    let xml = format!(
        r#"<material name="{name}" colorRed="{red}" colorGreen="{green}" colorBlue="{blue}"></material>"#
    );
    let entry = format!("materials/{name}/material.xml");
    (entry.into_bytes(), xml.into_bytes())
}

/// A header as SketchUp writes it: two strings, each after `FF FE FF` and its length, in UTF-16.
fn header() -> Vec<u8> {
    let mut out = Vec::new();
    for text in ["SketchUp Model", "{21.0.1}"] {
        out.extend([0xff, 0xfe, 0xff, text.len() as u8]);
        out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    }
    out
}

/// A file with these records in its model, and these entries beside it.
fn file(records: &[Vec<u8>], mut entries: Vec<Entry>) -> Vec<u8> {
    let model = record(0xF401, &records.concat());
    entries.push((b"model.dat".to_vec(), model));
    pack(&header(), &entries)
}

/// The same 100 x 60 x 40 mm box in a group as `box-group.skp`, in a file that shows millimeters.
fn box_group() -> Vec<u8> {
    let group = definition(1000, "Group", GROUP, &solid_box([100.0, 60.0, 40.0]));
    let root = placement(2000, 1000, [1.0; 3], [10.0, 20.0, 30.0]);
    let meta = record(0x6400, &record(0x6D00, b"Millimeter"));
    let entries = vec![(b"meta/meta.dat".to_vec(), meta)];
    file(&[group, record(0xF601, &root)], entries)
}

/// A 30 x 20 x 10 mm component placed as it is, and mirrored along x with another scale along each
/// axis.
fn mirrored_and_scaled() -> Vec<u8> {
    let block = definition(1000, "Block", COMPONENT, &solid_box([30.0, 20.0, 10.0]));
    let root = [
        placement(2000, 1000, [1.0; 3], [0.0; 3]),
        placement(2001, 1000, [-2.0, 1.5, 1.0], [-10.0, 40.0, 5.0]),
    ];
    file(&[block, record(0xF601, &root.concat())], Vec::new())
}

/// The same boxes in boxes as `nested-turns.skp`: a 10 x 4 x 2 mm box turned a quarter turn about y
/// in the arm, the arm about x in the assembly, and the assembly about z.
fn nested_turns() -> Vec<u8> {
    let about_y = [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]];
    let about_x = [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]];
    let about_z = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let tip = turned(2100, 1000, about_y, [5.0, 7.0, 9.0]);
    let arm = turned(2101, 1001, about_x, [40.0, 50.0, 60.0]);
    let assembly = turned(2000, 1002, about_z, [100.0, 200.0, 300.0]);
    let records = [
        definition(1000, "Tip", COMPONENT, &solid_box([10.0, 4.0, 2.0])),
        definition(1001, "Arm", COMPONENT, &tip),
        definition(1002, "Assembly", COMPONENT, &arm),
        record(0xF601, &assembly),
    ];
    file(&records, Vec::new())
}

/// A 90 x 50 x 8 mm plate at the model root, with a 24-sided hole of radius 12 mm through it,
/// centered at 25, 20. Every face has the tag `Cover`, and the top is painted red.
fn tagged_plate() -> Vec<u8> {
    const SIDES: usize = TURN.len();
    const TAG: u32 = 7;
    const RED: u32 = 9;
    let mut points = corners([90.0, 50.0, 8.0]);
    for z in [0.0, 8.0] {
        points.extend(TURN.map(|(sin, cos)| mm([25.0 + 12.0 * cos, 20.0 + 12.0 * sin, z])));
    }
    // The corners of the hole at the bottom and at the top, counterclockwise seen from above.
    let low = |i: usize| 8 + i % SIDES;
    let high = |i: usize| 8 + SIDES + i % SIDES;

    let mut faces: Vec<_> = BOX.iter().map(|face| Polygon::plain(face)).collect();
    // A hole runs the other way around from the face's outline.
    faces[0].loops.push((0..SIDES).map(low).collect());
    faces[1].loops.push((0..SIDES).rev().map(high).collect());
    for i in 0..SIDES {
        let wall = [low(i + 1), low(i), high(i), high(i + 1)];
        faces.push(Polygon::plain(&wall));
    }
    for (index, face) in faces.iter_mut().enumerate() {
        let mut drawn = number(0xD207, TAG);
        if index == 1 {
            drawn.extend(number(0xD107, RED));
        }
        face.more = record(0xD007, &drawn);
    }

    let tag = [id_of(TAG), record(0x8D3C, b"Cover"), record(0x8E3C, &[0])];
    let tags = record(0x993A, &record(0x8C3C, &tag.concat()));
    let red = record(0xC832, &[id_of(RED), record(0xCC32, b"Red")].concat());
    let root = record(0xF601, &shape(100, 500, &points, &faces));
    let entries = vec![
        material("Layer_Cover", [0, 0, 255]),
        material("Red", [200, 10, 20]),
    ];
    file(&[tags, red, root], entries)
}

/// A file name in `tests/fixtures/` and the function that writes it.
type Fixture = (&'static str, fn() -> Vec<u8>);

const FIXTURES: &[Fixture] = &[
    ("packed-box-group.skp", box_group),
    ("packed-mirrored-and-scaled.skp", mirrored_and_scaled),
    ("packed-nested-turns.skp", nested_turns),
    ("packed-tagged-plate.skp", tagged_plate),
];

#[test]
fn our_packed_fixtures_are_what_this_code_writes() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let update = std::env::var_os("UPDATE_FIXTURES").is_some();
    for (name, write) in FIXTURES {
        let bytes = write();
        let path = dir.join(name);
        if update {
            std::fs::write(&path, &bytes).unwrap();
        }
        let again = "run `UPDATE_FIXTURES=1 cargo test --test make_packed_fixtures`, \
                     and commit the file";
        let saved = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}; {again}"));
        assert!(
            saved == bytes,
            "{name} differs from what this code writes; {again}"
        );
    }
}
