//! A round bar written with OpenSKP's writer, read back: the arcs and soft edges come out of a
//! real file.

use dutchman_skp::{read, read_with, Limits, Options};
use openskp::create::{create, CircleOptions, FaceOptions, GroupOptions};
use std::f64::consts::{PI, TAU};

/// A bar of radius 0.5 inch and height 2 inches, with 24 soft sides between two circles.
fn round_bar() -> Vec<u8> {
    let (radius, height) = (0.5, 2.0);
    let mut skp = create();
    skp.use_deterministic_ids(1_700_000_000);
    let mut group = skp.add_group(&GroupOptions::default()).unwrap();
    for z in [0.0, height] {
        let circle = CircleOptions::default();
        group
            .add_circle([1.0, 1.0, z], [0.0, 0.0, 1.0], radius, &circle)
            .unwrap();
    }
    // The corners the writer puts on those circles, to the last bit, so the sides share them.
    let corner = |i: u32, z: f64| {
        let angle = 2.0 * PI * f64::from(i % 24) / 24.0;
        let (sin, cos) = angle.sin_cos();
        [1.0 + radius * cos, 1.0 + radius * sin, z]
    };
    let soft = FaceOptions {
        soft_edges: true,
        smooth_edges: true,
        ..Default::default()
    };
    for i in 0..24 {
        let side = [
            corner(i, 0.0),
            corner(i + 1, 0.0),
            corner(i + 1, height),
            corner(i, height),
        ];
        group.add_face(&side, &soft).unwrap();
    }
    group.close().unwrap();
    skp.to_bytes().unwrap()
}

#[test]
fn a_round_bar_from_a_file_is_a_cylinder_only_when_asked_for() {
    let bytes = round_bar();
    let limits = Limits::default();
    let plain = read(&bytes, &limits).unwrap();
    let options = Options {
        cylinders: true,
        ..Options::default()
    };
    let round = read_with(&bytes, &limits, &options).unwrap();
    let body = |doc: &dutchman_skp::Document| doc.parts[0].bodies[0].clone();
    assert!(body(&plain).cylinders.is_empty());
    assert_eq!(body(&plain).faces, body(&round).faces);
    assert!(body(&round).closed);
    let cylinders = body(&round).cylinders;
    assert_eq!(cylinders.len(), 1);
    let found = &cylinders[0];
    assert!((found.radius - 12.7).abs() < 1e-6);
    assert!((found.height() - 50.8).abs() < 1e-6);
    assert_eq!((found.sweep, found.faces.len()), (TAU, 24));
    assert!(found.outward);
}
