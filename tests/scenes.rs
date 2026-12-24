//! Scenes and the saved view, in files written record by record.

mod common;

use common::{camera, number, pack, placement, record, scenes, shape, Polygon, Saved, HEADER};
use dutchman_skp::{read, Document, Error, LeftOut, Limits, Projection};

/// Every property that a scene can save.
const ALL: u32 = 0x1ff;

const PLACE: [f64; 13] = [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1.];

const BOX: [[usize; 4]; 6] = [
    [0, 2, 3, 1],
    [4, 5, 7, 6],
    [0, 1, 5, 4],
    [2, 6, 7, 3],
    [0, 4, 6, 2],
    [1, 3, 7, 5],
];

/// The ID of the tag `Notes`.
const NOTES: u32 = 11;

/// A box in a component, which is placed twice, with these records beside them.
fn file(with_box: bool, more: &[Vec<u8>]) -> Vec<u8> {
    let corners: Vec<[f64; 3]> = (0..8)
        .map(|i| [i & 1, i >> 1 & 1, i >> 2].map(f64::from))
        .collect();
    let faces = BOX.map(|face| Polygon::plain(&face));
    let solid = if with_box {
        shape(100, 500, &corners, &faces)
    } else {
        Vec::new()
    };
    let block = [number(0xDE05, 1000), record(0x7E15, b"Box"), solid];
    let holder = [
        number(0xDE05, 1100),
        record(0x7E15, b"Holder"),
        placement(2100, 1000, &PLACE),
    ];
    let root = [placement(2000, 1100, &PLACE), placement(2001, 1100, &PLACE)];
    let tag = [
        record(0xDC05, &number(0xDE05, NOTES)),
        record(0x8D3C, b"Notes"),
        record(0x8E3C, &[0]),
    ];
    let tags = record(0x993A, &record(0x8C3C, &tag.concat()));
    let records = [
        record(0xF801, &record(0x983A, &tags)),
        record(0x7C15, &block.concat()),
        record(0x7C15, &holder.concat()),
        record(0xF601, &root.concat()),
        more.concat(),
    ];
    let model = record(0xF401, &records.concat());
    pack(&HEADER, &[(b"model.dat".to_vec(), model)])
}

fn two_scenes() -> Vec<u8> {
    let front = Saved {
        id: 5000,
        name: "Front",
        flags: ALL,
        camera: camera([0.0, -100.0, 0.0], [0.0; 3], [0.0, 0.0, 1.0], None),
        // A copy of the holder, the box in both of them, and an edge.
        hidden: &[2001, 2100, 108],
        hidden_tags: &[NOTES],
    };
    let plan = Saved {
        id: 5001,
        name: "Plan",
        flags: 0x001,
        camera: camera([0.0, 0.0, 100.0], [0.0; 3], [0.0, 1.0, 0.0], Some(8.0)),
        hidden: &[],
        hidden_tags: &[],
    };
    scenes(5001, &[front, plan])
}

fn document(more: &[Vec<u8>]) -> Document {
    read(&file(true, more), &Limits::default()).unwrap()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn the_scenes_of_a_packed_file_are_read() {
    let doc = document(&[two_scenes()]);
    assert_eq!(doc.left_out, LeftOut::default());
    let [front, plan] = &doc.scenes[..] else {
        panic!("{:?}", doc.scenes);
    };
    assert_eq!((front.name.as_str(), front.shown), ("Front", false));
    assert_eq!((plan.name.as_str(), plan.shown), ("Plan", true));

    let view = front.view.unwrap();
    assert!(near(view.eye[1], -2540.0), "{view:?}");
    assert_eq!(view.up, [0.0, 0.0, 1.0]);
    let expected = Projection::Perspective {
        field_of_view: 50.0,
    };
    assert_eq!(view.projection, expected);
    match plan.view.unwrap().projection {
        Projection::Parallel { height } => assert!(near(height, 203.2), "{height}"),
        other => panic!("{other:?}"),
    }

    assert_eq!(front.hidden_tags, Some(vec!["Notes".to_owned()]));
    // The instances are a holder, its box, the other holder, and its box.
    assert_eq!(front.hidden_instances, Some(vec![1, 2, 3]));
    assert_eq!(front.hidden_elsewhere, 1);
    assert_eq!((&plan.hidden_tags, &plan.hidden_instances), (&None, &None));
    assert_eq!(plan.hidden_elsewhere, 0);
}

#[test]
fn the_view_of_a_packed_file_is_read() {
    assert_eq!(document(&[]).view, None);
    let saved = camera([100.0, 0.0, 0.0], [0.0; 3], [0.0, 0.0, 1.0], None);
    let view = document(&[record(0xFA01, &saved)]).view.unwrap();
    assert!(near(view.eye[0], 2540.0), "{view:?}");
    assert_eq!(view.target, [0.0; 3]);
}

#[test]
fn a_file_with_scenes_and_no_faces_says_so() {
    let expected = LeftOut {
        scenes: 2,
        ..LeftOut::default()
    };
    let refused = read(&file(false, &[two_scenes()]), &Limits::default());
    assert_eq!(refused, Err(Error::NoFaces(expected)));
    let empty = read(&file(false, &[]), &Limits::default());
    assert_eq!(empty, Err(Error::Empty));
}
