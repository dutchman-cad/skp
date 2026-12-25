//! Placements as a rotation and a move, with any scale or shear applied to the geometry instead.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use crate::attributes::AttributeSet;
use crate::flat::{self, copy_flaw, flaw};
use crate::loops::{self, Check, MOST_COMPARED, SHORT};
use crate::map::cross;
use crate::turned::{self, Turned};
use crate::{
    Body, Cavity, Cone, Cylinder, Dimension, Document, Error, Face, Guide, Instance, Limits, Note,
    Open, OpenReason, Part, Point, SectionPlane, Slabs, Wire,
};

pub(crate) type Linear = [[f64; 3]; 3];

const IDENTITY: Linear = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// How far a placement may be from a rotation before it counts as scaled. SketchUp stores
/// rotations with rounding errors far below this.
const TOLERANCE: f64 = 1e-6;

impl Document {
    /// The same model with every transform a rotation and a move, possibly mirrored, for programs
    /// that can't place a scaled copy. A part placed at another scale becomes a part of its own
    /// with the scale applied to its points, those of its wires included; copies at the same scale
    /// still share one part.
    ///
    /// The faces of scaled copies are checked again. Each call judges the faces of a part once as
    /// they are, and those of its copies, under one bound on the comparing for the whole call.
    pub fn with_rigid_placements(&self, limits: &Limits) -> Result<Document, Error> {
        let (out, _) = self.rigid(limits, MOST_COMPARED)?;
        Ok(out)
    }

    /// [`Document::with_rigid_placements`] with `compare` comparisons at most. Also returns how
    /// many it took.
    fn rigid(&self, limits: &Limits, compare: usize) -> Result<(Document, usize), Error> {
        let mut out = Document {
            unnamed_tags: self.unnamed_tags,
            unnamed_placement_tags: self.unnamed_placement_tags,
            unnamed_wires: self.unnamed_wires,
            unnamed_drawn_tags: self.unnamed_drawn_tags,
            shown_hidden_faces: self.shown_hidden_faces,
            untagged_faces: self.untagged_faces,
            unread_tag_folders: self.unread_tag_folders,
            older_faces: self.older_faces,
            sewn: self.sewn,
            cells: self.cells,
            left_out: self.left_out,
            materials: self.materials.clone(),
            thin_faces: self.thin_faces,
            bent_faces: self.bent_faces,
            invalid_faces: self.invalid_faces,
            unchecked_faces: self.unchecked_faces,
            unchecked_slabs: self.unchecked_slabs,
            unit: self.unit,
            version: self.version.clone(),
            // The instances stay in their places, so what a scene hides does too. A section plane
            // has the scenes it cuts in with it.
            scenes: self.scenes.clone(),
            view: self.view,
            name: self.name.clone(),
            description: self.description.clone(),
            attributes: self.attributes.clone(),
            ..Document::default()
        };
        let mut parts: HashMap<(usize, [i64; 9]), usize> = HashMap::new();
        let mut work = Work {
            split: 0,
            compare: Cell::new(compare),
            slabs: Cell::new(MOST_COMPARED),
        };
        let short = loops::limits(&self.instances, self.parts.len());
        // By part: how its faces were judged, and which of them copies newly fault, so that a face
        // counts once however many copies there are.
        let mut before: HashMap<usize, Vec<Source>> = HashMap::new();
        let mut found: HashMap<usize, Found> = HashMap::new();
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
                    let limit = short.get(instance.part).copied().unwrap_or(SHORT);
                    // A larger copy elsewhere may have left edges that are short at this size.
                    // Rounding in a rotation is no scale.
                    let check = rest != IDENTITY || limit < SHORT * (1.0 - TOLERANCE);
                    let scale = uniform(&rest);
                    let judged = if check {
                        let judged = before.entry(instance.part).or_insert_with(|| {
                            let faces = source.bodies.iter().flat_map(Body::all_faces);
                            // At the size of this copy, so that the answer may do for it too.
                            let strict = scale.map_or(limit, |s| limit.max(SHORT / s));
                            let judged = faces.map(|face| Source::new(face, limit, strict, &work));
                            judged.collect()
                        });
                        Some(judged.as_slice())
                    } else {
                        None
                    };
                    let found = found.entry(instance.part).or_default();
                    let copy = scaled(source, (&rest, scale), judged, found, &mut work)
                        .ok_or_else(vast)?;
                    // Splitting bent faces makes it larger.
                    count(bytes(&copy).saturating_sub(bytes(source)))?;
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
        for found in found.into_values() {
            out.thin_faces += found.thin.len();
            out.bent_faces += found.bent.len();
            out.invalid_faces += found.invalid.len();
            out.unchecked_faces += found.unchecked.len();
            out.unchecked_slabs += found.slabs.len();
        }
        Ok((out, compare - work.compare.get()))
    }
}

/// What is left of the limits that all copies of one document share.
struct Work {
    split: usize,
    compare: Cell<usize>,
    /// The comparisons left to check the outlines of slabs with. They have a bound of their own, so
    /// that they take none from the checks of the faces.
    slabs: Cell<usize>,
}

/// What was found of a face of a part as it is.
struct Source {
    /// `None` where the bound on comparing was used up before it was reached.
    check: Option<Check>,
    /// The smallest limit, in the part's millimeters, at which the face is known to be clear of
    /// itself. A copy scaled alike in every direction, whose limit is at least that large there,
    /// is then sound too.
    clear: Option<f64>,
}

impl Source {
    fn new(face: &Face, limit: f64, strict: f64, work: &Work) -> Source {
        let judge = |limit| {
            let (check, area) = loops::judge_area(face, limit, &work.compare);
            let cut_off = check == Check::Unchecked && work.compare.get() == 0;
            ((!cut_off).then_some(check), area)
        };
        let (first, area) = judge(strict);
        // One without an area at that size is not looked at, and may not pass a smaller limit.
        if area {
            return Source {
                check: first,
                clear: Some(strict),
            };
        }
        let check = if strict > limit {
            judge(limit).0
        } else {
            first
        };
        Source { check, clear: None }
    }
}

/// The scale of a map that only scales, and by the same in every direction.
fn uniform(rest: &Linear) -> Option<f64> {
    let [[s, ..], ..] = *rest;
    let near = |(i, row): (usize, &Point)| {
        let mut values = row.iter().enumerate();
        values.all(|(j, &value)| (value - if i == j { s } else { 0.0 }).abs() <= s * 1e-12)
    };
    (s > 0.0 && rest.iter().enumerate().all(near)).then_some(s)
}

/// The faces of one part that scaled copies newly fault, by their place among all of its faces.
#[derive(Default)]
struct Found {
    /// The bodies whose slabs were lost as there was not enough left to check them, by their place
    /// in the part.
    slabs: HashSet<usize>,
    thin: HashSet<usize>,
    bent: HashSet<usize>,
    invalid: HashSet<usize>,
    unchecked: HashSet<usize>,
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
        let cones = body.cones.iter().map(Cone::bytes);
        let turned = body.turned.iter().map(Turned::bytes);
        let round = cylinders.chain(cones).chain(turned);
        // A body that turns open gives each cavity a body and a tag of its own.
        let own = size_of::<Body>().saturating_mul(1 + body.cavities.len());
        let cavities = body.cavities.iter();
        let tags = cavities.map(|cavity| cavity.layer.as_ref().map_or(0, String::len));
        let tags = tag + tags.sum::<usize>();
        let slabs = body.slabs.as_ref().map_or(0, Slabs::bytes);
        let shapes = round.sum::<usize>() + slabs;
        own.saturating_add(tags + faces.sum::<usize>() + shapes)
    });
    let texts = [&part.guid, &part.description].into_iter().flatten();
    let texts = part.name.len() + texts.map(String::len).sum::<usize>();
    let notes = part.notes.iter().map(Note::bytes).sum::<usize>();
    let dimensions = part.dimensions.iter().map(Dimension::bytes).sum::<usize>();
    let guides = part.guides.iter().map(Guide::bytes).sum::<usize>();
    let planes = part.section_planes.iter().map(SectionPlane::bytes);
    let wires = part.wires.iter().map(Wire::bytes).sum::<usize>();
    let drawn = wires + notes + dimensions + guides + planes.sum::<usize>();
    let attributes = part.attributes.iter().map(AttributeSet::bytes);
    let attributes = attributes.sum::<usize>();
    size_of::<Part>() + texts + drawn + attributes + bodies.sum::<usize>()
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
/// direction. With `judged`, how the faces of `source` were judged as they are, the copy is checked
/// again, and `found` gets what is newly wrong. `None` when a point ends up too large to be a
/// number.
fn scaled(
    source: &Part,
    (rest, scale): (&Linear, Option<f64>),
    judged: Option<&[Source]>,
    found: &mut Found,
    work: &mut Work,
) -> Option<Part> {
    let mut part = source.clone();
    let Some(judged) = judged else {
        return Some(part);
    };
    let moved = *rest != IDENTITY;
    if moved {
        let wires = std::mem::take(&mut part.wires).into_iter();
        part.wires = wires
            .map(|wire| wire.transformed(|p| apply(rest, p)))
            .collect::<Option<_>>()?;
        for note in &mut part.notes {
            note.rescale(rest)?;
        }
        for dimension in &mut part.dimensions {
            dimension.rescale(rest, scale)?;
        }
        for guide in &mut part.guides {
            guide.rescale(rest)?;
        }
        for plane in &mut part.section_planes {
            plane.rescale(rest)?;
        }
    }
    {
        let mut bodies = Vec::with_capacity(part.bodies.len());
        let copies = std::mem::take(&mut part.bodies);
        let mut start = 0;
        for (at, (mut body, source)) in copies.into_iter().zip(&source.bodies).enumerate() {
            if moved {
                if let Some(open) = &mut body.open {
                    open.at = apply(rest, open.at);
                    if !open.at.iter().all(|value| value.is_finite()) {
                        return None;
                    }
                }
                let cavities = body
                    .cavities
                    .iter_mut()
                    .flat_map(|cavity| &mut cavity.faces);
                for Face { outer, holes, .. } in body.faces.iter_mut().chain(cavities) {
                    for point in outer.iter_mut().chain(holes.iter_mut().flatten()) {
                        *point = apply(rest, *point);
                        if !point.iter().all(|value| value.is_finite()) {
                            return None;
                        }
                    }
                }
                // A cylinder or cone that is no longer round is left to its faces.
                let cylinders = body.cylinders.iter();
                body.cylinders = cylinders
                    .filter_map(|c| c.transformed(|p| apply(rest, p)))
                    .collect();
                let cones = body.cones.iter();
                body.cones = cones
                    .filter_map(|c| c.transformed(|p| apply(rest, p)))
                    .collect();
                // Slabs whose outlines are no longer across their axis are left to the faces too.
                let slabs = body.slabs.take();
                let slabs = slabs.map(|s| s.transformed(|p| apply(rest, p), &work.slabs));
                if matches!(slabs, Some(Err(Check::Unchecked))) {
                    found.slabs.insert(at);
                }
                body.slabs = slabs.and_then(Result::ok);
                body.turned = turned::whole_sets(&body.turned, |turned| {
                    turned.transformed(|p| apply(rest, p))
                });
            }
            let (short, merged) = loops::rescaled(&mut body);
            if merged {
                body.slabs = None;
            }
            // Judged before bent faces are split, while each is still in its place.
            let mut faces = 0;
            for (place, face) in body.all_faces().enumerate() {
                faces += 1;
                let index = start + place;
                let as_it_is = judged.get(index);
                // Scaling alone takes a sound face to a sound one, unless a corner was merged.
                let clear = as_it_is.and_then(|source| source.clear);
                if !merged && scale.zip(clear).is_some_and(|(s, c)| SHORT / s <= c) {
                    continue;
                }
                let was = as_it_is.and_then(|source| source.check);
                match loops::judge(face, SHORT, &work.compare) {
                    Check::Invalid if was != Some(Check::Invalid) => found.invalid.insert(index),
                    // One known to be invalid counts as that alone.
                    Check::Unchecked if matches!(was, None | Some(Check::Valid)) => {
                        found.unchecked.insert(index)
                    }
                    _ => false,
                };
            }
            // A face that is just as it was has no flaw that it did not have.
            if moved || merged || short.iter().any(Option::is_some) {
                check_planes(body, source, short, (start, &mut *found), work, &mut bodies);
            } else {
                bodies.push(body);
            }
            start += faces;
        }
        // The GUID names the definition's own shape.
        if moved || bodies != source.bodies {
            part.guid = None;
        }
        part.bodies = bodies;
    }
    Some(part)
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
    /// Where these faces of the body are now, with `from` as the new place of the first face of
    /// this shell. Nothing when one is on another shell, or was split.
    fn places(&self, faces: &[usize], from: usize) -> Option<Vec<usize>> {
        let now = |&face: &usize| {
            let now = self.moved.get(face.checked_sub(self.start)?).copied()?;
            Some(from + now?)
        };
        faces.iter().map(now).collect()
    }

    /// The cylinders on this shell, all of whose faces are whole, with `from` as the new place of
    /// its first face.
    fn cylinders<'a>(
        &'a self,
        all: &'a [Cylinder],
        from: usize,
    ) -> impl Iterator<Item = Cylinder> + 'a {
        all.iter().filter_map(move |cylinder| {
            Some(Cylinder {
                faces: self.places(&cylinder.faces, from)?,
                ..cylinder.clone()
            })
        })
    }

    /// The cones, likewise.
    fn cones<'a>(&'a self, all: &'a [Cone], from: usize) -> impl Iterator<Item = Cone> + 'a {
        all.iter().filter_map(move |cone| {
            Some(Cone {
                faces: self.places(&cone.faces, from)?,
                ..cone.clone()
            })
        })
    }

    /// The parts of balls and rings on this shell, as [`Shell::cylinders`]. A set is there whole or
    /// not at all.
    fn turned(&self, all: &[Turned], from: usize) -> Vec<Turned> {
        turned::whole_sets(all, |turned| {
            turned.moved(|face| {
                let now = self.moved.get(face.checked_sub(self.start)?).copied()?;
                Some(from + now?)
            })
        })
    }
}

/// Scaling can leave a face of `source` without a plane, as [`copy_flaw`] sees it. A newly bent
/// one is split as when the file was read, and stays whole where that is not certain. Where a face
/// then has no plane, or a shell has an edge in `short`, the body is not closed, and each of its
/// cavities is a body of its own. `found` gets the faces that became too thin, and bent, counted
/// from `first`.
fn check_planes(
    mut body: Body,
    source: &Body,
    short: Vec<Option<(OpenReason, Point)>>,
    (first, found): (usize, &mut Found),
    work: &mut Work,
    out: &mut Vec<Body>,
) {
    // A face that had no plane before is left as it was.
    let newly = |(after, before): (&Face, &Face)| {
        // Asked second, as a face of a copy is seldom at fault.
        copy_flaw(before, after).filter(|_| flaw(before).is_none())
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
    // They may no longer say what the faces do.
    body.slabs = None;
    let mut joined = flat::joined(body.all_faces());
    let cavities = std::mem::take(&mut body.cavities).into_iter();
    let (hollows, looks): (Vec<_>, Vec<_>) = cavities
        .map(|cavity| (cavity.faces, (cavity.layer, cavity.hidden)))
        .unzip();
    let shells = std::iter::once(std::mem::take(&mut body.faces)).chain(hollows);
    let mut looks = looks.into_iter();
    let mut changed = changed.into_iter();
    let mut start = 0;
    let mut place = 0;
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
                let wrong = changed.next().flatten();
                // Where it was among all faces of the part.
                let index = first + place;
                place += 1;
                match wrong {
                    Some((OpenReason::BentFace, _)) => {
                        found.bent.insert(index);
                        let split = &mut work.split;
                        if let Some(triangles) = flat::split_face(
                            &face,
                            &mut joined,
                            split,
                            (SHORT, flat::MOST_SPLIT_OFF),
                        ) {
                            made.moved.push(None);
                            made.faces.extend(triangles);
                            continue;
                        }
                    }
                    Some(_) => {
                        found.thin.insert(index);
                    }
                    None => {}
                }
                if let Some(wrong) = wrong {
                    if made.worst.is_none_or(|worst| wrong.0 < worst.0) {
                        made.worst = Some(wrong);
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
    let cones = std::mem::take(&mut body.cones);
    let turned = std::mem::take(&mut body.turned);
    if turns_open {
        body.closed = false;
        body.open = flaw.map(whole);
    }
    if turns_open && shells.len() > 1 {
        let mut shells = shells.into_iter();
        if let Some(mut outer) = shells.next() {
            body.cylinders = outer.cylinders(&cylinders, 0).collect();
            body.cones = outer.cones(&cones, 0).collect();
            body.turned = outer.turned(&turned, 0);
            body.faces = std::mem::take(&mut outer.faces);
        }
        out.push(body);
        for mut shell in shells {
            let (layer, hidden) = looks.next().unwrap_or_default();
            let sound = shell.worst.is_none();
            let mut on: Vec<_> = shell.cylinders(&cylinders, 0).collect();
            let mut pointed: Vec<_> = shell.cones(&cones, 0).collect();
            let mut turned = shell.turned(&turned, 0);
            if sound {
                // As a solid of its own it looks the other way, and the side that showed the
                // hollow is inside it.
                for face in &mut shell.faces {
                    face.outer.reverse();
                    face.holes.iter_mut().for_each(|hole| hole.reverse());
                    (face.color, face.material) = (None, None);
                }
                on.iter_mut().for_each(|c| c.outward = !c.outward);
                pointed.iter_mut().for_each(|c| c.outward = !c.outward);
                turned.iter_mut().for_each(Turned::turn_over);
            }
            out.push(Body {
                faces: shell.faces,
                cavities: Vec::new(),
                cylinders: on,
                cones: pointed,
                slabs: None,
                turned,
                closed: sound,
                open: shell.worst.map(whole),
                layer,
                hidden,
            });
        }
        return;
    }
    let mut from = 0;
    for (index, mut shell) in shells.into_iter().enumerate() {
        body.cylinders.extend(shell.cylinders(&cylinders, from));
        body.cones.extend(shell.cones(&cones, from));
        body.turned.extend(shell.turned(&turned, from));
        let faces = std::mem::take(&mut shell.faces);
        from += faces.len();
        match index {
            0 => body.faces = faces,
            _ => {
                let (layer, hidden) = looks.next().unwrap_or_default();
                body.cavities.push(Cavity {
                    faces,
                    layer,
                    hidden,
                });
            }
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

pub(crate) fn apply(m: &Linear, p: Point) -> Point {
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

/// A direction at length one, or nothing for one that is not finite or has no length.
pub(crate) fn unit_of(p: Point) -> Option<Point> {
    let [x, y, z] = p.map(f64::abs);
    let largest = x.max(y).max(z);
    // Divided first, as the squares of very small and very large numbers are lost.
    unit(p.map(|value| value / largest), 1.0)
}

/// The direction something that runs along `p` has after a scale.
pub(crate) fn direction(scale: &Linear, p: Point) -> Option<Point> {
    unit_of(apply(scale, p))
}

/// The direction a plane facing `p` faces after a scale. It stays square to the plane, which `p`
/// itself, moved along, would not.
pub(crate) fn normal(scale: &Linear, p: Point) -> Option<Point> {
    let sizes = scale.as_flattened().iter().map(|value| value.abs());
    let largest = sizes.fold(0.0, f64::max);
    // Its products are then no larger than one.
    let [x, y, z] = columns(&scale.map(|row| row.map(|value| value / largest)));
    unit_of(apply(&columns(&[cross(y, z), cross(z, x), cross(x, y)]), p))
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
            ..Face::default()
        };
        let body = Body {
            faces: vec![face.clone()],
            cavities: vec![Cavity {
                faces: vec![face],
                ..Cavity::default()
            }],
            cylinders: Vec::new(),
            cones: Vec::new(),
            slabs: None,
            turned: Vec::new(),
            closed: false,
            open: None,
            layer: None,
            hidden: false,
        };
        let part = |name: &str| Part {
            name: name.into(),
            bodies: vec![body.clone()],
            ..Part::default()
        };
        Document {
            parts: vec![part("a"), part("b")],
            instances,
            ..Document::default()
        }
    }

    #[test]
    fn a_cone_moves_with_its_faces_and_goes_when_one_was_split() {
        let cone = |faces: Vec<usize>| Cone {
            radii: [5.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            centers: [[0.0; 3], [0.0, 0.0, 10.0]],
            start: [1.0, 0.0, 0.0],
            sweep: 1.0,
            outward: true,
            faces,
            rims: [Vec::new(), Vec::new()],
            shared: [false; 2],
        };
        // The faces 6 to 8 of the body, of which the second became two triangles.
        let shell = Shell {
            faces: Vec::new(),
            start: 6,
            moved: vec![Some(0), None, Some(3)],
            worst: None,
        };
        let all = [vec![8, 6], vec![6, 7], vec![5, 6], vec![8, 9]].map(cone);
        let found: Vec<Cone> = shell.cones(&all, 10).collect();
        assert_eq!(found, [cone(vec![13, 10])]);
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
            material: None,
            attributes: Vec::new(),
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
        let turned: Vec<_> = bodies(0)[0].cavities[0].faces[0]
            .outer
            .iter()
            .rev()
            .collect();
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
    fn faces_that_different_copies_fault_each_count() {
        let mut doc = document(Vec::new());
        let body = &mut doc.parts[0].bodies[0];
        body.faces = vec![body.faces[0].clone(), body.faces[0].clone()];
        body.cavities = Vec::new();
        // Slivers that flattening one way, and not the other, leaves without a plane.
        body.faces[0].outer = vec![[0.0; 3], [100.0, 0.0, 0.0], [50.0, 1e-6, 0.0]];
        body.faces[1].outer = vec![[0.0; 3], [1e-6, 50.0, 0.0], [0.0, 100.0, 0.0]];
        let flat_y = [[1.0, 0.0, 0.0], [0.0, 1e-5, 0.0], [0.0, 0.0, 1.0]];
        let flat_x = [[1e-5, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let twice_flat_y = [[2.0, 0.0, 0.0], [0.0, 1e-5, 0.0], [0.0, 0.0, 1.0]];
        doc.instances = [flat_y, flat_x, twice_flat_y]
            .map(|scale| placed(0, None, scale, [0.0; 3]))
            .to_vec();
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        assert_eq!(rigid.thin_faces, 2);
    }

    #[test]
    fn copies_share_one_budget_of_comparisons() {
        let corners = 3000;
        let mut doc = document(Vec::new());
        let body = &mut doc.parts[0].bodies[0];
        body.cavities = Vec::new();
        body.faces[0].outer = (0..corners)
            .map(|i| {
                let (sin, cos) =
                    (f64::from(i) * std::f64::consts::TAU / f64::from(corners)).sin_cos();
                [1000.0 * cos, 1000.0 * sin, 0.0]
            })
            .collect();
        let compared = |doc: &Document, scales: u32, most: usize| {
            let mut doc = doc.clone();
            doc.instances = (0..scales)
                .map(|i| {
                    let s = f64::from(i + 2);
                    let scale = [[s, 0.0, 0.0], [0.0, s, 0.0], [0.0, 0.0, s]];
                    placed(0, None, scale, [0.0; 3])
                })
                .collect();
            let (rigid, spent) = doc.rigid(&Limits::default(), most).unwrap();
            (spent, rigid.unchecked_faces)
        };
        // The source is judged once, however many copies there are.
        let all = |scales| compared(&doc, scales, MOST_COMPARED).0;
        let (one, two, three) = (all(1), all(2), all(3));
        assert!(two - one < one && three - two < one);
        // With little left, no more than that is done, and the face counts as unchecked.
        assert_eq!(compared(&doc, 50, 1000), (1000, 1));
    }

    #[test]
    fn a_face_invalid_as_it_is_is_not_counted_as_unchecked_too() {
        let mut doc = document(Vec::new());
        let body = &mut doc.parts[0].bodies[0];
        body.cavities = Vec::new();
        // Two sides that cross.
        body.faces[0].outer = vec![[0.0; 3], [9.0, 9.0, 0.0], [9.0, 0.0, 0.0], [0.0, 5.0, 0.0]];
        let left = Cell::new(MOST_COMPARED);
        let check = loops::judge(&body.faces[0], SHORT, &left);
        assert_eq!(check, Check::Invalid);
        let half = [[0.5, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.5]];
        doc.instances = vec![placed(0, None, half, [0.0; 3])];
        doc.invalid_faces = 1;
        // Just enough for the face as it is, at the copy's size and at its own, and nothing for
        // the copy.
        let enough = 2 * (MOST_COMPARED - left.get());
        let (rigid, _) = doc.rigid(&Limits::default(), enough).unwrap();
        assert_eq!((rigid.invalid_faces, rigid.unchecked_faces), (1, 0));
    }

    #[test]
    fn a_sound_face_is_judged_once_for_a_copy_scaled_alike() {
        let mut doc = document(Vec::new());
        let body = &mut doc.parts[0].bodies[0];
        body.cavities = Vec::new();
        body.faces[0].outer = vec![[0.0; 3], [9.0, 0.0, 0.0], [9.0, 9.0, 0.0], [0.0, 9.0, 0.0]];
        let left = Cell::new(MOST_COMPARED);
        assert_eq!(loops::judge(&body.faces[0], SHORT, &left), Check::Valid);
        let one = MOST_COMPARED - left.get();
        let spent = |scale: Linear| {
            let mut doc = doc.clone();
            doc.instances = vec![placed(0, None, scale, [0.0; 3])];
            doc.rigid(&Limits::default(), MOST_COMPARED).unwrap().1
        };
        let alike = [[0.5, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.5]];
        let stretched = [[0.5, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 0.5]];
        assert_eq!(spent(alike), one);
        assert!(spent(stretched) > one);
    }

    #[test]
    fn a_direction_has_length_one_however_long_it_was() {
        for size in [1e-300, 1.0, 1e300] {
            let [x, y, z] = unit_of([3.0 * size, 0.0, 4.0 * size]).unwrap();
            assert!(close(&[x, y, z], &[0.6, 0.0, 0.8]), "{size}");
        }
        for none in [[0.0; 3], [f64::NAN, 1.0, 0.0], [f64::INFINITY, 1.0, 0.0]] {
            assert_eq!(unit_of(none), None, "{none:?}");
        }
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
            ..Face::default()
        };
        doc.parts.push(Part {
            name: "Big".into(),
            bodies: vec![Body {
                faces: vec![face],
                cavities: Vec::new(),
                cylinders: Vec::new(),
                cones: Vec::new(),
                slabs: None,
                turned: Vec::new(),
                closed: false,
                open: None,
                layer: None,
                hidden: false,
            }],
            ..Part::default()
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
