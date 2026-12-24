//! Two rooms written with OpenSKP's writer, read back: the wall between them has paint on both
//! sides in a real file.

use dutchman_skp::{read, read_with, Limits, Options};
use openskp::create::{create, FaceOptions, GroupOptions};

const RED: [u8; 4] = [200, 10, 20, 255];
const BLUE: [u8; 4] = [10, 20, 200, 255];

/// The sides of two unit boxes next to each other, turned outward, and the wall between them,
/// which looks along x. Corners are given by x + 3 y + 6 z.
const SIDES: [[usize; 4]; 10] = [
    [0, 3, 4, 1],
    [1, 4, 5, 2],
    [6, 7, 10, 9],
    [7, 8, 11, 10],
    [0, 1, 7, 6],
    [1, 2, 8, 7],
    [3, 9, 10, 4],
    [4, 10, 11, 5],
    [0, 6, 9, 3],
    [2, 5, 11, 8],
];
const WALL: [usize; 4] = [1, 4, 10, 7];

fn two_rooms() -> Vec<u8> {
    let mut skp = create();
    let red = skp.add_material("Red", [200, 10, 20], None).unwrap();
    let blue = skp.add_material("Blue", [10, 20, 200], None).unwrap();
    let mut group = skp.add_group(&GroupOptions::default()).unwrap();
    let place = |i: usize| [i % 3, i / 3 % 2, i / 6].map(|value| value as f64);
    for side in SIDES {
        group
            .add_face(&side.map(place), &FaceOptions::default())
            .unwrap();
    }
    let painted = FaceOptions {
        material: Some(red),
        back_material: Some(blue),
        ..Default::default()
    };
    group.add_face(&WALL.map(place), &painted).unwrap();
    group.close().unwrap();
    skp.to_bytes().unwrap()
}

#[test]
fn a_file_with_two_rooms_is_divided_only_when_asked_for() {
    let bytes = two_rooms();
    let limits = Limits::default();
    let plain = read(&bytes, &limits).unwrap();
    assert_eq!(plain.parts[0].bodies.len(), 1);
    assert!(!plain.parts[0].bodies[0].closed);
    let options = Options {
        cells: true,
        ..Options::default()
    };
    let divided = read_with(&bytes, &limits, &options).unwrap();
    let bodies = &divided.parts[0].bodies;
    assert_eq!(bodies.len(), 2);
    assert!(bodies.iter().all(|body| body.closed));
    assert_eq!(divided.cells.shared_faces, 1);
    // Each room has the paint of the side that looks out of it.
    let paint = |body: &dutchman_skp::Body| {
        let colors = body.faces.iter().filter_map(|face| face.color);
        colors.collect::<Vec<_>>()
    };
    assert_eq!(paint(&bodies[0]), [RED]);
    assert_eq!(paint(&bodies[1]), [BLUE]);
}
