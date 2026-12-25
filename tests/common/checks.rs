//! What the tests with models made at random share: checks that end in a text and not in a panic,
//! so that the caller can say which seed and which file it was, and volumes.

// Each test uses only a part of this.
#![allow(dead_code)]

use crate::placed::Matrix;
use crate::random::{Definition, Linear, Model, Point};
use std::fmt::Debug;

pub fn ensure(holds: bool, what: impl FnOnce() -> String) -> Result<(), String> {
    if holds {
        Ok(())
    } else {
        Err(what())
    }
}

pub fn same<T: PartialEq + Debug>(what: &str, got: T, wanted: T) -> Result<(), String> {
    ensure(got == wanted, || {
        format!("{what}: {got:?}, expected {wanted:?}")
    })
}

/// Names the seed when a check panics, where there is no error to name it in.
pub struct Named(pub u64);

impl Drop for Named {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("seed {}", self.0);
        }
    }
}

/// The definitions that become parts, in the order of the document.
pub fn parts(model: &Model) -> Vec<&Definition> {
    let root = model.root.holds_any().then_some(&model.root);
    let mut placed: Vec<usize> = Vec::new();
    for (_, place) in model.placed() {
        if !placed.contains(&place.part) {
            placed.push(place.part);
        }
    }
    let placed = placed.into_iter().map(|part| &model.parts[part]);
    root.into_iter().chain(placed).collect()
}

/// The volume inside these faces, which is negative when they look inward.
pub fn volume<'a>(faces: impl IntoIterator<Item = &'a dutchman_skp::Face>) -> f64 {
    let mut six = 0.0;
    let mut base = None;
    for face in faces {
        // Measured from a corner, as far from the origin rounding would show.
        let base = *base.get_or_insert(face.outer[0]);
        for around in std::iter::once(&face.outer).chain(&face.holes) {
            let near = |p: Point| [0, 1, 2].map(|axis| p[axis] - base[axis]);
            let [a, b, c] = near(around[0]);
            for pair in around.windows(2) {
                let ([d, e, f], [g, h, i]) = (near(pair[0]), near(pair[1]));
                six += a * (e * i - f * h) + b * (f * g - d * i) + c * (d * h - e * g);
            }
        }
    }
    six / 6.0
}

pub fn same_volume(what: &str, got: f64, wanted: f64) -> Result<(), String> {
    ensure((got - wanted).abs() <= wanted * 1e-6, || {
        format!("{what}: volume {got}, expected {wanted}")
    })
}

pub fn determinant(rows: &Linear) -> f64 {
    let [[a, b, c], [d, e, f], [g, h, i]] = *rows;
    a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
}

/// How many times larger a placement makes a volume, whatever way around.
pub fn growth(m: &Matrix) -> f64 {
    determinant(&[0, 1, 2].map(|row| [m[row], m[row + 4], m[row + 8]])).abs()
}
