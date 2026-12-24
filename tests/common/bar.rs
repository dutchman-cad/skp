//! A round bar bent a quarter turn, written with OpenSKP's writer.

use openskp::create::{create, ArcOptions, FaceOptions, GroupOptions};
use std::f64::consts::{PI, TAU};

/// How far the middle of the bar is from the axis it is bent about, and its radius, in inches.
pub const BAR: [f64; 2] = [2.0, 0.5];

const AROUND: usize = 6;
const LINES: usize = 12;

/// A bar with 12 soft sides, bent in 6 steps about a line along z. Every line along it is an arc.
/// The file has no arcs across it.
pub fn bent_bar() -> Vec<u8> {
    let [ring, radius] = BAR;
    let line = |line: usize| {
        let (sin, cos) = (TAU * (line % LINES) as f64 / LINES as f64).sin_cos();
        (ring + radius * cos, radius * sin)
    };
    let mut skp = create();
    skp.use_deterministic_ids(1_700_000_000);
    let mut group = skp.add_group(&GroupOptions::default()).unwrap();
    let soft = ArcOptions {
        num_segments: AROUND as u32,
        soft_edges: true,
        smooth_edges: true,
        ..Default::default()
    };
    for at in 0..LINES {
        let (out, z) = line(at);
        group
            .add_arc([0.0, 0.0, z], [0.0, 0.0, 1.0], out, 0.0, PI / 2.0, &soft)
            .unwrap();
    }
    // The corners the writer puts on those arcs, to the last bit, so that the faces share them.
    let corner = |step: usize, at: usize| {
        let (out, z) = line(at);
        let (sin, cos) = (PI / 2.0 * step as f64 / AROUND as f64).sin_cos();
        [out * cos, out * sin, z]
    };
    let soft = FaceOptions {
        soft_edges: true,
        smooth_edges: true,
        ..Default::default()
    };
    for step in 0..AROUND {
        for at in 0..LINES {
            let side = [
                corner(step, at),
                corner(step + 1, at),
                corner(step + 1, at + 1),
                corner(step, at + 1),
            ];
            group.add_face(&side, &soft).unwrap();
        }
    }
    for step in [0, AROUND] {
        let end: Vec<[f64; 3]> = (0..LINES).map(|at| corner(step, at)).collect();
        group.add_face(&end, &FaceOptions::default()).unwrap();
    }
    group.close().unwrap();
    skp.to_bytes().unwrap()
}
