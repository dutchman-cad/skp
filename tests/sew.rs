//! Pieces of one solid in groups of their own, on files written here with OpenSKP's writer.

use dutchman_skp::{read, read_with, Document, Limits, Options};
use openskp::create::{create, FaceOptions, GroupOptions};

type Paint = [u8; 4];

const RED: Paint = [200, 10, 20, 255];
const BLUE: Paint = [10, 20, 200, 255];
const GREEN: Paint = [20, 200, 10, 255];

/// The corners of a one-inch box. Each face runs counterclockwise seen from outside.
const BOX: [[usize; 4]; 6] = [
    [0, 2, 3, 1],
    [4, 5, 7, 6],
    [0, 1, 5, 4],
    [2, 6, 7, 3],
    [0, 4, 6, 2],
    [1, 3, 7, 5],
];

/// A box as six groups. The first has a red front and a blue back, the second a green placement, and
/// the third is painted red in front and placed green.
fn file(over: bool) -> Vec<u8> {
    let mut skp = create();
    let red = skp.add_material("Red", [200, 10, 20], None).unwrap();
    let blue = skp.add_material("Blue", [10, 20, 200], None).unwrap();
    let green = skp.add_material("Green", [20, 200, 10], None).unwrap();
    for (index, corners) in BOX.iter().enumerate() {
        let mut points = corners.map(|i| [i & 1, i >> 1 & 1, i >> 2].map(|bit| bit as f64));
        if over && index == 0 {
            points.reverse();
        }
        let options = GroupOptions {
            material: matches!(index, 1 | 2).then_some(green),
            ..Default::default()
        };
        let mut group = skp.add_group(&options).unwrap();
        let options = FaceOptions {
            material: matches!(index, 0 | 2).then_some(red),
            back_material: (index == 0).then_some(blue),
            ..Default::default()
        };
        group.add_face(&points, &options).unwrap();
        group.close().unwrap();
    }
    skp.to_bytes().unwrap()
}

fn sewn(bytes: &[u8]) -> Document {
    let options = Options {
        sew: true,
        ..Options::default()
    };
    read_with(bytes, &Limits::default(), &options).unwrap()
}

#[test]
fn each_face_keeps_the_color_it_shows() {
    // Turned over, the back of the first face is outside.
    for (over, first) in [(false, RED), (true, BLUE)] {
        let doc = sewn(&file(over));
        assert_eq!((doc.sewn.pieces, doc.sewn.bodies), (6, 1));
        assert_eq!(doc.instances.len(), 1);
        assert_eq!(doc.instances[0].color, None);
        let body = &doc.parts[doc.instances[0].part].bodies[0];
        assert!(body.closed);
        let colors: Vec<_> = body.faces.iter().map(|face| face.color).collect();
        let wanted = [Some(first), Some(GREEN), Some(RED), None, None, None];
        assert_eq!(colors, wanted);
    }
}

#[test]
fn without_the_option_nothing_changes() {
    let bytes = file(false);
    let doc = read(&bytes, &Limits::default()).unwrap();
    assert_eq!(doc.parts.len(), 6);
    assert_eq!((doc.sewn.pieces, doc.sewn.bodies), (0, 0));
    let bodies = doc.parts.iter().flat_map(|part| &part.bodies);
    assert!(bodies.clone().count() == 6 && bodies.clone().all(|body| !body.closed));
    let plain = read_with(&bytes, &Limits::default(), &Options::default()).unwrap();
    assert_eq!(doc, plain);
}
