//! Paint, on files written here with OpenSKP's writer and read back.

use dutchman_skp::{Document, Limits};
use openskp::create::{create, FaceOptions, GroupOptions};

type Paint = Option<[u8; 4]>;

const RED: Paint = Some([200, 10, 20, 255]);
/// Half as opaque as the others.
const BLUE: Paint = Some([10, 20, 200, 64]);
const GREEN: Paint = Some([20, 200, 10, 255]);

/// The corners of a one-inch box. Each face runs counterclockwise seen from outside.
const BOX: [[usize; 4]; 6] = [
    [0, 2, 3, 1],
    [4, 5, 7, 6],
    [0, 1, 5, 4],
    [2, 6, 7, 3],
    [0, 4, 6, 2],
    [1, 3, 7, 5],
];

struct Group {
    faces: usize,
    inside_out: bool,
    front: bool,
    back: bool,
    whole: bool,
}

/// The first `faces` faces of a box in a group, with red fronts, blue backs, and green paint on
/// the group, as asked.
fn read(group: &Group) -> Document {
    let mut skp = create();
    let red = skp.add_material("Red", [200, 10, 20], None).unwrap();
    let blue = skp.add_material("Blue", [10, 20, 200], Some(0.25)).unwrap();
    let green = skp.add_material("Green", [20, 200, 10], None).unwrap();
    let mut out = skp
        .add_group(&GroupOptions {
            material: group.whole.then_some(green),
            ..Default::default()
        })
        .unwrap();
    for corners in &BOX[..group.faces] {
        let mut points = corners.map(|i| [i & 1, i >> 1 & 1, i >> 2].map(|bit| bit as f64));
        if group.inside_out {
            points.reverse();
        }
        let options = FaceOptions {
            material: group.front.then_some(red),
            back_material: group.back.then_some(blue),
            ..Default::default()
        };
        out.add_face(&points, &options).unwrap();
    }
    out.close().unwrap();
    dutchman_skp::read(&skp.to_bytes().unwrap(), &Limits::default()).unwrap()
}

/// The one color all faces have.
fn color(doc: &Document) -> Paint {
    let faces: Vec<_> = doc.parts[0].bodies[0].all_faces().collect();
    assert!(faces.iter().all(|face| face.color == faces[0].color));
    faces[0].color
}

#[test]
fn a_closed_body_shows_the_paint_on_its_outside() {
    for (inside_out, front, back, wanted) in [
        (false, true, true, RED),
        (false, false, true, None),
        (true, true, true, BLUE),
        (true, true, false, None),
    ] {
        let doc = read(&Group {
            faces: 6,
            inside_out,
            front,
            back,
            whole: false,
        });
        assert!(doc.parts[0].bodies[0].closed);
        assert_eq!(color(&doc), wanted, "{inside_out} {front} {back}");
    }
}

#[test]
fn an_open_body_shows_its_front_and_then_its_back() {
    // One face has no outside. In a box inside out, one looks at the fronts from within, as in a
    // room.
    for (faces, inside_out) in [(1, false), (1, true), (3, true), (5, true)] {
        for (front, back, wanted) in [
            (true, true, RED),
            (true, false, RED),
            (false, true, BLUE),
            (false, false, None),
        ] {
            let doc = read(&Group {
                faces,
                inside_out,
                front,
                back,
                whole: false,
            });
            assert!(!doc.parts[0].bodies[0].closed);
            assert_eq!(color(&doc), wanted, "{faces} {inside_out} {front} {back}");
        }
    }
}

#[test]
fn an_open_body_whose_fronts_look_out_does_not_show_its_backs() {
    for (front, back, wanted) in [
        (true, true, RED),
        (true, false, RED),
        (false, true, None),
        (false, false, None),
    ] {
        // Three sides are the bottom, the top, and one between them.
        for faces in [3, 4, 5] {
            let doc = read(&Group {
                faces,
                inside_out: false,
                front,
                back,
                whole: false,
            });
            assert!(!doc.parts[0].bodies[0].closed);
            assert_eq!(color(&doc), wanted, "{faces} {front} {back}");
        }
    }
}

/// Whatever rounding makes of the volume between them.
#[test]
fn two_faces_on_each_other_show_their_backs() {
    for turn in 0..40 {
        let at = |x: i32, y: i32, z: i32| [x, y, z].map(|value| f64::from(value % 23));
        let mut points = [
            at(4 + turn, 5 * turn, 9),
            at(13, 13 + 3 * turn, 3 + turn),
            at(1 + 7 * turn, 19, 19 + turn),
        ];
        let mut skp = create();
        let blue = skp.add_material("Blue", [10, 20, 200], Some(0.25)).unwrap();
        let mut out = skp.add_group(&GroupOptions::default()).unwrap();
        for _ in 0..2 {
            let options = FaceOptions {
                back_material: Some(blue),
                ..Default::default()
            };
            out.add_face(&points, &options).unwrap();
            points.reverse();
        }
        out.close().unwrap();
        let doc = dutchman_skp::read(&skp.to_bytes().unwrap(), &Limits::default()).unwrap();
        assert!(!doc.parts[0].bodies[0].closed);
        assert_eq!(color(&doc), BLUE, "{points:?}");
    }
}

#[test]
fn paint_on_a_group_stays_on_its_placement() {
    for (whole, wanted) in [(true, GREEN), (false, None)] {
        let doc = read(&Group {
            faces: 6,
            inside_out: false,
            front: false,
            back: false,
            whole,
        });
        assert_eq!(doc.instances[0].color, wanted);
        assert_eq!(color(&doc), None);
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        assert_eq!(rigid.instances[0].color, wanted);
    }
}

#[test]
fn a_cavity_shows_the_paint_on_the_side_that_looks_into_it() {
    for (front, back, wanted) in [(true, true, RED), (false, true, None)] {
        let mut skp = create();
        let red = skp.add_material("Red", [200, 10, 20], None).unwrap();
        let blue = skp.add_material("Blue", [10, 20, 200], Some(0.25)).unwrap();
        let mut out = skp.add_group(&GroupOptions::default()).unwrap();
        for (low, size, cavity) in [(0.0, 10.0, false), (4.0, 2.0, true)] {
            for corners in &BOX {
                let mut points =
                    corners.map(|i| [i & 1, i >> 1 & 1, i >> 2].map(|bit| low + size * bit as f64));
                if cavity {
                    points.reverse();
                }
                let options = FaceOptions {
                    material: (cavity && front).then_some(red),
                    back_material: (cavity && back).then_some(blue),
                    ..Default::default()
                };
                out.add_face(&points, &options).unwrap();
            }
        }
        out.close().unwrap();
        let doc = dutchman_skp::read(&skp.to_bytes().unwrap(), &Limits::default()).unwrap();
        let body = &doc.parts[0].bodies[0];
        assert_eq!((body.faces.len(), body.cavities.len()), (6, 1));
        assert!(body.cavities[0]
            .faces
            .iter()
            .all(|face| face.color == wanted));
        assert!(body.faces.iter().all(|face| face.color.is_none()));
    }
}
