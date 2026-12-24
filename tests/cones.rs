//! Cones written with OpenSKP's writer, read back: the arcs and soft edges come out of a real file.

use dutchman_skp::{read, read_with, Body, Limits, Options};
use openskp::create::{create, CircleOptions, FaceOptions, GroupOptions};
use std::f64::consts::{PI, TAU};

/// A bar 2 inches high of radius 0.5 inch at the bottom and `top` inches at the top, with 24 soft
/// sides. With a radius of zero it ends in a tip. One side is painted when asked for.
fn bar(top: f64, painted: bool) -> Vec<u8> {
    let mut skp = create();
    skp.use_deterministic_ids(1_700_000_000);
    let red = skp.add_material("Red", [200, 10, 20], None).unwrap();
    let mut group = skp.add_group(&GroupOptions::default()).unwrap();
    let ends = [(0.5, 0.0), (top, 2.0)];
    for (radius, z) in ends.into_iter().filter(|&(radius, _)| radius > 0.0) {
        let circle = CircleOptions::default();
        group
            .add_circle([1.0, 1.0, z], [0.0, 0.0, 1.0], radius, &circle)
            .unwrap();
    }
    // The corners the writer puts on those circles, to the last bit, so the sides share them.
    let corner = |i: u32, (radius, z): (f64, f64)| {
        let angle = 2.0 * PI * f64::from(i % 24) / 24.0;
        let (sin, cos) = angle.sin_cos();
        [1.0 + radius * cos, 1.0 + radius * sin, z]
    };
    let [low, high] = ends;
    for i in 0..24 {
        let options = FaceOptions {
            soft_edges: true,
            smooth_edges: true,
            material: (painted && i == 7).then_some(red),
            ..Default::default()
        };
        let mut side = vec![corner(i, low), corner(i + 1, low)];
        if top > 0.0 {
            side.push(corner(i + 1, high));
        }
        side.push(corner(i, high));
        group.add_face(&side, &options).unwrap();
    }
    group.close().unwrap();
    skp.to_bytes().unwrap()
}

fn body(bytes: &[u8], cylinders: bool) -> Body {
    let options = Options {
        cylinders,
        ..Options::default()
    };
    let mut doc = read_with(bytes, &Limits::default(), &options).unwrap();
    doc.parts.remove(0).bodies.remove(0)
}

#[test]
fn a_tapered_bar_from_a_file_is_a_cone_only_when_asked_for() {
    for top in [0.25, 0.0] {
        let bytes = bar(top, false);
        let plain = read(&bytes, &Limits::default()).unwrap();
        assert!(plain.parts[0].bodies[0].cones.is_empty());
        let round = body(&bytes, true);
        assert_eq!(plain.parts[0].bodies[0].faces, round.faces);
        assert!(round.closed && round.cylinders.is_empty());
        assert_eq!(round.cones.len(), 1);
        let found = &round.cones[0];
        let mut radii = found.radii;
        radii.sort_by(f64::total_cmp);
        assert!((radii[0] - top * 25.4).abs() < 1e-6 && (radii[1] - 12.7).abs() < 1e-6);
        assert!((found.height() - 50.8).abs() < 1e-6);
        assert_eq!((found.sweep, found.faces.len()), (TAU, 24));
        assert!(found.outward && found.shared == [false; 2]);
        assert!(found.volume_change() > 0.0);
    }
}

#[test]
fn sides_in_different_colors_stay_flat() {
    let round = body(&bar(0.25, true), true);
    assert!(round.closed);
    assert!(round.cones.is_empty() && round.cylinders.is_empty());
}
