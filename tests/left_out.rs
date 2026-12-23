//! What is left out is counted. The files are written here with OpenSKP's writer, which writes the
//! format from before SketchUp 2021.

use dutchman_skp::{read, Document, Error, LeftOut, Limits};
use openskp::create::{
    create, DefinitionOptions, FaceOptions, GuideOptions, InstanceOptions, PolylineOptions,
    SkpBuilder, TextOptions, TextureMaterialOptions,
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
        texts: 1,
        dimensions: 1,
        guides: 2,
        section_planes: 1,
        ..LeftOut::default()
    };
    assert_eq!(document.left_out, expected);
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
