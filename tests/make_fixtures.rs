//! The test files we make ourselves, written with OpenSKP's writer. Each one in `tests/fixtures/`
//! must match what this code writes; `UPDATE_FIXTURES=1 cargo test --test make_fixtures` rewrites
//! them. The expected values beside them are worked out by hand from the dimensions here.

use openskp::create::{
    create, ComponentDefinitionBuilder, DefinitionHandle, DefinitionOptions, FaceOptions,
    GroupOptions, InstanceOptions, LayerOptions, Matrix3x3, PolylineOptions, SkpBuilder,
};
use std::f64::consts::FRAC_PI_2;
use std::path::Path;

#[path = "common/turn.rs"]
mod turn;
use turn::TURN;

type Point = [f64; 3];

/// Millimeters to the inches SketchUp stores.
fn mm(point: Point) -> Point {
    point.map(|value| value / 25.4)
}

fn new_file() -> SkpBuilder {
    let mut skp = create();
    skp.use_deterministic_ids(1_700_000_000);
    skp
}

/// The six faces of a box from the origin to `size`, seen counterclockwise from outside.
fn box_faces(size: Point) -> Vec<Vec<Point>> {
    box_faces_at([0.0; 3], size)
}

/// The six faces of a box of `size` with its lowest corner at `from`: bottom, top, the two along
/// x, and then the two along y.
fn box_faces_at(from: Point, size: Point) -> Vec<Vec<Point>> {
    let corner = |i: usize| {
        let on = |axis: usize| {
            let far = i & (1 << axis) != 0;
            from[axis] + if far { size[axis] } else { 0.0 }
        };
        mm([on(0), on(1), on(2)])
    };
    [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ]
    .iter()
    .map(|face| face.iter().map(|&i| corner(i)).collect())
    .collect()
}

fn add(part: &mut ComponentDefinitionBuilder, faces: &[Vec<Point>], options: &FaceOptions) {
    for face in faces {
        part.add_face(face, options).unwrap();
    }
}

fn group(skp: &mut SkpBuilder, options: GroupOptions, faces: &[Vec<Point>]) {
    let mut group = skp.add_group(&options).unwrap();
    add(&mut group, faces, &FaceOptions::default());
    group.close().unwrap();
}

fn component(skp: &mut SkpBuilder, name: &str, faces: &[Vec<Point>]) -> DefinitionHandle {
    let mut part = skp
        .add_component_definition(name, &DefinitionOptions::default())
        .unwrap();
    add(&mut part, faces, &FaceOptions::default());
    part.close().unwrap()
}

/// A placement moved by `to` millimeters.
fn moved(to: Point) -> InstanceOptions {
    InstanceOptions {
        translation: mm(to),
        ..Default::default()
    }
}

/// A 100 x 60 x 40 mm box in a group moved by 10, 20, 30 mm.
fn box_group() -> Vec<u8> {
    let mut skp = new_file();
    let mut group = skp
        .add_group(&GroupOptions {
            name: Some("Box".into()),
            translation: mm([10.0, 20.0, 30.0]),
            ..Default::default()
        })
        .unwrap();
    for face in box_faces([100.0, 60.0, 40.0]) {
        group.add_face(&face, &FaceOptions::default()).unwrap();
    }
    group.close().unwrap();
    skp.to_bytes().unwrap()
}

/// A 90 x 50 x 8 mm plate with a 24-sided hole of radius 12 mm through it, centered at 25, 20.
fn holed_plate() -> Vec<u8> {
    let ring = |z: f64| -> Vec<Point> {
        TURN.iter()
            .map(|(sin, cos)| mm([25.0 + 12.0 * cos, 20.0 + 12.0 * sin, z]))
            .collect()
    };
    let (low, high) = (ring(0.0), ring(8.0));
    let mut skp = new_file();
    let mut plate = skp.add_group(&GroupOptions::default()).unwrap();
    for (index, face) in box_faces([90.0, 50.0, 8.0]).iter().enumerate() {
        // Only the bottom and the top, which come first, are pierced.
        let holes = match index {
            0 => vec![low.clone()],
            1 => vec![high.clone()],
            _ => Vec::new(),
        };
        let options = FaceOptions {
            holes,
            ..Default::default()
        };
        plate.add_face(face, &options).unwrap();
    }
    for (i, &corner) in low.iter().enumerate() {
        let j = (i + 1) % low.len();
        let wall = [corner, high[i], high[j], low[j]];
        plate.add_face(&wall, &FaceOptions::default()).unwrap();
    }
    plate.close().unwrap();
    skp.to_bytes().unwrap()
}

/// One 30 x 20 x 10 mm component placed three times.
fn three_blocks() -> Vec<u8> {
    let mut skp = new_file();
    let block = component(&mut skp, "Block", &box_faces([30.0, 20.0, 10.0]));
    for to in [[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [0.0, 70.0, 5.0]] {
        skp.add_instance(block, &moved(to)).unwrap();
    }
    skp.to_bytes().unwrap()
}

/// A 10 x 4 x 2 mm box nested three deep, each placement turned a quarter turn about another axis:
/// the box about y in the arm, the arm about x in the assembly, and the assembly about z.
fn nested_turns() -> Vec<u8> {
    let turned = |axis: Point, to: Point| InstanceOptions {
        rotation: Some((axis, FRAC_PI_2)),
        ..moved(to)
    };
    let mut skp = new_file();
    let tip = component(&mut skp, "Tip", &box_faces([10.0, 4.0, 2.0]));
    let mut holder = |name: &str, held: DefinitionHandle, place: InstanceOptions| {
        let mut part = skp
            .add_component_definition(name, &DefinitionOptions::default())
            .unwrap();
        part.add_instance(held, &place).unwrap();
        part.close().unwrap()
    };
    let arm = holder("Arm", tip, turned([0.0, 1.0, 0.0], [5.0, 7.0, 9.0]));
    let assembly = holder("Assembly", arm, turned([1.0, 0.0, 0.0], [40.0, 50.0, 60.0]));
    let place = turned([0.0, 0.0, 1.0], [100.0, 200.0, 300.0]);
    skp.add_instance(assembly, &place).unwrap();
    skp.to_bytes().unwrap()
}

/// A wedge, 30 mm along x, 20 mm along y, and 10 mm high, placed as it is, mirrored, at twice the
/// size, and at another scale along each axis.
fn mirrored_and_scaled() -> Vec<u8> {
    let at = |x: f64, y: f64, z: f64| mm([x, y, z]);
    let (a, b, c) = (at(0.0, 0.0, 0.0), at(30.0, 0.0, 0.0), at(0.0, 20.0, 0.0));
    let (d, e, f) = (at(0.0, 0.0, 10.0), at(30.0, 0.0, 10.0), at(0.0, 20.0, 10.0));
    let faces = [
        vec![a, c, b],
        vec![d, e, f],
        vec![a, b, e, d],
        vec![b, c, f, e],
        vec![c, a, d, f],
    ];
    let scaled = |[x, y, z]: Point, to: Point| {
        let matrix: Matrix3x3 = [x, 0.0, 0.0, 0.0, y, 0.0, 0.0, 0.0, z];
        InstanceOptions {
            matrix3x3: Some(matrix),
            ..moved(to)
        }
    };
    let mut skp = new_file();
    let wedge = component(&mut skp, "Wedge", &faces);
    for place in [
        moved([0.0; 3]),
        scaled([-1.0, 1.0, 1.0], [-50.0, 5.0, 0.0]),
        scaled([2.0, 2.0, 2.0], [100.0, 0.0, 0.0]),
        scaled([1.5, 3.0, 0.5], [0.0, 100.0, 40.0]),
    ] {
        skp.add_instance(wedge, &place).unwrap();
    }
    skp.to_bytes().unwrap()
}

/// A 60 x 35 x 20 mm box without its top.
fn open_box() -> Vec<u8> {
    let mut faces = box_faces([60.0, 35.0, 20.0]);
    faces.remove(1);
    let mut skp = new_file();
    group(&mut skp, GroupOptions::default(), &faces);
    skp.to_bytes().unwrap()
}

/// An 80 x 60 x 40 mm box with a sealed 50 x 40 x 20 mm hollow, its lowest corner at 10, 5, 8.
/// The faces of the hollow look into it.
fn hollow_box() -> Vec<u8> {
    let mut faces = box_faces([80.0, 60.0, 40.0]);
    let mut hollow = box_faces_at([10.0, 5.0, 8.0], [50.0, 40.0, 20.0]);
    hollow.iter_mut().for_each(|face| face.reverse());
    faces.extend(hollow);
    let mut skp = new_file();
    group(&mut skp, GroupOptions::default(), &faces);
    skp.to_bytes().unwrap()
}

/// Four boxes: in a hidden group, in a group on a switched-off tag, with faces on a tag that is
/// on, and with faces on the switched-off tag.
///
/// A file in this format gives a face only the number of its tag. The name comes from an edge with
/// the same tag, so each tagged box has one edge on its tag.
fn hidden_and_tagged() -> Vec<u8> {
    let mut skp = new_file();
    let frame = skp.add_layer("Frame", &LayerOptions::default()).unwrap();
    let off = LayerOptions {
        hidden: true,
        ..Default::default()
    };
    let notes = skp.add_layer("Notes", &off).unwrap();
    let hidden = GroupOptions {
        hidden: true,
        ..Default::default()
    };
    group(&mut skp, hidden, &box_faces([10.0, 20.0, 30.0]));
    let on_notes = GroupOptions {
        layer: Some(notes),
        ..Default::default()
    };
    let faces = box_faces_at([50.0, 0.0, 0.0], [15.0, 10.0, 5.0]);
    group(&mut skp, on_notes, &faces);
    for (tag, from, size) in [
        (frame, [0.0, 60.0, 0.0], [25.0, 12.0, 8.0]),
        (notes, [90.0, 40.0, 0.0], [6.0, 7.0, 9.0]),
    ] {
        let mut part = skp.add_group(&GroupOptions::default()).unwrap();
        let edge = [mm(from), mm([from[0] + size[0], from[1], from[2]])];
        let line = PolylineOptions {
            layer: Some(tag),
            ..Default::default()
        };
        part.add_polyline(&edge, &line).unwrap();
        let options = FaceOptions {
            layer: Some(tag),
            ..Default::default()
        };
        add(&mut part, &box_faces_at(from, size), &options);
        part.close().unwrap();
    }
    skp.to_bytes().unwrap()
}

/// A 40 x 25 x 15 mm box with a red top, a see-through blue face at its far x end, and paint on
/// the back of its bottom, which can't be seen. Beside it, a 20 x 10 x 5 mm box in a green group.
fn painted() -> Vec<u8> {
    let mut skp = new_file();
    let red = skp.add_material("Red", [200, 10, 20], None).unwrap();
    let blue = skp.add_material("Blue", [10, 20, 200], Some(0.25)).unwrap();
    let green = skp.add_material("Green", [20, 200, 10], None).unwrap();
    let mut part = skp.add_group(&GroupOptions::default()).unwrap();
    for (index, face) in box_faces([40.0, 25.0, 15.0]).iter().enumerate() {
        let options = FaceOptions {
            material: match index {
                1 => Some(red),
                5 => Some(blue),
                _ => None,
            },
            back_material: (index == 0).then_some(red),
            ..Default::default()
        };
        part.add_face(face, &options).unwrap();
    }
    part.close().unwrap();
    let whole = GroupOptions {
        material: Some(green),
        translation: mm([60.0, 0.0, 0.0]),
        ..Default::default()
    };
    group(&mut skp, whole, &box_faces([20.0, 10.0, 5.0]));
    skp.to_bytes().unwrap()
}

/// Two boxes apart in one group: 30 x 20 x 10 mm at the origin, and 15 x 25 x 35 mm at 50, 5, 2.
fn two_boxes() -> Vec<u8> {
    let mut faces = box_faces([30.0, 20.0, 10.0]);
    faces.extend(box_faces_at([50.0, 5.0, 2.0], [15.0, 25.0, 35.0]));
    let mut skp = new_file();
    group(&mut skp, GroupOptions::default(), &faces);
    skp.to_bytes().unwrap()
}

/// A file name in `tests/fixtures/` and the function that writes it.
type Fixture = (&'static str, fn() -> Vec<u8>);

const FIXTURES: &[Fixture] = &[
    ("box-group.skp", box_group),
    ("holed-plate.skp", holed_plate),
    ("three-blocks.skp", three_blocks),
    ("nested-turns.skp", nested_turns),
    ("mirrored-and-scaled.skp", mirrored_and_scaled),
    ("open-box.skp", open_box),
    ("hollow-box.skp", hollow_box),
    ("hidden-and-tagged.skp", hidden_and_tagged),
    ("painted.skp", painted),
    ("two-boxes.skp", two_boxes),
];

#[test]
fn our_fixtures_are_what_this_code_writes() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut different = Vec::new();
    for (name, write) in FIXTURES {
        let bytes = write();
        let path = dir.join(name);
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(&path, &bytes).unwrap();
        }
        let saved = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        if saved != bytes {
            different.push(name);
        }
    }
    assert!(
        different.is_empty(),
        "{different:?} differ from what this code writes"
    );
}
