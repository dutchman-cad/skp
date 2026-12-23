//! Placements as a rotation and a move, with any scale or shear applied to the geometry instead.

use std::collections::HashMap;

use crate::flat::{self, copy_flaw, flaw};
use crate::loops::{self, SHORT};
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
            invalid_faces: self.invalid_faces,
            unchecked_faces: self.unchecked_faces,
            unit: self.unit,
            version: self.version.clone(),
            ..Document::default()
        };
        let mut parts: HashMap<(usize, [i64; 9]), usize> = HashMap::new();
        let mut split_work = 0;
        // By part, the most faces that one of its scaled copies has newly thin, bent, invalid,
        // and unchecked, so that a face counts once however many copies there are.
        let mut newly: HashMap<usize, [usize; 4]> = HashMap::new();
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
                    let mut count = |more: usize| {
                        copied = copied.saturating_add(more);
                        if copied > limits.max_copied_bytes {
                            return Err(Error::TooComplex {
                                what: "bytes of parts copied for their scale",
                                limit: limits.max_copied_bytes as u64,
                            });
                        }
                        Ok(())
                    };
                    count(bytes(source))?;
                    let (copy, thin, bent) =
                        scaled(source, &rest, &mut split_work).ok_or_else(vast)?;
                    // Splitting bent faces makes it larger.
                    count(bytes(&copy).saturating_sub(bytes(source)))?;
                    if rest != IDENTITY {
                        let faulty = |part: &Part| loops::count(std::slice::from_ref(part), &[]);
                        let ((invalid, unchecked), before) = (faulty(&copy), faulty(source));
                        let invalid = invalid.saturating_sub(before.0);
                        let unchecked = unchecked.saturating_sub(before.1);
                        let most = newly.entry(instance.part).or_default();
                        for (most, new) in most.iter_mut().zip([thin, bent, invalid, unchecked]) {
                            *most = (*most).max(new);
                        }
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
        for [thin, bent, invalid, unchecked] in newly.into_values() {
            out.thin_faces += thin;
            out.bent_faces += bent;
            out.invalid_faces += invalid;
            out.unchecked_faces += unchecked;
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
        // A body that turns open gives each cavity a body and a tag of its own.
        let own = (size_of::<Body>() + tag).saturating_mul(1 + body.cavities.len());
        own.saturating_add(faces.sum::<usize>() + cylinders.sum::<usize>())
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

/// A part with `rest` applied to its points, and how many of its faces that leaves too thin for
/// a plane, and how many bent. `rest` never mirrors, so boundaries keep their direction. `None`
/// when a point ends up too large to be a number.
fn scaled(part: &Part, rest: &Linear, work: &mut usize) -> Option<(Part, usize, usize)> {
    let source_bodies = &part.bodies;
    let mut part = part.clone();
    let mut counts = (0, 0);
    if *rest != IDENTITY {
        // The GUID names the definition's own shape.
        part.guid = None;
        let mut bodies = Vec::with_capacity(part.bodies.len());
        let copies = std::mem::take(&mut part.bodies);
        for (mut body, source) in copies.into_iter().zip(source_bodies) {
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
            let short = loops::rescaled(&mut body);
            check_planes(body, source, short, work, &mut counts, &mut bodies);
        }
        part.bodies = bodies;
    }
    Some((part, counts.0, counts.1))
}

/// One shell of a scaled body, with its bent faces split.
struct Shell {
    faces: Vec<Face>,
    /// Where its first face was among all faces of the body, and where each face is now, unless
    /// it was split.
    start: usize,
    moved: Vec<Option<usize>>,
    worst: Option<(OpenReason, Point)>,
}

impl Shell {
    /// The cylinders on this shell, all of whose faces are whole, with `from` as the new place of
    /// its first face.
    fn cylinders<'a>(
        &'a self,
        all: &'a [Cylinder],
        from: usize,
    ) -> impl Iterator<Item = Cylinder> + 'a {
        all.iter().filter_map(move |cylinder| {
            let faces = cylinder.faces.iter().map(|&face| {
                let now = self.moved.get(face.checked_sub(self.start)?).copied()?;
                Some(from + now?)
            });
            Some(Cylinder {
                faces: faces.collect::<Option<_>>()?,
                ..cylinder.clone()
            })
        })
    }
}

/// Scaling can leave a face of `source` without a plane, as [`copy_flaw`] sees it. A newly bent
/// one is split as when the file was read, and stays whole where that is not certain. Where a face
/// then has no plane, or a shell has an edge in `short`, the body is not closed, and each of its
/// cavities is a body of its own. `counts` has the faces that became too thin, and bent.
fn check_planes(
    mut body: Body,
    source: &Body,
    short: Vec<Option<(OpenReason, Point)>>,
    work: &mut usize,
    counts: &mut (usize, usize),
    out: &mut Vec<Body>,
) {
    // A face that had no plane before is left as it was.
    let newly = |(after, before): (&Face, &Face)| match flaw(before) {
        Some(_) => None,
        None => copy_flaw(before, after),
    };
    let changed: Vec<_> = body
        .all_faces()
        .zip(source.all_faces())
        .map(newly)
        .collect();
    if changed.iter().all(Option::is_none) && short.iter().all(Option::is_none) {
        out.push(body);
        return;
    }
    let mut joined = flat::joined(body.all_faces());
    let shells =
        std::iter::once(std::mem::take(&mut body.faces)).chain(std::mem::take(&mut body.cavities));
    let mut changed = changed.into_iter();
    let mut start = 0;
    let shells: Vec<Shell> = shells
        .zip(short)
        .map(|(shell, short)| {
            let mut made = Shell {
                faces: Vec::with_capacity(shell.len()),
                start,
                moved: Vec::with_capacity(shell.len()),
                worst: short,
            };
            start += shell.len();
            for face in shell {
                let mut wrong = changed.next().flatten();
                match wrong {
                    Some((OpenReason::BentFace, _)) => {
                        counts.1 += 1;
                        if let Some(triangles) = flat::split_face(&face, &mut joined, work, SHORT) {
                            made.moved.push(None);
                            made.faces.extend(triangles);
                            continue;
                        }
                    }
                    Some(_) => counts.0 += 1,
                    None => {}
                }
                if let Some(found) = wrong {
                    if made.worst.is_none_or(|worst| found.0 < worst.0) {
                        made.worst = Some(found);
                    }
                }
                made.moved.push(Some(made.faces.len()));
                made.faces.push(face);
            }
            made
        })
        .collect();
    let own = shells.first().and_then(|shell| shell.worst);
    let flawed = shells.iter().filter_map(|shell| shell.worst);
    let flaw = own.or_else(|| flawed.min_by_key(|flaw| flaw.0));
    let turns_open = body.open.is_none() && flaw.is_some();
    let whole = |(reason, at)| Open::whole(reason, at);
    let cylinders = std::mem::take(&mut body.cylinders);
    if turns_open {
        body.closed = false;
        body.open = flaw.map(whole);
    }
    if turns_open && shells.len() > 1 {
        let mut shells = shells.into_iter();
        if let Some(mut outer) = shells.next() {
            body.cylinders = outer.cylinders(&cylinders, 0).collect();
            body.faces = std::mem::take(&mut outer.faces);
        }
        let (layer, hidden) = (body.layer.clone(), body.hidden);
        out.push(body);
        for mut shell in shells {
            let sound = shell.worst.is_none();
            let mut on: Vec<_> = shell.cylinders(&cylinders, 0).collect();
            if sound {
                // As a solid of its own it looks the other way, and the side that showed the
                // hollow is inside it.
                for face in &mut shell.faces {
                    face.outer.reverse();
                    face.holes.iter_mut().for_each(|hole| hole.reverse());
                    face.color = None;
                }
                on.iter_mut().for_each(|c| c.outward = !c.outward);
            }
            out.push(Body {
                faces: shell.faces,
                cavities: Vec::new(),
                cylinders: on,
                closed: sound,
                open: shell.worst.map(whole),
                layer: layer.clone(),
                hidden,
            });
        }
        return;
    }
    let mut from = 0;
    for (index, mut shell) in shells.into_iter().enumerate() {
        body.cylinders.extend(shell.cylinders(&cylinders, from));
        let faces = std::mem::take(&mut shell.faces);
        from += faces.len();
        match index {
            0 => body.faces = faces,
            _ => body.cavities.push(faces),
        }
    }
    out.push(body);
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
            invalid_faces: 0,
            unchecked_faces: 0,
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
        let squeeze = [[1.0, 0.0, 0.0], [0.0, 1e-8, 0.0], [0.0, 0.0, 1.0]];
        doc.instances = vec![
            placed(0, None, IDENTITY, [0.0; 3]),
            placed(0, None, squeeze, [0.0; 3]),
        ];
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        let bodies = |i: usize| &rigid.parts[rigid.instances[i].part].bodies;
        assert!(bodies(0)[0].closed);
        // The cavity is a solid of its own, turned outward.
        let [outer, cavity] = bodies(1).as_slice() else {
            panic!("{:?}", bodies(1));
        };
        assert!(!outer.closed && outer.cavities.is_empty());
        assert_eq!(outer.open.unwrap().reason, OpenReason::ThinFace);
        assert!(cavity.closed && cavity.open.is_none());
        let turned: Vec<_> = bodies(0)[0].cavities[0][0].outer.iter().rev().collect();
        assert_eq!(cavity.faces[0].outer[0][0], turned[0][0]);
        assert_eq!((rigid.thin_faces, rigid.bent_faces), (1, 0));
    }

    #[test]
    fn a_copy_scaled_until_a_face_is_bent_has_it_split() {
        let mut doc = document(Vec::new());
        let body = &mut doc.parts[0].bodies[0];
        // Off its plane by less than the limit, until it is a hundred times as large.
        body.faces[0].outer = vec![
            [0.0; 3],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.001],
            [0.0, 10.0, 0.0],
        ];
        body.cavities = Vec::new();
        body.closed = true;
        let large = [[100.0, 0.0, 0.0], [0.0, 100.0, 0.0], [0.0, 0.0, 100.0]];
        doc.instances = vec![placed(0, None, large, [0.0; 3])];
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        let body = &rigid.parts[rigid.instances[0].part].bodies[0];
        assert!(body.closed && body.open.is_none());
        assert_eq!(body.faces.len(), 2);
        assert!(body.faces.iter().all(|face| flaw(face).is_none()));
        assert_eq!(rigid.bent_faces, 1);
    }

    #[test]
    fn a_small_face_keeps_its_verdict_when_scaled_to_another_unit() {
        let mut doc = document(Vec::new());
        let body = &mut doc.parts[0].bodies[0];
        // Just within the limit, and 25.4 times as far off in the copy.
        body.faces[0].outer = vec![
            [0.0; 3],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0019],
            [0.0, 10.0, 0.0],
        ];
        body.cavities = Vec::new();
        body.closed = true;
        assert!(flaw(&body.faces[0]).is_none());
        let inches = [[25.4, 0.0, 0.0], [0.0, 25.4, 0.0], [0.0, 0.0, 25.4]];
        doc.instances = vec![placed(0, None, inches, [0.0; 3])];
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        let body = &rigid.parts[rigid.instances[0].part].bodies[0];
        assert!(body.closed && body.open.is_none());
        assert_eq!((body.faces.len(), rigid.bent_faces), (1, 0));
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
