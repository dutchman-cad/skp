//! Where the parts of a document end up, for `examples/describe.rs` and `tests/table.rs`.

use dutchman_skp::{Document, Point};

/// A column-major 4x4 matrix, as in `Instance::transform`.
pub type Matrix = [f64; 16];

const IDENTITY: Matrix = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];

/// Every placed part with its place in the model, the loose geometry first and then the
/// placements in their order.
pub fn placed(doc: &Document) -> Vec<(usize, Matrix)> {
    let mut world: Vec<Matrix> = Vec::with_capacity(doc.instances.len());
    for instance in &doc.instances {
        let above = instance.parent.map_or(IDENTITY, |parent| world[parent]);
        let own = instance.transform;
        world.push(std::array::from_fn(|i| {
            (0..4)
                .map(|k| above[i % 4 + 4 * k] * own[i / 4 * 4 + k])
                .sum()
        }));
    }
    let root = doc.root.map(|part| (part, IDENTITY));
    let instances = doc.instances.iter().map(|i| i.part).zip(world);
    root.into_iter().chain(instances).collect()
}

pub fn apply(m: &Matrix, p: Point) -> Point {
    std::array::from_fn(|axis| {
        m[axis] * p[0] + m[axis + 4] * p[1] + m[axis + 8] * p[2] + m[axis + 12]
    })
}

/// The box around some points.
#[derive(Clone, Copy)]
pub struct Bounds {
    pub low: Point,
    pub high: Point,
}

impl Bounds {
    pub const EMPTY: Bounds = Bounds {
        low: [f64::INFINITY; 3],
        high: [f64::NEG_INFINITY; 3],
    };

    pub fn add(&mut self, p: Point) {
        for (axis, at) in p.into_iter().enumerate() {
            self.low[axis] = self.low[axis].min(at);
            self.high[axis] = self.high[axis].max(at);
        }
    }

    /// Zero along each axis when there are no points.
    pub fn size(&self) -> Point {
        std::array::from_fn(|axis| (self.high[axis] - self.low[axis]).max(0.0))
    }
}
