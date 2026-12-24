//! Drawn lines out of whole files: one written with OpenSKP's writer, in the format from before
//! SketchUp 2021, and one written record by record, in the newer one.

mod common;

use std::f64::consts::{PI, TAU};

use common::{doubles, number, pack, record, HEADER};
use dutchman_skp::{read, read_with, Document, Error, LeftOut, Limits, Options, Wire};
use openskp::create::{create, ArcOptions, LayerOptions, PolylineOptions};

fn asking() -> Options {
    Options {
        wires: true,
        ..Options::default()
    }
}

const SQUARE: [[f64; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [10.0, 0.0, 0.0],
    [10.0, 10.0, 0.0],
    [0.0, 10.0, 0.0],
];

fn wires(document: &Document) -> &[Wire] {
    &document.parts[document.root.unwrap()].wires
}

#[test]
fn a_file_with_only_lines_is_read_when_they_are_asked_for() {
    let mut skp = create();
    let cut = skp.add_layer("Cut", &LayerOptions::default()).unwrap();
    let outline = PolylineOptions {
        closed: true,
        layer: Some(cut),
        ..Default::default()
    };
    skp.add_polyline(&SQUARE, &outline).unwrap();
    let up = [0.0, 0.0, 1.0];
    skp.add_arc([50.0, 0.0, 0.0], up, 2.0, 0.0, PI, &ArcOptions::default())
        .unwrap();
    let bytes = skp.to_bytes().unwrap();
    let limits = Limits::default();

    let error = read(&bytes, &limits).unwrap_err();
    let expected = LeftOut {
        edges: 28,
        ..LeftOut::default()
    };
    assert_eq!(error, Error::NoFaces(expected));
    assert_eq!(
        error.to_string(),
        "there is nothing to convert: no faces were found in the model, only 28 edges"
    );

    let document = read_with(&bytes, &limits, &asking()).unwrap();
    assert_eq!(document.left_out, LeftOut::default());
    assert!(document.parts[0].bodies.is_empty());
    let wires = wires(&document);
    assert_eq!(wires.len(), 2);
    let square = wires.iter().find(|wire| wire.closed).unwrap();
    assert_eq!(square.points.len(), 4);
    assert_eq!(square.layer.as_deref(), Some("Cut"));
    let half = wires.iter().find(|wire| !wire.closed).unwrap();
    assert_eq!((half.points.len(), half.layer.as_deref()), (25, None));
    assert_eq!(half.arcs.len(), 1);
    let arc = &half.arcs[0];
    assert!((arc.radius - 50.8).abs() < 1e-6);
    assert!((arc.center[0] - 1270.0).abs() < 1e-6);
    assert!((arc.sweep - PI).abs() < 1e-6);
    assert_eq!(arc.segments, 0..24);
}

/// The tag of the circle in [`packed`].
const CUT: u32 = 300;

/// A vertex, in inches.
fn vertex(id: u32, at: [f64; 3]) -> Vec<u8> {
    let parts = [number(0xDE05, id), record(0xC509, &doubles(&at))];
    record(0xC409, &parts.concat())
}

fn edge(id: u32, [from, to]: [u32; 2], more: &[u8]) -> Vec<u8> {
    let ends = [
        number(0xDE05, id),
        number(0xB90B, from),
        number(0xBA0B, to),
        more.to_vec(),
    ];
    record(0xB80B, &ends.concat())
}

/// A file without faces: a circle of radius 1 inch on the tag `Cut`, which is in a folder that is
/// hidden or not, and a line of two edges, the first of them hidden.
fn packed(folder_hidden: bool) -> Vec<u8> {
    let folder = |hidden: bool, folders: &[u8], ids: &[u8]| {
        let parts = [
            record(0x813E, b"Folder"),
            record(0x833E, folders),
            record(0x843E, ids),
            record(0x823E, &[u8::from(hidden)]),
            record(0x853E, &[0]),
        ];
        record(0x803E, &parts.concat())
    };
    let [low, high, ..] = CUT.to_le_bytes();
    let folders = folder(false, &folder(folder_hidden, &[], &[2, low, high]), &[]);
    let tag = [
        record(0xDC05, &number(0xDE05, CUT)),
        record(0x8D3C, b"Cut"),
        record(0x8E3C, &[0]),
    ];
    let list = record(0x993A, &record(0x8C3C, &tag.concat()));
    let manager = [list, record(0x9B3A, &folders)].concat();

    let mut drawn = Vec::new();
    for i in 0..24 {
        let (sin, cos) = (TAU * f64::from(i) / 24.0).sin_cos();
        drawn.extend(vertex(100 + i, [cos, sin, 0.0]));
    }
    let on_circle = [number(0xBB0B, 900), record(0xD007, &number(0xD207, CUT))];
    for i in 0..24 {
        let ends = [100 + i, 100 + (i + 1) % 24];
        drawn.extend(edge(200 + i, ends, &on_circle.concat()));
    }
    // The center, the normal, the plane, the two axes, the radius, and the two angles.
    let circle = [
        0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, TAU,
    ];
    let curve = [
        record(0x384A, &number(0xDE05, 900)),
        record(0x2D4C, &doubles(&circle)),
    ];
    drawn.extend(record(0x2C4C, &curve.concat()));
    for (id, x) in [(300, 5.0), (301, 6.0), (302, 7.0)] {
        drawn.extend(vertex(id, [x, 0.0, 0.0]));
    }
    let hidden = record(0xD007, &record(0xD307, &[0x07]));
    drawn.extend(edge(310, [300, 301], &hidden));
    drawn.extend(edge(311, [301, 302], &[]));

    let records = [
        record(0xF801, &record(0x983A, &manager)),
        record(0xF601, &drawn),
    ];
    // OpenSKP lists only the tags that have a material.
    let xml = concat!(
        r#"<material name="Layer_Cut" colorRed="1" colorGreen="2" colorBlue="3">"#,
        "</material>"
    );
    let entries = [
        (b"materials/Layer_Cut/material.xml".to_vec(), xml.into()),
        (b"model.dat".to_vec(), record(0xF401, &records.concat())),
    ];
    pack(&HEADER, &entries)
}

#[test]
fn a_newer_file_gives_the_circle_its_tag_and_what_hides_it() {
    for folder_hidden in [false, true] {
        let bytes = packed(folder_hidden);
        let limits = Limits::default();
        assert!(matches!(read(&bytes, &limits), Err(Error::NoFaces(_))));
        let document = read_with(&bytes, &limits, &asking()).unwrap();
        assert_eq!(document.left_out.edges, 0);
        assert!(!document.unread_tag_folders);
        let wires = wires(&document);
        assert_eq!(wires.len(), 3);
        let circle = wires.iter().find(|wire| wire.closed).unwrap();
        assert_eq!(circle.layer.as_deref(), Some("Cut"));
        assert_eq!(circle.hidden, folder_hidden);
        assert_eq!(circle.arcs.len(), 1);
        assert_eq!(circle.arcs[0].sweep, TAU);
        assert!((circle.arcs[0].radius - 25.4).abs() < 1e-9);
        let lines = wires.iter().filter(|wire| !wire.closed);
        let hidden: Vec<bool> = lines.map(|wire| wire.hidden).collect();
        assert_eq!(hidden, [true, false]);
    }
}
