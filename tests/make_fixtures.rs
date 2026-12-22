//! The test files we make ourselves, written with OpenSKP's writer. Each one in `tests/fixtures/`
//! must match what this code writes; `UPDATE_FIXTURES=1 cargo test --test make_fixtures` rewrites
//! them. The expected values beside them are worked out by hand from the dimensions here.

use openskp::create::{create, FaceOptions, GroupOptions, SkpBuilder};
use std::path::Path;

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
    let [x, y, z] = size;
    let corner = |i: usize| {
        let on = |bit: usize, value: f64| if i & bit == 0 { 0.0 } else { value };
        mm([on(1, x), on(2, y), on(4, z)])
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

/// A file name in `tests/fixtures/` and the function that writes it.
type Fixture = (&'static str, fn() -> Vec<u8>);

const FIXTURES: &[Fixture] = &[("box-group.skp", box_group)];

#[test]
fn our_fixtures_are_what_this_code_writes() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for (name, write) in FIXTURES {
        let bytes = write();
        let path = dir.join(name);
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(&path, &bytes).unwrap();
        }
        let saved = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(saved == bytes, "{name} differs from what this code writes");
    }
}
