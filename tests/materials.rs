//! The list of materials, and which one faces and placements have, on files written here with
//! OpenSKP's writer and read back.

use dutchman_skp::{read, Limits};
use openskp::create::{create, FaceOptions, GroupOptions, TextureMaterialOptions};

/// Two squares side by side.
const LEFT: [[f64; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
    [1.0, 1.0, 0.0],
    [0.0, 1.0, 0.0],
];
const RIGHT: [[f64; 3]; 4] = [
    [1.0, 0.0, 0.0],
    [2.0, 0.0, 0.0],
    [2.0, 1.0, 0.0],
    [1.0, 1.0, 0.0],
];

fn on(material: i32) -> FaceOptions {
    FaceOptions {
        material: Some(material),
        ..Default::default()
    }
}

#[test]
fn faces_and_placements_name_their_material() {
    let mut skp = create();
    // Only the signature of a picture: the pixels are never looked at here.
    let picture = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
    let options = TextureMaterialOptions::default();
    skp.add_material("Not used", [9, 9, 9], None).unwrap();
    let oak = skp
        .add_texture_material_bytes("Oak", &picture, &options)
        .unwrap();
    let glass = skp.add_material("Glass", [1, 2, 3], Some(0.25)).unwrap();
    let mut group = skp
        .add_group(&GroupOptions {
            material: Some(glass),
            ..Default::default()
        })
        .unwrap();
    group.add_face(&LEFT, &on(oak)).unwrap();
    let apart = RIGHT.map(|[x, y, _]| [x + 5.0, y, 0.0]);
    group.add_face(&apart, &FaceOptions::default()).unwrap();
    group.close().unwrap();
    let doc = read(&skp.to_bytes().unwrap(), &Limits::default()).unwrap();

    let names: Vec<_> = doc.materials.iter().map(|m| m.name.as_str()).collect();
    let at = |name: &str| names.iter().position(|&found| found == name);
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(at("Not used").is_some());
    let clear = &doc.materials[at("Glass").unwrap()];
    assert_eq!((clear.color, clear.picture), ([1, 2, 3, 64], false));
    assert!((clear.opacity - 0.25).abs() < 1e-9);
    assert!(doc.materials[at("Oak").unwrap()].picture);

    let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
    for doc in [&doc, &rigid] {
        assert_eq!(doc.instances[0].material, at("Glass"));
        let faces = doc.parts[0].bodies.iter().flat_map(|body| &body.faces);
        let found: Vec<_> = faces.map(|face| face.material).collect();
        assert_eq!(found, [at("Oak"), None]);
        for face in doc.parts[0].bodies.iter().flat_map(|body| &body.faces) {
            let color = face.material.map(|index| doc.materials[index].color);
            assert_eq!(face.color, color);
        }
    }
}

#[test]
fn faces_of_two_materials_with_one_color_stay_apart() {
    for (same, faces) in [(true, 1), (false, 2)] {
        let mut skp = create();
        let one = skp.add_material("One", [7, 7, 7], None).unwrap();
        let two = skp.add_material("Two", [7, 7, 7], None).unwrap();
        skp.add_face(&LEFT, &on(one)).unwrap();
        skp.add_face(&RIGHT, &on(if same { one } else { two }))
            .unwrap();
        let doc = read(&skp.to_bytes().unwrap(), &Limits::default()).unwrap();
        let body = &doc.parts[0].bodies[0];
        assert_eq!(body.faces.len(), faces);
        assert!(body.faces.iter().all(|face| face.material.is_some()));
    }
}
