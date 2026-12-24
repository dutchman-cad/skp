//! Text labels and guide lines in files from before SketchUp 2021, in shapes that OpenSKP's writer
//! doesn't write but SketchUp does. The bytes of the writer are changed here into those shapes, as
//! OpenSKP's own tests do. Also a model that ends early.

use dutchman_skp::{read, Document, Error, GuideShape, LeftOut, Limits, OlderFaces};
use openskp::create::{create, FaceOptions, GuideOptions};

fn find(bytes: &[u8], part: &[u8]) -> usize {
    let mut windows = bytes.windows(part.len());
    windows.position(|window| window == part).unwrap()
}

fn doubles(values: &[f64]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn square(x: f64) -> [[f64; 3]; 4] {
    [
        [x, 0.0, 0.0],
        [x + 10.0, 0.0, 0.0],
        [x + 10.0, 10.0, 0.0],
        [x, 10.0, 0.0],
    ]
}

fn parsed(bytes: &[u8]) -> openskp::SkpModel {
    openskp::parse_skp(bytes, &openskp::ParseOptions::default()).unwrap()
}

fn document(bytes: &[u8]) -> Document {
    read(bytes, &Limits::default()).unwrap()
}

/// How many faces the bodies at the model root have.
fn loose_faces(document: &Document) -> usize {
    let bodies = &document.parts[document.root.unwrap()].bodies;
    bodies.iter().map(|body| body.faces.len()).sum()
}

#[test]
fn what_follows_a_guide_line_is_read_when_it_was_written_before() {
    let mut skp = create();
    skp.add_face(&square(0.0), &FaceOptions::default()).unwrap();
    let guide = GuideOptions::default();
    skp.add_construction_line([0.0; 3], Some([12.0, 0.0, 0.0]), None, &guide)
        .unwrap();
    skp.add_face(&square(20.0), &FaceOptions::default())
        .unwrap();
    let whole = skp.to_bytes().unwrap();
    let edge = *parsed(&whole).root().edges.keys().next().unwrap() as u16;

    // The point, the direction, the start, and the end of the line, and then four bytes.
    let line = doubles(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 12.0]);
    let end = find(&whole, &line) + line.len();
    assert_eq!(whole[end..end + 4], [0; 4]);
    // The count of what is at the model root is just before the first edge.
    let count_at = find(&whole, b"\x05\x00CEdge") - 8;
    let count = u32::from_le_bytes(whole[count_at..count_at + 4].try_into().unwrap());
    assert_eq!(count, 2 + 8 + 1);

    for after in [[0, 0, 0, 0], [0xff, 0xff, 0, 0]] {
        // The first edge is listed once more, right after the line.
        let edge = edge.to_le_bytes();
        let mut bytes = [&whole[..end], &after, &edge, &whole[end + 4..]].concat();
        bytes[count_at..count_at + 4].copy_from_slice(&(count + 1).to_le_bytes());
        let document = document(&bytes);
        assert_eq!(loose_faces(&document), 2);
        assert_eq!(document.left_out, LeftOut::default());
        let guides = &document.parts[document.root.unwrap()].guides;
        let line = GuideShape::Line {
            through: [0.0; 3],
            direction: [1.0, 0.0, 0.0],
            ends: [Some([0.0; 3]), Some([12.0 * 25.4, 0.0, 0.0])],
        };
        assert!(guides.len() == 1 && guides[0].shape == line, "{guides:?}");
    }
}

#[test]
fn a_face_written_inside_the_text_label_on_it_is_read() {
    let mut skp = create();
    skp.add_face(&square(0.0), &FaceOptions::default()).unwrap();
    skp.add_text("Anchored", [7.0, 8.0, 9.0], [1.0, 2.0, 3.0])
        .unwrap();
    let whole = skp.to_bytes().unwrap();
    let face_number = *parsed(&whole).root().faces.keys().next().unwrap() as u16;

    // The record of the face, from the name of its class to that of the label.
    let start = find(&whole, b"\x05\x00CFace") - 4;
    let mut face = whole[start..find(&whole, b"\x05\x00CText") - 4].to_vec();
    // Each of its four edges names its loop, two numbers after the face, behind a zero byte. The
    // loop of the copy comes 13 numbers later: three classes, the face, the loop, and four edges
    // of the first face, and the classes and objects of the text and its font.
    let old = (face_number + 2).to_le_bytes();
    let new = (face_number + 2 + 13).to_le_bytes();
    let used: Vec<usize> = (0..face.len() - 2)
        .filter(|&at| face[at..at + 3] == [0, old[0], old[1]])
        .collect();
    assert_eq!(used.len(), 4);
    for at in used {
        face[at + 1..at + 3].copy_from_slice(&new);
    }

    // What the label points at: a free point, with an empty reference after it. It becomes the
    // middle of a face, written in place of the reference.
    let kind = |kind: u32| [kind.to_le_bytes(), 4u32.to_le_bytes()].concat();
    let free = [kind(1), doubles(&[7.0, 8.0, 9.0])].concat();
    let at = find(&whole, &free);
    let middle = [kind(7), doubles(&[0.5, 0.5, 0.0])].concat();
    let rest = &whole[at + free.len() + 2..];
    let bytes = [&whole[..at], &middle, &face, rest].concat();

    let document = document(&bytes);
    assert_eq!(loose_faces(&document), 1);
    assert_eq!(document.left_out, LeftOut::default());
    // The middle of the face, which is ten inches wide.
    let note = &document.parts[document.root.unwrap()].notes[0];
    assert_eq!(note.text, "Anchored");
    let middle = note.at.unwrap();
    let off = middle.iter().zip([127.0, 127.0, 0.0]);
    assert!(off.into_iter().all(|(a, b)| (a - b).abs() < 1e-6));
}

#[test]
fn faces_that_are_in_the_file_but_not_read_are_counted() {
    let mut skp = create();
    skp.add_face(&square(0.0), &FaceOptions::default()).unwrap();
    skp.add_face(&square(20.0), &FaceOptions::default())
        .unwrap();
    let whole = skp.to_bytes().unwrap();
    let all = OlderFaces {
        read: 2,
        in_file: 2,
    };
    assert_eq!(document(&whole).older_faces, Some(all));

    // The model says it holds less, so what comes after that is not read, and nothing is wrong.
    let count_at = find(&whole, b"\x05\x00CEdge") - 8;
    let count = u32::from_le_bytes(whole[count_at..count_at + 4].try_into().unwrap());
    assert_eq!(count, 2 + 8);
    let shortened = |count: u32| {
        let mut bytes = whole.clone();
        bytes[count_at..count_at + 4].copy_from_slice(&count.to_le_bytes());
        read(&bytes, &Limits::default())
    };
    let part = shortened(5).unwrap();
    assert_eq!(loose_faces(&part), 1);
    assert_eq!(part.older_faces, Some(OlderFaces { read: 1, ..all }));
    // Not one face is left: this is no empty file.
    assert_eq!(shortened(0), Err(Error::Incomplete { unread: 2 }));
}
