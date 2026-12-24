//! A bent bar written with OpenSKP's writer, read back: the arcs and soft edges come out of a real
//! file.

use dutchman_skp::{read, read_with, Limits, Options};
use std::f64::consts::{PI, TAU};

#[path = "common/bar.rs"]
mod bar;

#[test]
fn a_bent_bar_from_a_file_is_part_of_a_torus_only_when_asked_for() {
    let bytes = bar::bent_bar();
    let limits = Limits::default();
    let plain = read(&bytes, &limits).unwrap();
    let options = Options {
        cylinders: true,
        ..Options::default()
    };
    let round = read_with(&bytes, &limits, &options).unwrap();
    let body = |doc: &dutchman_skp::Document| doc.parts[0].bodies[0].clone();
    assert!(body(&plain).turned.is_empty());
    assert_eq!(body(&plain).faces, body(&round).faces);
    assert!(body(&round).closed);
    let turned = body(&round).turned;
    assert_eq!(turned.len(), 1);
    let found = &turned[0];
    let [ring, radius] = bar::BAR.map(|inches| inches * 25.4);
    assert!((found.ring_radius - ring).abs() < 1e-6);
    assert!((found.profile_radius - radius).abs() < 1e-6);
    assert!((found.sweep - PI / 2.0).abs() < 1e-6);
    assert_eq!((found.profile_sweep, found.faces.len()), (TAU, 72));
    assert_eq!((found.rims.len(), found.rims[0].len()), (12, 7));
    assert!(found.outward && !found.profile_from_file);
}
