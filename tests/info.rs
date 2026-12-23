//! What a file says about itself and its definitions, read from files made here.

use dutchman_skp::{Document, Limits};
use openskp::create::{create, DefinitionOptions, FaceOptions, InstanceOptions};

const GUID: &str = "0123456789ABCDEF0123456789ABCDEF";

/// A component with a GUID, placed twice at its own size and once at twice that, beside a loose
/// face.
fn read() -> Document {
    let mut skp = create();
    skp.use_deterministic_ids(1_700_000_000);
    let options = DefinitionOptions {
        guid: GUID.into(),
        ..Default::default()
    };
    let corners = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let mut part = skp.add_component_definition("Tile", &options).unwrap();
    part.add_face(&corners, &FaceOptions::default()).unwrap();
    let tile = part.close().unwrap();
    for (at, scale) in [(0.0, 1.0), (5.0, 1.0), (10.0, 2.0)] {
        let options = InstanceOptions {
            translation: [at, 0.0, 0.0],
            matrix3x3: Some([scale, 0.0, 0.0, 0.0, scale, 0.0, 0.0, 0.0, scale]),
            ..Default::default()
        };
        skp.add_instance(tile, &options).unwrap();
    }
    let loose = corners.map(|[x, y, _]| [x, y, 5.0]);
    skp.add_face(&loose, &FaceOptions::default()).unwrap();
    dutchman_skp::read(&skp.to_bytes().unwrap(), &Limits::default()).unwrap()
}

#[test]
fn the_version_and_the_guid_of_a_definition_come_with_the_model() {
    let doc = read();
    assert_eq!(doc.version.as_deref(), Some("17.0.1"));
    // A file of this format has no entry that names a unit.
    assert_eq!(doc.unit, None);
    let guid = |part: usize| doc.parts[part].guid.as_deref();
    assert_eq!(guid(doc.root.unwrap()), None);
    assert_eq!(guid(doc.instances[0].part), Some(GUID));

    let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
    assert_eq!((rigid.version, rigid.unit), (doc.version, doc.unit));
    let guids: Vec<_> = rigid
        .instances
        .iter()
        .map(|instance| rigid.parts[instance.part].guid.as_deref())
        .collect();
    // The one scaled copy is no longer the shape that the GUID names.
    assert_eq!(guids.iter().filter(|&&guid| guid == Some(GUID)).count(), 2);
    assert_eq!(guids.iter().filter(|guid| guid.is_none()).count(), 1);
}
