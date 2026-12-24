//! What a file says about itself and its definitions, read from files made here.

mod common;

use common::{number, pack, placement, record, shape, Polygon, HEADER};
use dutchman_skp::{Document, Error, Limits};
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

/// A packed file with a described component placed at two sizes, and these records about the model.
fn described(about: &[Vec<u8>]) -> Vec<u8> {
    let corners = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let definition = [
        number(0xDE05, 1000),
        record(0x7E15, b"Tile"),
        record(0x7F15, b"Fired twice"),
        number(0x8315, 0),
        shape(100, 500, &corners, &[Polygon::plain(&[0, 1, 2])]),
    ];
    let matrix = |scale| [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., scale];
    let placed = [
        placement(2000, 1000, &matrix(1.0)),
        placement(2001, 1000, &matrix(2.0)),
    ];
    let records = [
        record(0x7C15, &definition.concat()),
        record(0xF601, &placed.concat()),
    ];
    let entries = [
        (b"model.dat".to_vec(), record(0xF401, &records.concat())),
        (b"meta/meta.dat".to_vec(), record(0x6400, &about.concat())),
    ];
    pack(&HEADER, &entries)
}

#[test]
fn the_model_and_its_components_come_with_what_is_said_of_them() {
    let about = [record(0x6A00, b"Kitchen"), record(0x6B00, b"First draft")];
    let bytes = described(&about);
    let doc = dutchman_skp::read(&bytes, &Limits::default()).unwrap();
    let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
    assert_eq!((doc.parts.len(), rigid.parts.len()), (1, 2));
    for doc in [&doc, &rigid] {
        assert_eq!(doc.name.as_deref(), Some("Kitchen"));
        assert_eq!(doc.description.as_deref(), Some("First draft"));
        for part in &doc.parts {
            assert_eq!(part.description.as_deref(), Some("Fired twice"));
        }
    }

    // All of it counts. The name of a part does not.
    let limited = |max_name_bytes| {
        let limits = Limits {
            max_name_bytes,
            ..Limits::default()
        };
        dutchman_skp::read(&bytes, &limits)
    };
    let all = "Kitchen".len() + "First draft".len() + "Fired twice".len();
    assert!(limited(all).is_ok());
    assert!(matches!(limited(all - 1), Err(Error::TooComplex { .. })));
}

#[test]
fn what_is_left_empty_is_not_there() {
    let bytes = described(&[record(0x6A00, b""), record(0x6B00, b"")]);
    let doc = dutchman_skp::read(&bytes, &Limits::default()).unwrap();
    assert_eq!((doc.name, doc.description), (None, None));
}
