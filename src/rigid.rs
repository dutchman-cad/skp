//! Placements as a rotation and a move, with any scale or shear applied to the geometry instead.

use std::collections::HashMap;

use crate::flat::flaw;
use crate::{
    Body, Cylinder, Document, Error, Face, Instance, Limits, Open, OpenReason, Part, Point,
};

type Linear = [[f64; 3]; 3];

const IDENTITY: Linear = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// How far a placement may be from a rotation before it counts as scaled. SketchUp stores
/// rotations with rounding errors far below this.
const TOLERANCE: f64 = 1e-6;

impl Document {
    /// The same model with every transform a rotation and a move, possibly mirrored, for programs
    /// that can't place a scaled copy. A part placed at another scale becomes a part of its own
    /// with the scale applied to its points; copies at the same scale still share one part.
    pub fn with_rigid_placements(&self, limits: &Limits) -> Result<Document, Error> {
        let mut out = Document {
            unnamed_tags: self.unnamed_tags,
            left_out: self.left_out,
            thin_faces: self.thin_faces,
            bent_faces: self.bent_faces,
            unit: self.unit,
            version: self.version.clone(),
            ..Document::default()
        };
        let mut parts: HashMap<(usize, [i64; 9]), usize> = HashMap::new();
        // What is applied to the geometry of each instance's part, to carry down to its children.
        let mut copied = 0_usize;
        let mut applied: Vec<Linear> = Vec::with_capacity(self.instances.len());
        if let Some(root) = self.root {
            out.root = Some(0);
            let part = self.parts.get(root).ok_or_else(broken)?;
            out.parts.push(part.clone());
        }
        for instance in &self.instances {
            let above = match instance.parent {
                Some(parent) => *applied.get(parent).ok_or_else(broken)?,
                None => IDENTITY,
            };
            let (linear, origin) = split(&instance.transform);
            let linear = multiply(&above, &linear);
            let origin = apply(&above, origin);
            let (rotation, rest) = factor(&linear).ok_or_else(flat)?;
            // Far outside anything SketchUp can hold, where rounding would mix up two scales.
            if !origin.iter().all(|at| at.is_finite()) {
                return Err(vast());
            }
            let key = (instance.part, key(&rest).ok_or_else(vast)?);
            let part = match parts.get(&key) {
                Some(&part) => part,
                None => {
                    let source = self.parts.get(instance.part).ok_or_else(broken)?;
                    // Each new scale copies the whole part, so many of them could fill memory.
                    copied = copied.saturating_add(bytes(source));
                    if copied > limits.max_copied_bytes {
                        return Err(Error::TooComplex {
                            what: "bytes of parts copied for their scale",
                            limit: limits.max_copied_bytes as u64,
                        });
                    }
                    let mut copy = scaled(source, &rest).ok_or_else(vast)?;
                    if rest != IDENTITY {
                        let (thin, bent) = check_planes(&mut copy, source);
                        out.thin_faces += thin;
                        out.bent_faces += bent;
                    }
                    out.parts.push(copy);
                    parts.insert(key, out.parts.len() - 1);
                    out.parts.len() - 1
                }
            };
            applied.push(rest);
            out.instances.push(Instance {
                part,
                transform: join(&rotation, origin),
                ..instance.clone()
            });
        }
        Ok(out)
    }
}

/// About how much memory a copy of a part takes, with everything it owns.
fn bytes(part: &Part) -> usize {
    let bodies = part.bodies.iter().map(|body| {
        let faces = body.all_faces().map(|face| {
            let loops = std::iter::once(&face.outer).chain(&face.holes);
            let points = loops.map(|points| 64 + size_of_val(points.as_slice()));
            size_of::<Face>() + points.sum::<usize>()
        });
        let tag = body.layer.as_ref().map_or(0, String::len);
        let cylinders = body.cylinders.iter().map(Cylinder::bytes);
        size_of::<Body>() + tag + faces.sum::<usize>() + cylinders.sum::<usize>()
    });
    let guid = part.guid.as_ref().map_or(0, String::len);
    size_of::<Part>() + part.name.len() + guid + bodies.sum::<usize>()
}

fn broken() -> Error {
    Error::Unreadable("a placement names a missing part".to_owned())
}

fn flat() -> Error {
    Error::Unreadable("a component is scaled to nothing in one direction".to_owned())
}

/// Splits a linear map into a rotation (or a mirrored one) and what is left to apply to the
/// geometry first. A map that is already one of those leaves the identity.
fn factor(linear: &Linear) -> Option<(Linear, Linear)> {
    let [x, y, z] = columns(linear);
    let largest = [x, y, z].map(length).into_iter().fold(0.0, f64::max);
    let ux = unit(x, largest)?;
    let xy = dot(ux, y);
    let uy = unit(minus(y, ux, xy), largest)?;
    let (xz, yz) = (dot(ux, z), dot(uy, z));
    let uz = unit(minus(minus(z, ux, xz), uy, yz), largest)?;
    let rest = [
        [dot(ux, x), xy, xz],
        [0.0, dot(uy, y), yz],
        [0.0, 0.0, dot(uz, z)],
    ];
    let near = |a: &Linear, b: &Linear| {
        let pairs = a.as_flattened().iter().zip(b.as_flattened());
        pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f64::max) <= TOLERANCE
    };
    let rotation = columns(&[ux, uy, uz]);
    Some(if near(&rest, &IDENTITY) {
        (rotation, IDENTITY)
    } else {
        (rotation, rest)
    })
}

/// A part with `rest` applied to its points. `rest` never mirrors, so boundaries keep their
/// direction. `None` when a point ends up too large to be a number.
fn scaled(part: &Part, rest: &Linear) -> Option<Part> {
    let mut part = part.clone();
    if *rest != IDENTITY {
        // The GUID names the definition's own shape.
        part.guid = None;
        for body in &mut part.bodies {
            if let Some(open) = &mut body.open {
                open.at = apply(rest, open.at);
                if !open.at.iter().all(|value| value.is_finite()) {
                    return None;
                }
            }
            let cavities = body.cavities.iter_mut().flatten();
            for Face { outer, holes, .. } in body.faces.iter_mut().chain(cavities) {
                for point in outer.iter_mut().chain(holes.iter_mut().flatten()) {
                    *point = apply(rest, *point);
                    if !point.iter().all(|value| value.is_finite()) {
                        return None;
                    }
                }
            }
            // A cylinder that is no longer round is left to its faces.
            let cylinders = body.cylinders.iter();
            body.cylinders = cylinders
                .filter_map(|c| c.transformed(|p| apply(rest, p)))
                .collect();
        }
    }
    Some(part)
}

/// Scaling can leave a face without a plane. Its body is then not closed. Returns how many faces
/// of the copy became too thin, and how many bent.
fn check_planes(copy: &mut Part, source: &Part) -> (usize, usize) {
    let (mut thin, mut bent) = (0, 0);
    for (body, source) in copy.bodies.iter_mut().zip(&source.bodies) {
        let mut worst: Option<(OpenReason, Point)> = None;
        for (after, before) in body.all_faces().zip(source.all_faces()) {
            let Some((reason, at)) = flaw(after) else {
                continue;
            };
            if flaw(before).map(|(reason, _)| reason) != Some(reason) {
                match reason {
                    OpenReason::ThinFace => thin += 1,
                    _ => bent += 1,
                }
            }
            if worst.is_none_or(|(worst, _)| reason < worst) {
                worst = Some((reason, at));
            }
        }
        if let Some((reason, at)) = worst.filter(|_| body.open.is_none()) {
            body.closed = false;
            body.open = Some(Open::whole(reason, at));
            let cavities = std::mem::take(&mut body.cavities);
            body.faces.extend(cavities.into_iter().flatten());
        }
    }
    (thin, bent)
}

fn vast() -> Error {
    Error::Unreadable("a placement is too large to be real".into())
}

/// Scales closer together than the tolerance share a part. `None` for a scale too large to tell
/// from its neighbors.
fn key(rest: &Linear) -> Option<[i64; 9]> {
    const MOST: f64 = (1_i64 << 53) as f64;
    let mut key = [0; 9];
    for (slot, value) in key.iter_mut().zip(rest.as_flattened()) {
        let steps = (value / TOLERANCE).round();
        if steps.is_nan() || steps.abs() >= MOST {
            return None;
        }
        *slot = steps as i64;
    }
    Some(key)
}

fn split(transform: &[f64; 16]) -> (Linear, Point) {
    let &[a, b, c, _, d, e, f, _, g, h, i, _, x, y, z, _] = transform;
    ([[a, d, g], [b, e, h], [c, f, i]], [x, y, z])
}

fn join(linear: &Linear, origin: Point) -> [f64; 16] {
    let [[a, d, g], [b, e, h], [c, f, i]] = *linear;
    let [x, y, z] = origin;
    [a, b, c, 0.0, d, e, f, 0.0, g, h, i, 0.0, x, y, z, 1.0]
}

/// The columns of a matrix given by rows, and the rows of one given by columns.
fn columns(m: &Linear) -> Linear {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    [[a, d, g], [b, e, h], [c, f, i]]
}

fn multiply(a: &Linear, b: &Linear) -> Linear {
    columns(&columns(b).map(|column| apply(a, column)))
}

fn apply(m: &Linear, p: Point) -> Point {
    m.map(|row| dot(row, p))
}

fn dot([a, b, c]: Point, [x, y, z]: Point) -> f64 {
    a * x + b * y + c * z
}

fn minus([a, b, c]: Point, [x, y, z]: Point, times: f64) -> Point {
    [a - x * times, b - y * times, c - z * times]
}

fn length(p: Point) -> f64 {
    dot(p, p).sqrt()
}

/// `p` at length one, or nothing when it is too short beside `largest` to have a direction.
fn unit(p: Point, largest: f64) -> Option<Point> {
    let length = length(p);
    (length.is_finite() && length > largest * 1e-9).then(|| p.map(|value| value / length))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: &[f64], b: &[f64]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    fn document(instances: Vec<Instance>) -> Document {
        let face = Face {
            outer: vec![[0.0; 3], [1.0, 2.0, 3.0], [-4.0, 5.0, 1.0]],
            holes: Vec::new(),
            color: None,
        };
        let body = Body {
            faces: vec![face.clone()],
            cavities: vec![vec![face]],
            cylinders: Vec::new(),
            closed: false,
            open: None,
            layer: None,
            hidden: false,
        };
        let part = |name: &str| Part {
            name: name.into(),
            guid: None,
            bodies: vec![body.clone()],
        };
        Document {
            parts: vec![part("a"), part("b")],
            instances,
            root: None,
            unnamed_tags: 0,
            thin_faces: 0,
            bent_faces: 0,
            left_out: Default::default(),
            unit: None,
            version: None,
        }
    }

    fn placed(part: usize, parent: Option<usize>, linear: Linear, origin: Point) -> Instance {
        Instance {
            part,
            parent,
            name: None,
            transform: join(&linear, origin),
            layer: None,
            hidden: false,
            color: None,
        }
    }

    /// The points of every instance in the model's own space.
    fn world(doc: &Document) -> Vec<Vec<Point>> {
        let place = |instance: &Instance, point| {
            let (linear, origin) = split(&instance.transform);
            minus(apply(&linear, point), origin, -1.0)
        };
        let points = doc.instances.iter().map(|instance| {
            let faces = doc.parts[instance.part].bodies[0].all_faces();
            let mut points: Vec<_> = faces.flat_map(|face| face.outer.clone()).collect();
            let mut at = Some(instance);
            while let Some(instance) = at {
                points.iter_mut().for_each(|p| *p = place(instance, *p));
                at = instance.parent.map(|parent| &doc.instances[parent]);
            }
            points
        });
        points.collect()
    }

    fn check(doc: &Document) -> Document {
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        for instance in &rigid.instances {
            let (linear, _) = split(&instance.transform);
            let square = multiply(&columns(&linear), &linear);
            assert!(close(square.as_flattened(), IDENTITY.as_flattened()));
        }
        for (before, after) in world(doc).iter().zip(world(&rigid)) {
            assert!(close(before.as_flattened(), after.as_flattened()));
        }
        assert_eq!(rigid.instances.len(), doc.instances.len());
        rigid
    }

    const TURN: Linear = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    const MIRROR: Linear = [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    const STRETCH: Linear = [[2.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.5]];

    #[test]
    fn turned_and_mirrored_copies_keep_sharing_their_part() {
        let doc = document(vec![
            placed(0, None, IDENTITY, [1.0, 2.0, 3.0]),
            placed(0, None, TURN, [0.0; 3]),
            placed(0, None, MIRROR, [5.0, 0.0, 0.0]),
        ]);
        let rigid = check(&doc);
        assert_eq!(rigid.parts, doc.parts[..1]);
    }

    #[test]
    fn copies_at_one_scale_share_a_part_of_their_own() {
        let stretched = multiply(&TURN, &STRETCH);
        let rigid = check(&document(vec![
            placed(0, None, IDENTITY, [0.0; 3]),
            placed(0, None, STRETCH, [9.0, 0.0, 0.0]),
            placed(0, None, stretched, [0.0; 3]),
            placed(0, None, multiply(&MIRROR, &STRETCH), [0.0; 3]),
        ]));
        let parts: Vec<_> = rigid.instances.iter().map(|i| i.part).collect();
        assert_eq!(parts, [0, 1, 1, 1]);
    }

    #[test]
    fn a_scale_reaches_nested_components_even_when_they_are_turned() {
        // A stretched parent shears a child that is turned by other than a right angle.
        let (sin, cos) = 0.5_f64.sin_cos();
        let slanted = [[cos, -sin, 0.0], [sin, cos, 0.0], [0.0, 0.0, 1.0]];
        let rigid = check(&document(vec![
            placed(0, None, IDENTITY, [0.0; 3]),
            placed(1, Some(0), slanted, [3.0, 4.0, 5.0]),
            placed(0, None, STRETCH, [1.0, 1.0, 1.0]),
            placed(1, Some(2), slanted, [3.0, 4.0, 5.0]),
        ]));
        assert_eq!(rigid.parts.len(), 4);
    }

    #[test]
    fn a_scale_that_takes_a_point_past_any_number_is_refused() {
        let scale = [[4.0, 0.0, 0.0], [0.0, 4.0, 0.0], [0.0, 0.0, 4.0]];
        let mut doc = document(vec![placed(0, None, scale, [0.0; 3])]);
        doc.parts[0].bodies[0].faces[0].outer[0] = [f64::MAX / 2.0, 0.0, 0.0];
        assert!(doc.with_rigid_placements(&Limits::default()).is_err());
    }

    #[test]
    fn a_copy_scaled_until_a_face_is_thin_is_not_closed() {
        let mut doc = document(Vec::new());
        let body = &mut doc.parts[0].bodies[0];
        body.faces[0].outer = vec![[0.0; 3], [100.0, 0.0, 0.0], [50.0, 1e-4, 0.0]];
        body.closed = true;
        let squeeze = [[1.0, 0.0, 0.0], [0.0, 1e-6, 0.0], [0.0, 0.0, 1.0]];
        doc.instances = vec![
            placed(0, None, IDENTITY, [0.0; 3]),
            placed(0, None, squeeze, [0.0; 3]),
        ];
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        let body = |i: usize| &rigid.parts[rigid.instances[i].part].bodies[0];
        assert!(body(0).closed);
        assert!(!body(1).closed && body(1).cavities.is_empty());
        assert_eq!(body(1).faces.len(), 2);
        assert_eq!(body(1).open.unwrap().reason, OpenReason::ThinFace);
        assert_eq!((rigid.thin_faces, rigid.bent_faces), (1, 0));
    }

    #[test]
    fn a_flattened_component_is_refused() {
        let flat = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]];
        let doc = document(vec![placed(0, None, flat, [0.0; 3])]);
        assert!(doc.with_rigid_placements(&Limits::default()).is_err());
    }

    #[test]
    fn a_big_part_at_many_scales_is_refused() {
        let mut doc = Document::default();
        let points = vec![[1.0, 2.0, 3.0]; 1000];
        let face = Face {
            outer: points,
            holes: Vec::new(),
            color: None,
        };
        doc.parts.push(Part {
            name: "Big".into(),
            guid: None,
            bodies: vec![Body {
                faces: vec![face],
                cavities: Vec::new(),
                cylinders: Vec::new(),
                closed: false,
                open: None,
                layer: None,
                hidden: false,
            }],
        });
        let limits = Limits {
            max_copied_bytes: 100_000,
            ..Limits::default()
        };
        let scale = |s: f64| [[s, 0.0, 0.0], [0.0, s, 0.0], [0.0, 0.0, s]];
        for _ in 0..10 {
            doc.instances.push(placed(0, None, scale(2.0), [0.0; 3]));
        }
        assert!(doc.with_rigid_placements(&limits).is_ok());
        for step in 3..13 {
            doc.instances
                .push(placed(0, None, scale(f64::from(step)), [0.0; 3]));
        }
        let refused = doc.with_rigid_placements(&limits);
        assert!(matches!(refused, Err(Error::TooComplex { .. })));
    }

    #[test]
    fn long_tag_names_count_toward_the_copies() {
        let mut doc = document(Vec::new());
        for body in &mut doc.parts[0].bodies {
            body.layer = Some("x".repeat(10_000));
        }
        let limits = Limits {
            max_copied_bytes: 100_000,
            ..Limits::default()
        };
        for step in 2..22 {
            let s = f64::from(step);
            let scale = [[s, 0.0, 0.0], [0.0, s, 0.0], [0.0, 0.0, s]];
            doc.instances.push(placed(0, None, scale, [0.0; 3]));
        }
        assert!(doc.with_rigid_placements(&limits).is_err());
        doc.parts[0].bodies[0].layer = None;
        assert!(doc.with_rigid_placements(&limits).is_ok());
    }

    #[test]
    fn placements_too_large_to_be_real_are_refused() {
        let scale = |s: f64| [[s, 0.0, 0.0], [0.0, s, 0.0], [0.0, 0.0, s]];
        let limits = Limits::default();
        for s in [1e13, 1e150] {
            let doc = document(vec![placed(0, None, scale(s), [0.0; 3])]);
            assert!(doc.with_rigid_placements(&limits).is_err(), "{s}");
        }
        let doc = document(vec![
            placed(0, None, scale(2.0), [0.0; 3]),
            placed(0, Some(0), scale(1.0), [f64::MAX, 0.0, 0.0]),
        ]);
        assert!(doc.with_rigid_placements(&limits).is_err());
        let doc = document(vec![placed(0, None, scale(1000.0), [0.0; 3])]);
        assert!(doc.with_rigid_placements(&limits).is_ok());
    }
}
