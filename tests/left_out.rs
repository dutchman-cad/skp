//! What is left out is counted. Most files are written here with OpenSKP's writer for the format
//! from before SketchUp 2021, and the later format is written record by record.

mod common;

use common::{doubles, number, pack, record, shape, Polygon, HEADER};
use dutchman_skp::{read, DimensionText, Document, Error, GuideShape, Label, LeftOut, Limits};
use openskp::create::{
    create, DefinitionOptions, DimensionOptions, FaceOptions, GuideOptions, InstanceOptions,
    PolylineOptions, SkpBuilder, TextOptions, TextureMaterialOptions,
};

const SQUARE: [[f64; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [10.0, 0.0, 0.0],
    [10.0, 10.0, 0.0],
    [0.0, 10.0, 0.0],
];

const LINE: [[f64; 3]; 3] = [[0.0, 0.0, 20.0], [10.0, 0.0, 20.0], [10.0, 5.0, 20.0]];

fn document(mut skp: SkpBuilder) -> Result<Document, Error> {
    read(&skp.to_bytes().unwrap(), &Limits::default())
}

#[test]
fn each_kind_in_a_part_placed_three_times_counts_once() {
    let mut skp = create();
    // Only the signature of a picture: the pixels are never looked at here.
    let picture = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
    let options = TextureMaterialOptions::default();
    let oak = skp
        .add_texture_material_bytes("Oak", &picture, &options)
        .unwrap();
    let mut part = skp
        .add_component_definition("Part", &DefinitionOptions::default())
        .unwrap();
    let painted = FaceOptions {
        material: Some(oak),
        back_material: Some(oak),
        ..Default::default()
    };
    part.add_face(&SQUARE, &painted).unwrap();
    part.add_polyline(&LINE, &PolylineOptions::default())
        .unwrap();
    part.add_text("note", [0.0; 3], [1.0, 1.0, 1.0], &TextOptions::default())
        .unwrap();
    part.add_dimension([0.0; 3], [10.0, 0.0, 0.0], 3.0).unwrap();
    let guide = GuideOptions::default();
    part.add_construction_line([0.0; 3], None, Some([0.0, 0.0, 1.0]), &guide)
        .unwrap();
    part.add_construction_point([5.0, 5.0, 5.0], &guide)
        .unwrap();
    part.add_section_plane([0.0, 0.0, 1.0], [0.0, 0.0, 1.0])
        .unwrap();
    let part = part.close().unwrap();
    for x in [0.0, 100.0, 200.0] {
        let place = InstanceOptions {
            translation: [x, 0.0, 0.0],
            ..Default::default()
        };
        skp.add_instance(part, &place).unwrap();
    }
    let document = document(skp).unwrap();
    assert_eq!(document.instances.len(), 3);
    let expected = LeftOut {
        textures: 1,
        edges: 2,
        ..LeftOut::default()
    };
    assert_eq!(document.left_out, expected);
    let part = &document.parts[0];
    assert_eq!(part.notes[0].text, "note");
    let [dimension] = part.dimensions.as_slice() else {
        panic!("{:?}", part.dimensions);
    };
    assert_eq!(dimension.ends, [[0.0; 3], [254.0, 0.0, 0.0]]);
    assert!((dimension.length - 254.0).abs() < 1e-9);
    assert_eq!(dimension.text, DimensionText::Length);
    assert!(!dimension.hidden);
    let [point, line] = part.guides.as_slice() else {
        panic!("{:?}", part.guides);
    };
    assert_eq!(point.shape, GuideShape::Point([127.0; 3]));
    let endless = GuideShape::Line {
        through: [0.0; 3],
        direction: [0.0, 0.0, 1.0],
        ends: [None, None],
    };
    assert_eq!(line.shape, endless);
    let plane = &part.section_planes[0];
    assert_eq!(plane.normal, [0.0, 0.0, 1.0]);
    let [x, y, z] = plane.point;
    assert!(x == 0.0 && y == 0.0 && (z - 25.4).abs() < 1e-9);
    // OpenSKP doesn't read which one is active in this format.
    assert_eq!(plane.active, None);
}

#[test]
fn a_dimension_keeps_the_text_typed_for_it() {
    let mut skp = create();
    skp.add_face(&SQUARE, &FaceOptions::default()).unwrap();
    let options = DimensionOptions {
        hidden: true,
        text: "about a foot".into(),
        ..Default::default()
    };
    let (from, to) = ([0.0; 3], [10.0, 0.0, 0.0]);
    skp.add_dimension_with_options(from, to, [0.0, 3.0, 0.0], &options)
        .unwrap();
    let document = document(skp).unwrap();
    let found = &document.parts[document.root.unwrap()].dimensions[0];
    let typed = DimensionText::Typed("about a foot".into());
    assert_eq!(found.text, typed);
    assert!(found.hidden && (found.length - 254.0).abs() < 1e-9);
}

#[test]
fn a_file_with_only_a_text_says_so() {
    let mut skp = create();
    skp.add_text("note", [0.0; 3], [1.0, 1.0, 1.0]).unwrap();
    let expected = LeftOut {
        texts: 1,
        ..LeftOut::default()
    };
    assert_eq!(document(skp), Err(Error::NoFaces(expected)));
}

#[test]
fn texts_of_packed_files_are_returned_when_their_point_is_found() {
    let text = |words: &[u8], about: &[u8]| {
        let fields = [
            record(0xF155, words),
            record(0xF455, &record(0x0852, about)),
            record(0xF555, &doubles(&[0.0, 0.0, 2.0])),
        ];
        record(0xF055, &fields.concat())
    };
    let free = [number(0x0952, 1), record(0x0A52, &doubles(&[1.0; 3]))].concat();
    // A corner, without saying which.
    let lost = number(0x0952, 2);
    let document = packed(&[text(b"Here", &free), text(b"Nowhere", &lost)].concat()).unwrap();
    let expected = LeftOut {
        texts: 1,
        ..LeftOut::default()
    };
    assert_eq!(document.left_out, expected);
    let [note] = document.parts[0].notes.as_slice() else {
        panic!("{:?}", document.parts[0].notes);
    };
    assert_eq!((note.text.as_str(), note.at), ("Here", Some([25.4; 3])));
    let Some(Label::At([x, y, z])) = note.label else {
        panic!("{:?}", note.label);
    };
    assert!(x == 25.4 && y == 25.4 && (z - 76.2).abs() < 1e-9);
}

#[test]
fn a_file_with_only_lines_says_what_it_holds() {
    let mut skp = create();
    skp.add_polyline(&LINE, &PolylineOptions::default())
        .unwrap();
    let error = document(skp).unwrap_err();
    let expected = LeftOut {
        edges: 2,
        ..LeftOut::default()
    };
    assert_eq!(error, Error::NoFaces(expected));
    assert_eq!(
        error.to_string(),
        "there is nothing to convert: no faces were found in the model, only 2 edges"
    );
}

/// A packed file with a square face at the model root, and these records beside it.
fn packed(more: &[u8]) -> Result<Document, Error> {
    let mut root = shape(100, 500, &SQUARE, &[Polygon::plain(&[0, 1, 2, 3])]);
    root.extend(more);
    let model = record(0xF401, &record(0xF601, &root));
    let bytes = pack(&HEADER, &[(b"model.dat".to_vec(), model)]);
    read(&bytes, &Limits::default())
}

#[test]
fn section_planes_of_packed_files_are_returned_and_their_records_checked() {
    let plane = [
        number(0xDE05, 900),
        record(0x5D44, &doubles(&[0.0, 0.0, 1.0, -5.0])),
        record(0x5E44, b"Section"),
        record(0x5F44, b"1"),
    ];
    let whole = record(0x9313, &record(0x5C44, &plane.concat()));
    let active = record(0x9413, &900_u16.to_le_bytes());
    for (more, wanted) in [(&[][..], false), (&active[..], true)] {
        let document = packed(&[&whole[..], more].concat()).unwrap();
        assert_eq!(document.left_out, LeftOut::default());
        let [plane] = document.parts[0].section_planes.as_slice() else {
            panic!("{:?}", document.parts[0].section_planes);
        };
        assert_eq!(plane.name.as_deref(), Some("Section"));
        assert_eq!(plane.symbol.as_deref(), Some("1"));
        assert_eq!(plane.active, Some(wanted));
        assert_eq!(
            (plane.point, plane.normal),
            ([0.0, 0.0, 127.0], [0.0, 0.0, 1.0])
        );
    }

    // The last record of the plane says it is longer than what holds it.
    let mut damaged = whole;
    let length = damaged.len() - 5;
    damaged[length] += 1;
    assert!(matches!(packed(&damaged), Err(Error::Unreadable(_))));
}

#[test]
fn dimensions_of_packed_files_count_when_an_end_is_not_found() {
    let free = [number(0x0952, 1), record(0x0A52, &doubles(&[1.0; 3]))].concat();
    // An end on a corner, without saying which.
    let lost = number(0x0952, 2);
    let end = |tag, what: &[u8]| record(tag, &record(0x0852, what));
    let dimension = |b: &[u8]| record(0xCC5B, &[end(0xCD5B, &free), end(0xCE5B, b)].concat());
    let both = [dimension(&free), dimension(&lost)].concat();
    let expected = LeftOut {
        dimensions: 1,
        ..LeftOut::default()
    };
    let document = packed(&both).unwrap();
    assert_eq!(document.left_out, expected);
    let [found] = document.parts[0].dimensions.as_slice() else {
        panic!("{:?}", document.parts[0].dimensions);
    };
    assert_eq!((found.ends, found.length), ([[25.4; 3]; 2], 0.0));
    assert_eq!(found.text, DimensionText::Unknown);
}
