//! Joins pieces of one solid that the file stores in separate placements, as some programs write
//! them: hundreds of groups or components with a face or a few each.
//!
//! The border edges of the pieces, those with one face, are laid side by side. Where exactly two
//! coincide they become one edge, and the pieces that hang together through such edges become one
//! definition, which then goes the same way as one read from the file. So the joined body is closed
//! by the same check, and no hole is filled.
//!
//! In the files this was made for, an edge that coincides with no other faces a row of shorter ones
//! on the same line, or is on a ring around a hole or a crack that no face in the file fills. The
//! first kind joins here, and the second stays open.
//!
//! The outside of a hollow solid and its hollow share no edge. Where both close, and the file says
//! for certain which is which, they become one definition too.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use openskp::{ArcCurve, CoEdge, Definition, Edge, EntityId, Vertex};

use crate::loops;
use crate::map::{
    cross, dot, hollows, length, minus, part_of, Groups, Look, Paint, IDENTITY, MM_PER_INCH,
};
use crate::tags::Budget;
use crate::{Body, Document, Error, Part, Point};

/// Pieces with a corner farther out than this many times the tolerance, usually a thousand
/// kilometers, are left alone. Up to there, the steps between numbers are far below the tolerance.
const FAR: f64 = 2e13;

/// Bounds the steps to find the corners that lie on lone edges: this many for each such edge, and
/// some more for all. The files we have looked at take less than half of that. Edges past it are
/// not split. As much, for each border edge, bounds the search for lone edges that lie along
/// others for a part of their length. Those that it doesn't reach are not kept from joining.
const STEPS: usize = 1024;
const MORE_STEPS: usize = 1_000_000;

/// What [`Options::sew`](crate::Options::sew) joined.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sewn {
    /// Placements that went into joined bodies. They and their parts are no longer there.
    pub pieces: usize,
    /// Bodies that came of them. A joined part has more than one when a piece had, and not all of
    /// them hang together. A solid with its hollows is one.
    pub bodies: usize,
    /// How many of the placements in [`Sewn::pieces`] had a name of their own, which is lost.
    pub lost_names: usize,
    /// The descriptions their parts had, which are lost.
    pub lost_descriptions: usize,
    /// The sets of attributes that they and their parts had, which are lost. Zero unless
    /// [`Options::attributes`](crate::Options::attributes) asks for attributes, as they are not read
    /// without it.
    pub lost_attributes: usize,
}

/// One placement that may be joined to others.
struct Piece<'a> {
    instance: usize,
    definition: &'a Definition,
    transform: [f64; 16],
}

/// Pieces that became one part.
struct Joined {
    instances: Vec<usize>,
    part: Part,
    limit: f64,
}

/// Joins what can be joined in `doc`, whose last parts are made from `found`. `short` has the limit
/// for short edges of each part.
pub(crate) fn sew(
    look: &Look,
    found: &[&Definition],
    short: &mut Vec<f64>,
    budget: &mut Budget,
    doc: &mut Document,
) -> Result<(), Error> {
    let alike = alike(doc, found);
    if alike.is_empty() {
        return Ok(());
    }
    let scales = loops::scales(&doc.instances, doc.parts.len());
    // The faces of the file are counted by now, and are not to be counted again.
    let counts = (
        (budget.thin_faces, budget.bent_faces),
        (budget.shown_hidden_faces, budget.untagged_faces),
    );
    let mut joined = Vec::new();
    // From where the reading stopped, so that the hollows found here can be found again when their
    // body is made, and the file still opens.
    let mut hollow_work = budget.cavity_work;
    for pieces in alike {
        let first = pieces.first().and_then(|p| doc.instances.get(p.instance));
        let above = first.and_then(|first| doc.instances.get(first.parent?));
        // The parts of the pieces are placed once, so what holds them is, too.
        let scale = above.and_then(|above| scales.get(above.part));
        let scale = scale.copied().unwrap_or(1.0);
        let name = above.and_then(|above| {
            let part = doc.parts.get(above.part).map(|part| part.name.as_str());
            above.name.as_deref().or(part)
        });
        let limit = loops::short_at(scale);
        let tolerance = limit / 2.0;
        let sheets = Net::new(&pieces, tolerance * FAR).sewn(tolerance);
        for sheet in with_hollows(sheets, look, &mut hollow_work)? {
            let placement = |&piece: &usize| pieces.get(piece).map(|piece| piece.instance);
            let paint = |piece| {
                let instance = doc.instances.get(placement(piece)?)?;
                let (color, material) = (instance.color?, instance.material?);
                Some(Paint { color, material })
            };
            let paints: Vec<Option<Paint>> = sheet.owners.iter().map(paint).collect();
            // Counted, as many joined parts can take the name of one parent.
            let name = budget.keep(name)?.unwrap_or_default();
            joined.push(Joined {
                instances: sheet.pieces.iter().filter_map(placement).collect(),
                part: part_of(&sheet.definition, &name, &paints, look, budget, scale)?,
                limit,
            });
        }
    }
    (
        (budget.thin_faces, budget.bent_faces),
        (budget.shown_hidden_faces, budget.untagged_faces),
    ) = counts;
    if !joined.is_empty() {
        // These go by the place of a face in the document, which is another one now.
        budget.sound.clear();
        replace(doc, short, joined);
    }
    Ok(())
}

/// The placements that may be joined, together with those they may be joined to.
fn alike<'a>(doc: &Document, found: &[&'a Definition]) -> Vec<Vec<Piece<'a>>> {
    let first = doc.parts.len().saturating_sub(found.len());
    let mut times = vec![0_usize; doc.parts.len()];
    let mut holds = vec![false; doc.instances.len()];
    for instance in &doc.instances {
        if let Some(times) = times.get_mut(instance.part) {
            *times += 1;
        }
        if let Some(holds) = instance.parent.and_then(|parent| holds.get_mut(parent)) {
            *holds = true;
        }
    }
    // One that a scene hides has to stay a placement of its own.
    let hidden = doc.scenes.iter().flat_map(|scene| &scene.hidden_instances);
    let hidden: HashSet<usize> = hidden.flatten().copied().collect();
    let mut alike: BTreeMap<_, Vec<Piece>> = BTreeMap::new();
    for (index, (instance, &holds)) in doc.instances.iter().zip(&holds).enumerate() {
        if holds || hidden.contains(&index) || times.get(instance.part) != Some(&1) {
            continue;
        }
        let definition = instance.part.checked_sub(first);
        let definition = definition.and_then(|index| found.get(index));
        let (Some(&definition), Some(part)) = (definition, doc.parts.get(instance.part)) else {
            continue;
        };
        let Some(first) = part.bodies.first().filter(|_| !drawn(part)) else {
            continue;
        };
        let same = |body: &Body| (&body.layer, body.hidden) == (&first.layer, first.hidden);
        if !part.bodies.iter().all(|body| !body.closed && same(body)) {
            continue;
        }
        let key = (
            instance.parent,
            instance.layer.as_deref(),
            instance.hidden,
            first.layer.as_deref(),
            first.hidden,
        );
        alike.entry(key).or_default().push(Piece {
            instance: index,
            definition,
            transform: instance.transform,
        });
    }
    alike.into_values().filter(|all| all.len() > 1).collect()
}

/// Whether a part holds more than faces, which would be lost if it were joined to others.
fn drawn(part: &Part) -> bool {
    !(part.wires.is_empty()
        && part.notes.is_empty()
        && part.dimensions.is_empty()
        && part.guides.is_empty()
        && part.section_planes.is_empty())
}

/// Puts each joined part in the place of the first piece that went into it, and takes the others
/// out.
fn replace(doc: &mut Document, short: &mut Vec<f64>, joined: Vec<Joined>) {
    let mut no_part = vec![false; doc.parts.len()];
    let mut no_instance = vec![false; doc.instances.len()];
    for made in joined {
        let Some((&first, others)) = made.instances.split_first() else {
            continue;
        };
        doc.sewn.pieces += made.instances.len();
        doc.sewn.bodies += made.part.bodies.len();
        let pieces = made.instances.iter();
        for instance in pieces.filter_map(|&at| doc.instances.get(at)) {
            doc.sewn.lost_names += usize::from(instance.name.is_some());
            doc.sewn.lost_attributes += instance.attributes.len();
            if let Some(part) = doc.parts.get(instance.part) {
                doc.sewn.lost_descriptions += usize::from(part.description.is_some());
                doc.sewn.lost_attributes += part.attributes.len();
            }
        }
        for &other in others {
            let part = doc.instances.get(other).map(|instance| instance.part);
            if let Some(gone) = part.and_then(|part| no_part.get_mut(part)) {
                *gone = true;
            }
            if let Some(gone) = no_instance.get_mut(other) {
                *gone = true;
            }
        }
        let Some(instance) = doc.instances.get_mut(first) else {
            continue;
        };
        // Its parent, its tag, and whether it is hidden are those of all the pieces.
        instance.name = None;
        instance.transform = IDENTITY;
        (instance.color, instance.material) = (None, None);
        instance.attributes.clear();
        if let Some(part) = doc.parts.get_mut(instance.part) {
            *part = made.part;
        }
        if let Some(limit) = short.get_mut(instance.part) {
            *limit = made.limit;
        }
    }
    let (parts, instances) = (places(&no_part), places(&no_instance));
    keep(&mut doc.parts, &no_part);
    keep(short, &no_part);
    keep(&mut doc.instances, &no_instance);
    let now = |places: &[usize], old: usize| places.get(old).copied().unwrap_or(old);
    doc.root = doc.root.map(|root| now(&parts, root));
    for instance in &mut doc.instances {
        instance.part = now(&parts, instance.part);
        instance.parent = instance.parent.map(|parent| now(&instances, parent));
    }
    let hidden = doc.scenes.iter_mut();
    let hidden = hidden.flat_map(|scene| scene.hidden_instances.iter_mut().flatten());
    for instance in hidden {
        *instance = now(&instances, *instance);
    }
}

/// Where each thing is once those that are gone are taken out.
fn places(gone: &[bool]) -> Vec<usize> {
    let mut next = 0;
    let place = |&gone: &bool| {
        let place = next;
        next += usize::from(!gone);
        place
    };
    gone.iter().map(place).collect()
}

fn keep<T>(all: &mut Vec<T>, gone: &[bool]) {
    let mut gone = gone.iter();
    all.retain(|_| gone.next() != Some(&true));
}

/// An edge of one piece that a face uses, by its two corners.
struct Wire {
    ends: [usize; 2],
    soft: bool,
    arc: Option<usize>,
    /// How often a face walks it, and the first two faces that do, each with whether it goes from
    /// the first end to the second.
    times: usize,
    users: [(usize, bool); 2],
}

struct NetFace<'a> {
    piece: usize,
    face: &'a openskp::Face,
    /// The wires of each loop in order, each with whether it is walked from its first end.
    loops: Vec<Vec<(usize, bool)>>,
}

/// The faces of all pieces that may join, where they are under their common parent.
struct Net<'a> {
    corners: Vec<Point>,
    wires: Vec<Wire>,
    faces: Vec<NetFace<'a>>,
    arcs: Vec<ArcCurve>,
    pieces: usize,
}

/// A corner of the net for each corner on a border: the one that stands for all those in its place.
struct Places {
    of: Vec<usize>,
    /// By the corner that stands for the place: something near it can't be told apart from it.
    unsure: HashSet<usize>,
}

impl Places {
    fn of(&self, corner: usize) -> usize {
        self.of.get(corner).copied().unwrap_or(corner)
    }

    /// The two places of a stretch, the lower number first.
    fn ends(&self, stretch: &Stretch) -> (usize, usize) {
        let (a, b) = (self.of(stretch.from), self.of(stretch.to));
        (a.min(b), a.max(b))
    }
}

/// A border edge, or a part of one between two corners that lie on it, in the direction from the
/// first end of its wire to the second.
#[derive(Clone, Copy)]
struct Stretch {
    wire: usize,
    from: usize,
    to: usize,
}

/// Two stretches that coincide, by their place in a list.
type Pair = [usize; 2];

/// The pieces that hang together, as one definition.
struct Sheet {
    pieces: Vec<usize>,
    definition: Definition,
    /// By face: the piece it is from.
    owners: Vec<usize>,
}

impl Sheet {
    /// Adds the faces of another sheet of the same net, which shares no corner or edge with it.
    fn take_in(&mut self, other: Sheet) {
        let Definition {
            vertices,
            edges,
            faces,
            arcs,
            ..
        } = other.definition;
        self.definition.vertices.extend(vertices);
        self.definition.edges.extend(edges);
        self.definition.arcs.extend(arcs);
        for face in faces.into_values() {
            let id = self.definition.faces.len() as EntityId;
            let face = openskp::Face { id, ..face };
            self.definition.faces.insert(id, face);
        }
        self.owners.extend(other.owners);
        self.pieces.extend(other.pieces);
        self.pieces.sort_unstable();
    }
}

/// The sheets of one net, with each that is a hollow in another one put into that one. The two share
/// no edge, but as two bodies they would fill the hollow.
fn with_hollows(sheets: Vec<Sheet>, look: &Look, work: &mut usize) -> Result<Vec<Sheet>, Error> {
    if sheets.len() < 2 {
        return Ok(sheets);
    }
    let definitions: Vec<&Definition> = sheets.iter().map(|sheet| &sheet.definition).collect();
    let holders = hollows(&definitions, look, work)?;
    let mut out = Vec::with_capacity(sheets.len());
    let mut held = Vec::new();
    for (sheet, holder) in sheets.into_iter().zip(holders) {
        match holder {
            Some(holder) => {
                held.push((holder, sheet));
                out.push(None);
            }
            None => out.push(Some(sheet)),
        }
    }
    for (holder, sheet) in held {
        // What holds a hollow is none itself, so it is still there.
        if let Some(Some(around)) = out.get_mut(holder) {
            around.take_in(sheet);
        }
    }
    Ok(out.into_iter().flatten().collect())
}

impl<'a> Net<'a> {
    /// Without the pieces that are damaged, or have a corner as far out as `far`.
    fn new(pieces: &[Piece<'a>], far: f64) -> Net<'a> {
        let mut net = Net {
            corners: Vec::new(),
            wires: Vec::new(),
            faces: Vec::new(),
            arcs: Vec::new(),
            pieces: pieces.len(),
        };
        for (index, piece) in pieces.iter().enumerate() {
            let (corners, wires) = (net.corners.len(), net.wires.len());
            let (faces, arcs) = (net.faces.len(), net.arcs.len());
            if net.add(index, piece, far).is_none() {
                net.corners.truncate(corners);
                net.wires.truncate(wires);
                net.faces.truncate(faces);
                net.arcs.truncate(arcs);
            }
        }
        net
    }

    /// `None` for a piece to leave out, of which some is added by then.
    fn add(&mut self, index: usize, piece: &Piece<'a>, far: f64) -> Option<()> {
        let (definition, transform) = (piece.definition, &piece.transform);
        // A mirrored face would be seen from behind if its loops ran the same way.
        let mirrored = mirrors(transform);
        let mut corners: HashMap<EntityId, usize> = HashMap::new();
        let mut wires: HashMap<EntityId, usize> = HashMap::new();
        let mut arcs: HashMap<EntityId, usize> = HashMap::new();
        for face in definition.faces.values() {
            let number = self.faces.len();
            let mut loops = Vec::with_capacity(face.loops.len());
            for around in &face.loops {
                let mut walked = Vec::with_capacity(around.len());
                for used in around {
                    let wire = match wires.get(&used.edge_id) {
                        Some(&wire) => wire,
                        None => {
                            let edge = definition.edges.get(&used.edge_id)?;
                            let mut corner = |id: EntityId| {
                                if let Some(&corner) = corners.get(&id) {
                                    return Some(corner);
                                }
                                let &Vertex { x, y, z, .. } = definition.vertices.get(&id)?;
                                let at = apply(transform, [x, y, z].map(|v| v * MM_PER_INCH));
                                if !at.iter().all(|value| value.abs() < far) {
                                    return None;
                                }
                                self.corners.push(at);
                                corners.insert(id, self.corners.len() - 1);
                                Some(self.corners.len() - 1)
                            };
                            let ends = [corner(edge.v1_id)?, corner(edge.v2_id)?];
                            let arc = edge.curve_id.and_then(|curve| {
                                if let Some(&arc) = arcs.get(&curve) {
                                    return Some(arc);
                                }
                                self.arcs
                                    .push(moved(definition.arcs.get(&curve)?, transform));
                                arcs.insert(curve, self.arcs.len() - 1);
                                Some(self.arcs.len() - 1)
                            });
                            self.wires.push(Wire {
                                ends,
                                soft: edge.soft || edge.smooth,
                                arc,
                                times: 0,
                                users: [(number, true); 2],
                            });
                            wires.insert(used.edge_id, self.wires.len() - 1);
                            self.wires.len() - 1
                        }
                    };
                    let forward = (used.orientation >= 0) != mirrored;
                    let known = self.wires.get_mut(wire)?;
                    if let Some(user) = known.users.get_mut(known.times) {
                        *user = (number, forward);
                    }
                    known.times += 1;
                    walked.push((wire, forward));
                }
                if mirrored {
                    walked.reverse();
                }
                loops.push(walked);
            }
            self.faces.push(NetFace {
                piece: index,
                face,
                loops,
            });
        }
        Some(())
    }

    fn at(&self, corner: usize) -> Point {
        self.corners.get(corner).copied().unwrap_or_default()
    }

    /// The face on a stretch of the border, and the corner it walks it from.
    fn walk(&self, stretch: &Stretch) -> Option<(usize, usize)> {
        let [(face, forward), _] = self.wires.get(stretch.wire)?.users;
        Some((face, if forward { stretch.from } else { stretch.to }))
    }

    /// The pieces that join, those of each result as one definition.
    fn sewn(&self, tolerance: f64) -> Vec<Sheet> {
        let border = self.wires.iter().enumerate();
        let border = border.filter(|(_, wire)| wire.times == 1);
        let whole: Vec<Stretch> = border
            .map(|(index, wire)| {
                let [from, to] = wire.ends;
                Stretch {
                    wire: index,
                    from,
                    to,
                }
            })
            .collect();
        let places = self.places(&whole, tolerance);

        // First how the faces of each piece lie to one another. A piece that has only one side
        // can't be turned over as a whole, so it joins nothing.
        let mut sides = Sides::new(self.faces.len());
        let mut torn = Vec::new();
        for wire in self.wires.iter().filter(|wire| wire.times == 2) {
            let [(a, one), (b, other)] = wire.users;
            if a != b && !sides.join(a, b, one == other) {
                torn.push(a);
            }
        }
        let torn: HashSet<usize> = torn.into_iter().map(|face| sides.find(face).0).collect();
        let fit = |one: &Stretch, two: &Stretch| {
            let (Some((a, from)), Some((b, start))) = (self.walk(one), self.walk(two)) else {
                return false;
            };
            let (low, high) = places.ends(one);
            let sure = !places.unsure.contains(&low) && !places.unsure.contains(&high);
            let ((first, turned), (second, over)) = (sides.find(a), sides.find(b));
            let whole = !torn.contains(&first) && !torn.contains(&second);
            // Two edges of one piece must run opposite ways as it is, as turning it over turns both.
            let same = places.of(from) == places.of(start);
            let agree = first != second || (turned != over) == same;
            a != b && sure && whole && agree
        };
        let (stretches, mut pairs) = self.pairs(whole, &places, tolerance, &fit);

        // Then how the pieces lie to one another. Where that comes out two ways, none of those that
        // hang together there join, as it is not certain which edges are to blame.
        let mut clash = Vec::new();
        let on = |index: usize| {
            let (face, start) = self.walk(stretches.get(index)?)?;
            Some((face, places.of(start)))
        };
        for &[one, two] in &pairs {
            if let (Some((a, from)), Some((b, start))) = (on(one), on(two)) {
                if !sides.join(a, b, from == start) {
                    clash.push(a);
                }
            }
        }
        let clash: HashSet<usize> = clash.into_iter().map(|face| sides.find(face).0).collect();
        pairs.retain(|&[one, _]| {
            on(one).is_some_and(|(face, _)| !clash.contains(&sides.find(face).0))
        });
        self.sheets(&stretches, &pairs, &places)
    }

    /// Finds the corners that are in one place. Each is given the nearest of a few that are farther
    /// than `tolerance` from one another. One that is near two of them leaves both unsure.
    fn places(&self, border: &[Stretch], tolerance: f64) -> Places {
        let corners = || border.iter().flat_map(|stretch| [stretch.from, stretch.to]);
        let size = 2.0 * tolerance;
        let mut cells: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
        let near = |cells: &HashMap<[i64; 3], Vec<usize>>, corner: usize| {
            let at = self.at(corner);
            let mut near: Vec<(f64, usize)> = Vec::new();
            // Also in the next cells, as far as the tolerance reaches.
            for cell in around(at, tolerance, size) {
                let others = cells.get(&cell).into_iter().flatten();
                let others = others.map(|&other| (length(minus(self.at(other), at)), other));
                near.extend(others.filter(|&(away, _)| away <= tolerance));
            }
            near
        };
        let mut stands: Vec<usize> = (0..self.corners.len()).collect();
        let mut done = vec![false; self.corners.len()];
        for corner in corners() {
            let new = done.get_mut(corner).is_some_and(|done| {
                let new = !*done;
                *done = true;
                new
            });
            // No two of those in a cell are nearer than the tolerance, so there are only a few.
            if new && near(&cells, corner).is_empty() {
                let cell = cell(self.at(corner), size);
                cells.entry(cell).or_default().push(corner);
            }
        }
        let mut unsure = HashSet::new();
        for corner in corners() {
            if !done.get_mut(corner).is_some_and(std::mem::take) {
                continue;
            }
            let near = near(&cells, corner);
            if near.len() > 1 {
                unsure.extend(near.iter().map(|&(_, other)| other));
            }
            let nearest = near.into_iter().min_by(|a, b| a.0.total_cmp(&b.0));
            if let (Some((_, nearest)), Some(slot)) = (nearest, stands.get_mut(corner)) {
                *slot = nearest;
            }
        }
        // An edge, on a border or not, may not lose its length.
        for wire in &self.wires {
            let [a, b] = wire.ends.map(|end| stands.get(end).copied().unwrap_or(end));
            if a == b {
                unsure.insert(a);
            }
        }
        Places { of: stands, unsure }
    }

    /// The stretches that coincide with exactly one other, and `fit` with it. Border edges are
    /// taken whole first. What is alone then is split at the corners of others that are alone too,
    /// and stays split only where every stretch of it is then in a pair.
    fn pairs(
        &self,
        mut stretches: Vec<Stretch>,
        places: &Places,
        tolerance: f64,
        fit: &dyn Fn(&Stretch, &Stretch) -> bool,
    ) -> (Vec<Stretch>, Vec<Pair>) {
        let whole = meetings(&stretches, places);
        let mut pairs = Vec::new();
        let mut alone = Vec::new();
        for (index, stretch) in stretches.iter().enumerate() {
            match whole.get(&places.ends(stretch)) {
                Some(&(1, _)) => alone.push(*stretch),
                Some(&(2, [first, second]))
                    if first == index
                        && stretches
                            .get(second)
                            .is_some_and(|other| fit(stretch, other)) =>
                {
                    pairs.push([first, second]);
                }
                _ => {}
            }
        }
        // Where a lone edge lies along edges that met, if only for a part of its length, it is not
        // certain which of them belong together, so none of them joins.
        let mut taken: Vec<(usize, usize)> = whole
            .iter()
            .filter(|&(_, &(times, _))| times > 1)
            .map(|(&ends, _)| ends)
            .collect();
        taken.sort_unstable();
        let lone: Vec<(usize, usize)> = alone.iter().map(|lone| places.ends(lone)).collect();
        let (contested, along) = self.contested(&taken, &lone, tolerance);
        pairs.retain(|&[one, _]| {
            let ends = stretches.get(one).map(|stretch| places.ends(stretch));
            ends.is_some_and(|ends| !contested.contains(&ends))
        });
        // By wire, as its stretches have other ends.
        let blocked = alone.iter().zip(&lone);
        let blocked = blocked.filter(|&(_, ends)| along.contains(ends));
        let blocked: HashSet<usize> = blocked.map(|(lone, _)| lone.wire).collect();
        let split = self.split(&alone, places, tolerance);
        let met = meetings(&split, places);
        let mut partner: Vec<Option<usize>> = vec![None; split.len()];
        // By wire: its first stretch, and the one after its last.
        let mut spans: HashMap<usize, (usize, usize)> = HashMap::new();
        for (index, stretch) in split.iter().enumerate() {
            spans.entry(stretch.wire).or_insert((index, index)).1 = index + 1;
            let ends = places.ends(stretch);
            let taken = whole.get(&ends).is_some_and(|&(times, _)| times > 1);
            let Some(&(2, [first, second])) = met.get(&ends) else {
                continue;
            };
            let other = if first == index { second } else { first };
            let free = |stretch: &Stretch| !blocked.contains(&stretch.wire);
            // The same for both of them, so that neither names the other alone.
            let fits = split
                .get(other)
                .is_some_and(|other| free(stretch) && free(other) && fit(stretch, other));
            if let Some(slot) = partner.get_mut(index).filter(|_| fits && !taken) {
                *slot = Some(other);
            }
        }
        // A wire with a stretch that is alone stays whole, which can leave others alone in turn.
        let lonely = split.iter().zip(&partner);
        let lonely = lonely.filter(|(_, partner)| partner.is_none());
        let mut left: Vec<usize> = lonely.map(|(stretch, _)| stretch.wire).collect();
        let mut kept_whole = HashSet::new();
        while let Some(wire) = left.pop() {
            if !kept_whole.insert(wire) {
                continue;
            }
            let (from, to) = spans.get(&wire).copied().unwrap_or_default();
            for index in from..to {
                let Some(other) = partner.get_mut(index).and_then(Option::take) else {
                    continue;
                };
                if let Some(slot) = partner.get_mut(other) {
                    *slot = None;
                }
                left.extend(split.get(other).map(|other| other.wire));
            }
        }
        let start = stretches.len();
        for (index, other) in partner.into_iter().enumerate() {
            if let Some(other) = other.filter(|&other| index < other) {
                pairs.push([start + index, start + other]);
            }
        }
        stretches.extend(split);
        (stretches, pairs)
    }

    /// Those edges in `taken`, and those in `lone`, that lie along one in the other list for more than
    /// a corner. Edges are given by the places of their ends.
    fn contested(
        &self,
        taken: &[(usize, usize)],
        lone: &[(usize, usize)],
        tolerance: f64,
    ) -> (HashSet<(usize, usize)>, HashSet<(usize, usize)>) {
        let (mut contested, mut along) = (HashSet::new(), HashSet::new());
        if taken.is_empty() || lone.is_empty() {
            return (contested, along);
        }
        let count = taken.len().saturating_add(lone.len());
        let mut steps = count.saturating_mul(STEPS).saturating_add(MORE_STEPS);
        // Two edges that overlap have an end of one on the other.
        self.overlaps(lone, taken, tolerance, &mut steps, &mut |one, other| {
            along.insert(one);
            contested.insert(other);
        });
        self.overlaps(taken, lone, tolerance, &mut steps, &mut |one, other| {
            contested.insert(one);
            along.insert(other);
        });
        (contested, along)
    }

    /// Tells `found` of each edge in `long`, and each in `others` with an end on it, that lie along
    /// one another for more than a corner. Stops when there are no steps left.
    fn overlaps(
        &self,
        long: &[(usize, usize)],
        others: &[(usize, usize)],
        tolerance: f64,
        steps: &mut usize,
        found: &mut dyn FnMut((usize, usize), (usize, usize)),
    ) {
        let mut at: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for &(from, to) in others {
            at.entry(from).or_default().push((from, to));
            at.entry(to).or_default().push((from, to));
        }
        let size = self.cell_size(long, tolerance);
        let mut cells: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
        for &corner in at.keys() {
            let cell = cell(self.at(corner), size);
            cells.entry(cell).or_default().push(corner);
        }
        for &(from, to) in long {
            let Some(on) = self.between([from, to], &cells, size, tolerance, steps) else {
                continue;
            };
            for corner in on.into_iter().chain([from, to]) {
                for &other in at.get(&corner).into_iter().flatten() {
                    let Some(left) = steps.checked_sub(1) else {
                        return;
                    };
                    *steps = left;
                    if self.along((from, to), other, tolerance) {
                        found((from, to), other);
                    }
                }
            }
        }
    }

    /// Whether two edges, by the places of their ends, share more than one place.
    fn along(&self, one: (usize, usize), two: (usize, usize), tolerance: f64) -> bool {
        let on = |corner: usize, (from, to): (usize, usize)| {
            let base = self.at(from);
            let along = minus(self.at(to), base);
            let between = || on_line(self.at(corner), base, along, tolerance).is_some();
            corner == from || corner == to || between()
        };
        let first = [one.0, one.1].into_iter().filter(|&corner| on(corner, two));
        let second = [two.0, two.1].into_iter().filter(|&corner| on(corner, one));
        first.chain(second).collect::<BTreeSet<_>>().len() > 1
    }

    /// The size of cells that these edges together pass through only a few of for each.
    fn cell_size(&self, edges: &[(usize, usize)], tolerance: f64) -> f64 {
        let reach = |&(from, to): &(usize, usize)| length(minus(self.at(to), self.at(from)));
        let total: f64 = edges.iter().map(reach).sum();
        (total / (4.0 * edges.len() as f64)).max(8.0 * tolerance)
    }

    /// These stretches, each split at the places among their ends that lie on it, in order.
    fn split(&self, alone: &[Stretch], places: &Places, tolerance: f64) -> Vec<Stretch> {
        let ends = |stretch: &Stretch| [places.of(stretch.from), places.of(stretch.to)];
        let lone: Vec<(usize, usize)> = alone.iter().map(|lone| places.ends(lone)).collect();
        let size = self.cell_size(&lone, tolerance);
        let corners: BTreeSet<usize> = alone.iter().flat_map(ends).collect();
        let mut cells: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
        for corner in corners {
            if !places.unsure.contains(&corner) {
                let cell = cell(self.at(corner), size);
                cells.entry(cell).or_default().push(corner);
            }
        }
        let mut steps = alone.len().saturating_mul(STEPS).saturating_add(MORE_STEPS);
        let mut out = Vec::with_capacity(alone.len());
        for stretch in alone {
            let mut from = stretch.from;
            let on = self.between(ends(stretch), &cells, size, tolerance, &mut steps);
            for to in on.unwrap_or_default().into_iter().chain([stretch.to]) {
                out.push(Stretch {
                    from,
                    to,
                    ..*stretch
                });
                from = to;
            }
        }
        out
    }

    /// The corners in `cells` within `tolerance` of the line between two others, in order. `None`
    /// when there are no steps left to look for them.
    fn between(
        &self,
        [from, to]: [usize; 2],
        cells: &HashMap<[i64; 3], Vec<usize>>,
        size: f64,
        tolerance: f64,
        steps: &mut usize,
    ) -> Option<Vec<usize>> {
        let base = self.at(from);
        let along = minus(self.at(to), base);
        let square = dot(along, along);
        if square <= 0.0 {
            return None;
        }
        let stops = (square.sqrt() / size).ceil().max(1.0);
        let mut found: Vec<(f64, usize)> = Vec::new();
        for stop in 0..=stops as usize {
            // Every place on the line is at most half a cell from a stop.
            let at = plus(base, along, stop as f64 / stops);
            for cell in around(at, size / 2.0 + tolerance, size) {
                *steps = steps.checked_sub(1)?;
                for &corner in cells.get(&cell).into_iter().flatten() {
                    *steps = steps.checked_sub(1)?;
                    if corner == from || corner == to {
                        continue;
                    }
                    let on = on_line(self.at(corner), base, along, tolerance);
                    found.extend(on.map(|t| (t, corner)));
                }
            }
        }
        // One is found again from each stop near it.
        found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        found.dedup_by_key(|&mut (_, corner)| corner);
        Some(found.into_iter().map(|(_, corner)| corner).collect())
    }

    /// Makes one definition of all pieces that hang together through `pairs`.
    fn sheets(&self, stretches: &[Stretch], pairs: &[Pair], places: &Places) -> Vec<Sheet> {
        let mut together = Groups::new(self.pieces);
        let piece = |stretch: &Stretch| {
            let (face, _) = self.walk(stretch)?;
            self.faces.get(face).map(|face| face.piece)
        };
        // Corners become one only through the edges that do, and not where pieces merely touch.
        let mut corners = Groups::new(self.corners.len());
        // By wire: its stretches in order, each with the pair it is in, and whether it runs the
        // same way as the first of the pair.
        let mut chains: HashMap<usize, Vec<(usize, usize, bool)>> = HashMap::new();
        for (number, &[one, two]) in pairs.iter().enumerate() {
            let (Some(a), Some(b)) = (stretches.get(one), stretches.get(two)) else {
                continue;
            };
            if let (Some(a), Some(b)) = (piece(a), piece(b)) {
                together.join(a, b);
            }
            let alike = places.of(a.from) == places.of(b.from);
            let (from, to) = if alike {
                (b.from, b.to)
            } else {
                (b.to, b.from)
            };
            corners.join(a.from, from);
            corners.join(a.to, to);
            chains.entry(a.wire).or_default().push((one, number, true));
            chains.entry(b.wire).or_default().push((two, number, alike));
        }
        chains.values_mut().for_each(|chain| chain.sort_unstable());

        let mut sheets: BTreeMap<usize, Sheet> = BTreeMap::new();
        for index in 0..self.pieces {
            let sheet = sheets.entry(together.first(index));
            let sheet = sheet.or_insert_with(|| Sheet {
                pieces: Vec::new(),
                definition: Definition::default(),
                owners: Vec::new(),
            });
            sheet.pieces.push(index);
        }
        // A piece that only meets itself is left as it is.
        sheets.retain(|_, sheet| sheet.pieces.len() > 1);
        for face in &self.faces {
            let Some(sheet) = sheets.get_mut(&together.first(face.piece)) else {
                continue;
            };
            let definition = &mut sheet.definition;
            let mut loops = Vec::with_capacity(face.loops.len());
            for around in &face.loops {
                let mut walked = Vec::with_capacity(around.len());
                for &(wire, forward) in around {
                    let Some(own) = self.wires.get(wire) else {
                        continue;
                    };
                    let mut step = |(edge, ends, soft, arc): Side, forward: bool| {
                        let [v1_id, v2_id] = ends.map(|end| {
                            let corner = corners.first(end);
                            let id = corner as EntityId + 1;
                            let [x, y, z] = self.at(corner).map(|value| value / MM_PER_INCH);
                            let vertex = Vertex { id, x, y, z };
                            definition.vertices.entry(id).or_insert(vertex);
                            id
                        });
                        let curve_id = arc.and_then(|arc| {
                            let id = arc as EntityId + 1;
                            definition.arcs.insert(id, *self.arcs.get(arc)?);
                            Some(id)
                        });
                        let id = edge as EntityId + 1;
                        definition.edges.entry(id).or_insert_with(|| Edge {
                            id,
                            v1_id,
                            v2_id,
                            soft,
                            curve_id,
                            ..Edge::default()
                        });
                        walked.push(CoEdge {
                            edge_id: id,
                            orientation: if forward { 1 } else { -1 },
                        });
                    };
                    let Some(chain) = chains.get(&wire) else {
                        // Numbered after those of the pairs.
                        let side = (pairs.len() + wire, own.ends, own.soft, own.arc);
                        step(side, forward);
                        continue;
                    };
                    let mut joined = |&(_, number, alike): &(usize, usize, bool)| {
                        if let Some(side) = self.joined(number, stretches, pairs) {
                            step(side, forward == alike);
                        }
                    };
                    if forward {
                        chain.iter().for_each(&mut joined);
                    } else {
                        chain.iter().rev().for_each(&mut joined);
                    }
                }
                loops.push(walked);
            }
            let id = definition.faces.len() as EntityId;
            let made = openskp::Face {
                id,
                loops,
                material_id: face.face.material_id,
                back_material_id: face.face.back_material_id,
                hidden: face.face.hidden,
                layer: face.face.layer.clone(),
                layer_id: face.face.layer_id,
                ..openskp::Face::default()
            };
            definition.faces.insert(id, made);
            sheet.owners.push(face.piece);
        }
        sheets.into_values().collect()
    }

    /// The one edge that a pair becomes, in the direction of its first stretch. It is drawn when
    /// either is, and is on the arc that either is on.
    fn joined(&self, number: usize, stretches: &[Stretch], pairs: &[Pair]) -> Option<Side> {
        let &[one, two] = pairs.get(number)?;
        let (one, two) = (stretches.get(one)?, stretches.get(two)?);
        let (a, b) = (self.wires.get(one.wire)?, self.wires.get(two.wire)?);
        let ends = [one.from, one.to];
        Some((number, ends, a.soft && b.soft, a.arc.or(b.arc)))
    }
}

/// An edge to make: its number, its corners, whether it is soft, and the arc it is on.
type Side = (usize, [usize; 2], bool, Option<usize>);

/// By the two places at its ends, how many of these stretches are there, and the first two.
fn meetings(stretches: &[Stretch], places: &Places) -> HashMap<(usize, usize), (usize, Pair)> {
    let mut out: HashMap<(usize, usize), (usize, Pair)> = HashMap::new();
    for (index, stretch) in stretches.iter().enumerate() {
        let (times, first) = out.entry(places.ends(stretch)).or_insert((0, [index; 2]));
        if let Some(slot) = first.get_mut(*times) {
            *slot = index;
        }
        *times += 1;
    }
    out
}

/// Which faces hang together, and which of them are turned over against one another.
struct Sides {
    /// By face: another one of its group, and whether the two are turned over, or itself.
    up: Vec<(usize, bool)>,
    size: Vec<usize>,
}

impl Sides {
    fn new(count: usize) -> Sides {
        Sides {
            up: (0..count).map(|index| (index, false)).collect(),
            size: vec![1; count],
        }
    }

    /// The face that stands for the group, and whether this one is turned over against it. The
    /// smaller group always goes under the larger one, so the way there is short.
    fn find(&self, mut index: usize) -> (usize, bool) {
        let mut turned = false;
        while let Some(&(up, over)) = self.up.get(index) {
            if up == index {
                break;
            }
            turned ^= over;
            index = up;
        }
        (index, turned)
    }

    /// Notes that two faces are turned over against one another, or are not. False when that goes
    /// against what is known.
    fn join(&mut self, a: usize, b: usize, turned: bool) -> bool {
        let ((a, one), (b, two)) = (self.find(a), self.find(b));
        let over = one ^ two ^ turned;
        if a == b {
            return !over;
        }
        let size = |index: usize| self.size.get(index).copied().unwrap_or(0);
        let both = size(a) + size(b);
        let (small, large) = if size(a) < size(b) { (a, b) } else { (b, a) };
        if let Some(slot) = self.up.get_mut(small) {
            *slot = (large, over);
        }
        if let Some(slot) = self.size.get_mut(large) {
            *slot = both;
        }
        true
    }
}

fn cell(at: Point, size: f64) -> [i64; 3] {
    at.map(|value| (value / size).floor() as i64)
}

/// The cells of this size that a cube around `at` is in, which goes `reach` each way.
fn around(at: Point, reach: f64, size: f64) -> impl Iterator<Item = [i64; 3]> {
    let [a, b, c] = cell(at.map(|value| value - reach), size);
    let [x, y, z] = cell(at.map(|value| value + reach), size);
    (a..=x).flat_map(move |i| (b..=y).flat_map(move |j| (c..=z).map(move |k| [i, j, k])))
}

fn plus([a, b, c]: Point, [x, y, z]: Point, times: f64) -> Point {
    [a + x * times, b + y * times, c + z * times]
}

/// How far along the line from `base` a point is, as a part of its length, when that is between the
/// ends and the point is within `tolerance` of the line.
fn on_line(point: Point, base: Point, along: Point, tolerance: f64) -> Option<f64> {
    let t = dot(minus(point, base), along) / dot(along, along);
    let off = length(minus(point, plus(base, along, t)));
    (t > 0.0 && t < 1.0 && off <= tolerance).then_some(t)
}

fn apply(transform: &[f64; 16], point: Point) -> Point {
    let &[.., x, y, z, _] = transform;
    let [a, b, c] = turned(transform, point);
    [a + x, b + y, c + z]
}

/// A direction under a placement, which does not move it.
fn turned(transform: &[f64; 16], [x, y, z]: Point) -> Point {
    let &[a, b, c, _, d, e, f, _, g, h, i, ..] = transform;
    [
        a * x + d * y + g * z,
        b * x + e * y + h * z,
        c * x + f * y + i * z,
    ]
}

fn mirrors(transform: &[f64; 16]) -> bool {
    let &[a, b, c, _, d, e, f, _, g, h, i, ..] = transform;
    dot(cross([a, b, c], [d, e, f]), [g, h, i]) < 0.0
}

/// An arc under a placement, in inches. One that is no longer round is told by its axes.
fn moved(arc: &ArcCurve, transform: &[f64; 16]) -> ArcCurve {
    let center = apply(transform, arc.center.map(|value| value * MM_PER_INCH));
    let (x_axis, y_axis) = (turned(transform, arc.x_axis), turned(transform, arc.y_axis));
    let normal = cross(x_axis, y_axis);
    let size = length(normal);
    ArcCurve {
        center: center.map(|value| value / MM_PER_INCH),
        normal: normal.map(|value| value / size),
        x_axis,
        y_axis,
        ..*arc
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use openskp::{Instance, SkpModel};

    use super::*;
    use crate::map::area_vector;
    use crate::map::tests::{box_faces, corners, shape};
    use crate::{Limits, OpenReason, Options};

    /// The most that corners may be apart, in inches.
    const NEAR: f64 = loops::SHORT / 2.0 / MM_PER_INCH;

    fn read(model: &SkpModel, sew: bool) -> Document {
        let options = Options {
            sew,
            ..Options::default()
        };
        crate::map::document(model, &Limits::default(), &options).unwrap()
    }

    /// One face as a piece of its own.
    fn sheet(points: &[Point]) -> Definition {
        shape(points, &[vec![(0..points.len()).collect()]])
    }

    /// The six sides of a box, each a piece, turned outward.
    fn sides(from: Point, to: Point) -> Vec<Definition> {
        let points = corners(from, to);
        let side = |face: &Vec<Vec<usize>>| {
            let points: Vec<Point> = face[0].iter().map(|&i| points[i]).collect();
            sheet(&points)
        };
        box_faces(0).iter().map(side).collect()
    }

    fn unit() -> Vec<Definition> {
        sides([0.0; 3], [1.0; 3])
    }

    /// Turns the faces of a piece over.
    fn over(piece: &mut Definition) {
        for around in piece.faces.values_mut().flat_map(|face| &mut face.loops) {
            around.reverse();
            around.iter_mut().for_each(|used| used.orientation *= -1);
        }
    }

    fn change(piece: &mut Definition, to: impl Fn(Point) -> Point) {
        for vertex in piece.vertices.values_mut() {
            [vertex.x, vertex.y, vertex.z] = to([vertex.x, vertex.y, vertex.z]);
        }
    }

    fn place(id: EntityId) -> Instance {
        Instance {
            ref_idx: Some(id),
            ..Instance::default()
        }
    }

    /// Defines these pieces and places each once in `holder`, or at the root.
    fn add(model: &mut SkpModel, holder: Option<EntityId>, pieces: Vec<Definition>) {
        for mut piece in pieces {
            let id = 100 + model.definitions.len() as EntityId;
            piece.id = id;
            piece.name = format!("Piece {id}");
            model.definitions.insert(id, piece);
            let holder = match holder {
                Some(holder) => model.definitions.get_mut(&holder).unwrap(),
                None => model.root_mut(),
            };
            holder.instances.push(place(id));
        }
    }

    fn model(pieces: Vec<Definition>) -> SkpModel {
        let mut model = SkpModel::default();
        add(&mut model, None, pieces);
        model
    }

    fn sewn(pieces: Vec<Definition>) -> Document {
        read(&model(pieces), true)
    }

    fn bodies(doc: &Document) -> Vec<&Body> {
        doc.parts.iter().flat_map(|part| &part.bodies).collect()
    }

    /// Cubic inches, above nothing when the faces look outward.
    fn volume(body: &Body) -> f64 {
        let loops = body
            .all_faces()
            .flat_map(|face| std::iter::once(&face.outer).chain(&face.holes));
        let sum: f64 = loops.map(|p| dot(area_vector(p), p[0]) / 3.0).sum();
        sum / MM_PER_INCH.powi(3)
    }

    /// Checks that all of a document is one closed box of one cubic inch.
    fn one_box(doc: &Document, pieces: usize) {
        let made = Sewn {
            pieces,
            bodies: 1,
            ..Sewn::default()
        };
        assert_eq!(doc.sewn, made);
        assert_eq!((doc.parts.len(), doc.instances.len()), (1, 1));
        let [body] = bodies(doc)[..] else {
            panic!("{doc:?}")
        };
        assert!(body.closed && body.open.is_none(), "{:?}", body.open);
        assert_eq!(body.faces.len(), 6);
        assert!((volume(body) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn six_sides_become_a_closed_box() {
        let model = model(unit());
        let plain = read(&model, false);
        assert_eq!((plain.parts.len(), plain.instances.len()), (6, 6));
        assert!(bodies(&plain).iter().all(|body| !body.closed));
        assert_eq!(plain.sewn, Sewn::default());
        let doc = read(&model, true);
        one_box(&doc, 6);
        assert_eq!(doc.instances[0].transform, IDENTITY);
        assert_eq!(doc.parts[0].guid, None);
    }

    #[test]
    fn a_piece_that_a_scene_hides_stays_a_placement() {
        let mut model = model(unit());
        // The last one, so that its place in the list changes when the others are joined.
        model.root_mut().instances[5].id = Some(900);
        model.pages = vec![openskp::Page {
            hidden_entity_ids: vec![900],
            capture_flags: Some(openskp::PAGE_USE_HIDDEN_OBJECTS),
            ..Default::default()
        }];
        let doc = read(&model, true);
        let made = Sewn {
            pieces: 5,
            bodies: 1,
            ..Sewn::default()
        };
        assert_eq!((doc.sewn, doc.instances.len()), (made, 2));
        assert_eq!(doc.scenes[0].hidden_instances, Some(vec![1]));
        assert_eq!(doc.parts[doc.instances[1].part].name, "Piece 105");
    }

    #[test]
    fn a_piece_with_a_wire_is_joined_only_when_wires_are_not_asked_for() {
        let mut pieces = unit();
        let edges = &mut pieces[5].edges;
        let mut line = edges[&1].clone();
        // From one corner to the one across, which no face uses.
        (line.id, line.v1_id, line.v2_id) = (90, 1, 3);
        edges.insert(90, line);
        let model = model(pieces);
        one_box(&read(&model, true), 6);
        let options = Options {
            sew: true,
            wires: true,
            ..Options::default()
        };
        let doc = crate::map::document(&model, &Limits::default(), &options).unwrap();
        assert_eq!(doc.sewn.pieces, 5);
        let wires: usize = doc.parts.iter().map(|part| part.wires.len()).sum();
        assert_eq!((wires, doc.left_out.edges), (1, 0));
    }

    #[test]
    fn five_sides_stay_open_and_say_so() {
        let mut pieces = unit();
        pieces.pop();
        let doc = sewn(pieces);
        assert_eq!(
            doc.sewn,
            Sewn {
                pieces: 5,
                bodies: 1,
                ..Sewn::default()
            }
        );
        let open = bodies(&doc)[0].open.unwrap();
        assert_eq!((open.reason, open.one_face), (OpenReason::OneFace, 4));
        assert_eq!(bodies(&doc)[0].faces.len(), 5);
    }

    #[test]
    fn sides_that_look_the_wrong_way_are_turned_over() {
        for turned in 0..64 {
            let mut pieces = unit();
            for (index, piece) in pieces.iter_mut().enumerate() {
                if (turned >> index) & 1 == 1 {
                    over(piece);
                }
            }
            one_box(&sewn(pieces), 6);
        }
    }

    /// The box with its bottom cut in two at `middle`, which gives two other sides a corner there.
    fn cut(middle: [f64; 2]) -> Vec<Definition> {
        let mut pieces = unit();
        let [low, high] = middle;
        let (a, b) = ([low, 0.0, 0.0], [high, 1.0, 0.0]);
        pieces[0] = sheet(&[[0.0; 3], [0.0, 1.0, 0.0], b, a]);
        pieces.push(sheet(&[a, b, [1.0, 1.0, 0.0], [1.0, 0.0, 0.0]]));
        pieces
    }

    #[test]
    fn a_long_edge_joins_the_short_ones_it_faces() {
        // The two halves of the bottom lie in one plane, so they come as one face again.
        one_box(&sewn(cut([0.5, 0.25])), 7);
    }

    #[test]
    fn a_long_edge_stays_whole_when_a_short_one_is_missing() {
        let mut pieces = cut([0.5, 0.5]);
        pieces.remove(0);
        let doc = sewn(pieces);
        let [body] = bodies(&doc)[..] else {
            panic!("{doc:?}")
        };
        assert!(!body.closed);
        // The half joins along its one whole edge. The sides that face it get no new corner.
        assert_eq!(doc.sewn.pieces, 6);
        assert!(body.faces.iter().all(|face| face.outer.len() == 4));
    }

    #[test]
    fn a_corner_off_the_line_splits_nothing() {
        let mut pieces = cut([0.5, 0.5]);
        for index in [0, 6] {
            change(&mut pieces[index], |[x, y, z]| {
                let off = if x == 0.5 && y == 0.0 {
                    NEAR * 10.0
                } else {
                    0.0
                };
                [x, y - off, z]
            });
        }
        let doc = sewn(pieces);
        assert!(bodies(&doc).iter().all(|body| !body.closed));
    }

    #[test]
    fn two_boxes_that_touch_along_an_edge_stay_two() {
        let mut pieces = unit();
        pieces.extend(sides([1.0, 1.0, 0.0], [2.0, 2.0, 1.0]));
        let doc = sewn(pieces);
        assert_eq!(
            doc.sewn,
            Sewn {
                pieces: 12,
                bodies: 2,
                ..Sewn::default()
            }
        );
        assert_eq!(doc.parts.len(), 2);
        // Four faces meet at that edge, so nothing joins there.
        for body in bodies(&doc) {
            let open = body.open.unwrap();
            assert_eq!((open.reason, open.one_face), (OpenReason::OneFace, 2));
        }
    }

    #[test]
    fn three_sheets_on_one_edge_join_nothing() {
        let (a, b) = ([0.0; 3], [0.0, 0.0, 1.0]);
        let ends: [[f64; 2]; 3] = [[1.0, 0.0], [0.0, 1.0], [-1.0, -1.0]];
        let pieces = ends.map(|[x, y]| sheet(&[a, b, [x, y, 1.0], [x, y, 0.0]]));
        let model = model(pieces.to_vec());
        assert_eq!(read(&model, true), read(&model, false));
    }

    /// Two sheets that meet on an edge one inch high.
    fn hinge() -> Vec<Definition> {
        let (a, b) = ([0.0; 3], [0.0, 0.0, 1.0]);
        vec![
            sheet(&[a, b, [1.0, 0.0, 1.0], [1.0, 0.0, 0.0]]),
            sheet(&[a, b, [0.0, 1.0, 1.0], [0.0, 1.0, 0.0]]),
        ]
    }

    /// A sheet with an edge between these heights over the same line.
    fn flag(low: f64, high: f64, [x, y]: [f64; 2]) -> Definition {
        sheet(&[[0.0, 0.0, low], [0.0, 0.0, high], [x, y, high], [x, y, low]])
    }

    #[test]
    fn a_third_edge_of_another_length_keeps_two_from_joining() {
        // Longer at one end or at both, shorter at one or at both, and partly beside them.
        let spans = [
            (0.0, 2.0),
            (-1.0, 2.0),
            (0.0, 0.5),
            (0.25, 0.75),
            (0.5, 1.5),
            (-0.5, 0.5),
        ];
        for (low, high) in spans {
            let mut pieces = hinge();
            pieces.push(flag(low, high, [-1.0, -1.0]));
            let model = model(pieces);
            assert_eq!(read(&model, true), read(&model, false), "{low} to {high}");
        }
        // On the same line, but only touching.
        for (low, high) in [(1.0, 2.0), (-1.0, 0.0), (1.5, 2.0)] {
            let mut pieces = hinge();
            pieces.push(flag(low, high, [-1.0, -1.0]));
            assert_eq!(sewn(pieces).sewn.pieces, 2, "{low} to {high}");
        }
    }

    #[test]
    fn a_split_edge_under_two_that_met_joins_nothing() {
        let model = model(vec![
            flag(0.0, 2.0, [1.0, 0.0]),
            flag(0.0, 2.0, [0.0, 1.0]),
            flag(0.25, 1.5, [-1.0, 0.0]),
            flag(0.25, 1.0, [0.0, -1.0]),
            flag(1.0, 1.5, [0.0, -1.0]),
        ]);
        let doc = read(&model, true);
        // The last two share a side that is not on that line, and meet nothing else.
        assert_eq!(doc.sewn.pieces, 2);
        assert_eq!(doc.parts[3].bodies[0].faces.len(), 1);
        assert_eq!(doc.parts.len(), 4);
    }

    #[test]
    fn boxes_that_touch_along_a_part_of_an_edge_both_close() {
        // Each edge there has its own two faces, told apart by its length.
        let mut pieces = unit();
        pieces.extend(sides([1.0, 1.0, 0.25], [2.0, 2.0, 0.75]));
        let doc = sewn(pieces);
        assert_eq!((doc.sewn.pieces, doc.sewn.bodies), (12, 2));
        assert!(bodies(&doc).iter().all(|body| body.closed));
    }

    /// A box with a smaller one in it, in pieces. The faces of the smaller one look inward, or out
    /// of it as those of a solid do.
    fn boxes(inward: bool) -> Vec<Definition> {
        let mut pieces = sides([0.0; 3], [3.0; 3]);
        let mut inner = sides([1.0; 3], [2.0; 3]);
        if inward {
            inner.iter_mut().for_each(over);
        }
        pieces.extend(inner);
        pieces
    }

    #[test]
    fn a_hollow_in_pieces_stays_a_hollow() {
        for reversed in [false, true] {
            let mut pieces = boxes(true);
            if reversed {
                pieces.reverse();
            }
            let doc = sewn(pieces);
            assert_eq!((doc.sewn.pieces, doc.sewn.bodies), (12, 1));
            assert_eq!((doc.parts.len(), doc.instances.len()), (1, 1));
            let body = bodies(&doc)[0];
            assert!(body.closed);
            assert_eq!((body.faces.len(), body.cavities.len()), (6, 1));
            assert_eq!(body.cavities[0].faces.len(), 6);
            assert!((volume(body) - 26.0).abs() < 1e-4);
        }
    }

    #[test]
    fn a_box_in_a_box_is_a_hollow_only_when_that_is_certain() {
        let mut one_over = boxes(true);
        over(&mut one_over[7]);
        let mut outside_over = boxes(true);
        over(&mut outside_over[0]);
        let mut beside = boxes(true);
        for piece in &mut beside[6..] {
            change(piece, |[x, y, z]| [x + 5.0, y, z]);
        }
        for pieces in [boxes(false), one_over, outside_over, beside] {
            let doc = sewn(pieces);
            assert_eq!((doc.sewn.pieces, doc.sewn.bodies), (12, 2));
            assert_eq!((doc.parts.len(), doc.instances.len()), (2, 2));
            for body in bodies(&doc) {
                assert!(body.closed && body.cavities.is_empty());
                assert!(volume(body) > 0.0);
            }
        }
    }

    #[test]
    fn what_the_pieces_had_and_lose_is_counted() {
        let mut model = model(unit());
        let set = || {
            let value = openskp::ParsedAttribute::Integer(3);
            let values = BTreeMap::from([("Size".to_owned(), value)]);
            BTreeMap::from([("Shop".to_owned(), values)])
        };
        for index in [1, 4] {
            model.root_mut().instances[index].name = "Side".into();
        }
        model.root_mut().instances[2].attribute_dictionaries = set();
        for id in [100, 102, 105] {
            let piece = model.definitions.get_mut(&id).unwrap();
            piece.description = "One of six".into();
            piece.parsed_dictionaries = set();
        }
        for attributes in [false, true] {
            let options = Options {
                sew: true,
                attributes,
                ..Options::default()
            };
            let doc = crate::map::document(&model, &Limits::default(), &options).unwrap();
            let made = Sewn {
                pieces: 6,
                bodies: 1,
                lost_names: 2,
                lost_descriptions: 3,
                lost_attributes: if attributes { 4 } else { 0 },
            };
            assert_eq!(doc.sewn, made);
            assert_eq!(doc.parts[0].description, None);
            assert!(doc.instances[0].attributes.is_empty());
        }
    }

    #[test]
    fn corners_join_up_to_the_tolerance_wherever_they_are() {
        for step in 0..40 {
            // Past the borders of the cells that corners are looked for in.
            let shift = f64::from(step) * NEAR * 0.13;
            let moved = |far: f64| {
                let mut pieces = unit();
                for piece in &mut pieces {
                    change(piece, |p| p.map(|value| value + shift));
                }
                change(&mut pieces[1], |[x, y, z]| [x, y, z + far]);
                sewn(pieces)
            };
            one_box(&moved(NEAR * 0.9), 6);
            one_box(&moved(NEAR * -0.9), 6);
            for far in [10.0, -10.0] {
                let doc = moved(NEAR * far);
                assert_eq!(doc.sewn.pieces, 5);
                assert_eq!(bodies(&doc).len(), 2);
                assert!(bodies(&doc).iter().all(|body| !body.closed));
            }
        }
    }

    #[test]
    fn a_matched_corner_takes_a_position_that_exists() {
        let mut pieces = unit();
        change(&mut pieces[1], |[x, y, z]| [x, y, z + NEAR * 0.9]);
        let doc = sewn(pieces);
        let (low, high) = (MM_PER_INCH, (1.0 + NEAR * 0.9) * MM_PER_INCH);
        for face in &bodies(&doc)[0].faces {
            for &[.., z] in &face.outer {
                let near = |at: f64| (z - at).abs() < 1e-9;
                assert!(near(0.0) || near(low) || near(high), "{z}");
            }
        }
    }

    #[test]
    fn pieces_under_different_parents_stay_apart() {
        let mut model = SkpModel::default();
        for (id, name) in [(1, "Left"), (2, "Right")] {
            let holder = Definition {
                id,
                name: name.into(),
                ..Definition::default()
            };
            model.definitions.insert(id, holder);
            model.root_mut().instances.push(place(id));
        }
        // Three sides around a corner each, which hang together.
        let mut pieces = unit().into_iter();
        let [a, b, c, d, e, f] = std::array::from_fn(|_| pieces.next().unwrap());
        add(&mut model, Some(1), vec![a, c, e]);
        add(&mut model, Some(2), vec![b, d, f]);
        let doc = read(&model, true);
        assert_eq!(
            doc.sewn,
            Sewn {
                pieces: 6,
                bodies: 2,
                ..Sewn::default()
            }
        );
        assert!(bodies(&doc).iter().all(|body| !body.closed));
        // Each is in its parent, under its name, and every index is right.
        assert_eq!((doc.parts.len(), doc.instances.len()), (4, 4));
        for joined in doc.instances.iter().filter(|i| i.parent.is_some()) {
            let holder = &doc.instances[joined.parent.unwrap()];
            assert_eq!(doc.parts[joined.part].name, doc.parts[holder.part].name);
            assert_eq!(doc.parts[joined.part].bodies.len(), 1);
            assert!(doc.parts[holder.part].bodies.is_empty());
        }
    }

    #[test]
    fn pieces_with_another_tag_or_hidden_stay_apart() {
        for hidden in [false, true] {
            let mut model = model(unit());
            for name in ["Layer0", "Legs"] {
                model.layers.push(openskp::Layer {
                    name: name.into(),
                    ..Default::default()
                });
            }
            for index in [0, 2, 4] {
                let placed = &mut model.root_mut().instances[index];
                placed.hidden = hidden;
                if !hidden {
                    placed.layer = "Legs".into();
                }
            }
            let doc = read(&model, true);
            assert_eq!((doc.sewn.pieces, doc.sewn.bodies), (6, 2));
            assert_eq!(doc.instances.len(), 2);
            let look = |index: usize| {
                let placed = &doc.instances[index];
                (placed.layer.as_deref(), placed.hidden)
            };
            let tag = (!hidden).then_some("Legs");
            assert_eq!((look(0), look(1)), ((tag, hidden), (None, false)));
        }
    }

    #[test]
    fn pieces_with_hidden_faces_stay_apart() {
        let mut pieces = unit();
        for index in [0, 2, 4] {
            let faces = pieces[index].faces.values_mut();
            faces.for_each(|face| face.hidden = true);
        }
        let doc = sewn(pieces);
        let hidden: Vec<_> = bodies(&doc).iter().map(|body| body.hidden).collect();
        assert_eq!(hidden, [true, false]);
        assert_eq!(doc.shown_hidden_faces, 0);
    }

    #[test]
    fn a_piece_placed_twice_stays_a_component() {
        let mut model = model(unit());
        let mut again = model.root().instances[0].clone();
        again.matrix = vec![1., 0., 0., 0., 1., 0., 0., 0., 1., 9., 0., 0., 1.];
        model.root_mut().instances.push(again);
        let doc = read(&model, true);
        assert_eq!(doc.sewn.pieces, 5);
        assert_eq!((doc.parts.len(), doc.instances.len()), (2, 3));
        let shared = doc.instances[0].part;
        assert_eq!(doc.instances[2].part, shared);
        assert_eq!(doc.parts[shared].name, "Piece 100");
        assert_ne!(doc.instances[1].part, shared);
    }

    #[test]
    fn a_whole_component_with_pieces_in_it_is_joined_only_when_placed_once() {
        for copies in [1, 2] {
            let mut model = SkpModel::default();
            let holder = Definition {
                id: 1,
                name: "Holder".into(),
                ..Definition::default()
            };
            model.definitions.insert(1, holder);
            add(&mut model, Some(1), unit());
            model.root_mut().instances = vec![place(1); copies];
            let doc = read(&model, true);
            if copies == 1 {
                assert_eq!(doc.sewn.pieces, 6);
                assert_eq!(doc.instances[1].parent, Some(0));
                assert!(bodies(&doc)[0].closed);
            } else {
                assert_eq!(doc, read(&model, false));
            }
        }
    }

    #[test]
    fn mirrored_turned_and_scaled_pieces_join() {
        for mirrored in 0..64 {
            let mut model = model(unit());
            for index in 0..6 {
                if (mirrored >> index) & 1 == 0 {
                    continue;
                }
                // Drawn a thousand times as large, with y for x and mirrored, and placed back.
                let piece = model.definitions.get_mut(&(100 + index)).unwrap();
                change(piece, |[x, y, z]| [y * 1000.0, x * 1000.0, z * 1000.0]);
                over(piece);
                let placed = &mut model.root_mut().instances[index as usize];
                placed.matrix = vec![0., 0.001, 0., 0.001, 0., 0., 0., 0., 0.001, 0., 0., 0., 1.];
            }
            one_box(&read(&model, true), 6);
        }
    }

    #[test]
    fn a_closed_body_and_a_piece_with_something_in_it_are_left_alone() {
        // The box is closed, and one of the sides around it holds another component.
        let mut pieces = sides([0.0; 3], [3.0; 3]);
        pieces.insert(0, shape(&corners([1.0; 3], [2.0; 3]), &box_faces(0)));
        let mut model = model(pieces);
        model.definitions.get_mut(&101).unwrap().instances = vec![place(100)];
        model.root_mut().instances.remove(0);
        let doc = read(&model, true);
        assert_eq!(doc.sewn.pieces, 5);
        let closed: Vec<_> = bodies(&doc).iter().map(|body| body.closed).collect();
        assert_eq!(closed, [false, true, false]);
        // The closed box is still in the side that holds it.
        let inner = doc.instances.iter().position(|i| i.parent.is_some());
        let inner = &doc.instances[inner.unwrap()];
        assert!(doc.parts[inner.part].bodies[0].closed);
        assert_eq!(doc.instances[inner.parent.unwrap()].part, 0);
    }

    #[test]
    fn a_band_with_one_side_joins_nothing() {
        // Three squares around a triangle, the last one twisted, so that they have one side.
        let at = |corner: usize, z: f64| {
            let [x, y] = [[0.0, 0.0], [4.0, 0.0], [0.0, 4.0]][corner];
            [x, y, z]
        };
        let mut pieces: Vec<_> = [(0, 1), (1, 2)]
            .map(|(a, b)| sheet(&[at(a, 0.0), at(b, 0.0), at(b, 1.0), at(a, 1.0)]))
            .to_vec();
        let (low, high) = (at(2, 0.0), at(2, 1.0));
        pieces.push(shape(
            &[low, high, at(0, 1.0), at(0, 0.0)],
            &[vec![vec![0, 1, 3]], vec![vec![0, 3, 2]]],
        ));
        let model = model(pieces);
        let plain = read(&model, false);
        assert_eq!(read(&model, true), plain);
    }

    #[test]
    fn pieces_far_out_are_left_alone() {
        let mut pieces = unit();
        for piece in &mut pieces {
            change(piece, |[x, y, z]| [x + 1e9, y, z]);
        }
        let model = model(pieces);
        assert_eq!(read(&model, true), read(&model, false));
    }

    #[test]
    fn one_piece_far_out_does_not_keep_the_others_apart() {
        for far in 0..6 {
            let mut pieces = unit();
            change(&mut pieces[far], |[x, y, z]| [x + 1e9, y, z]);
            let doc = sewn(pieces);
            assert_eq!((doc.sewn.pieces, doc.sewn.bodies), (5, 1));
            assert_eq!(doc.instances.len(), 2);
            let faces: usize = bodies(&doc).iter().map(|body| body.faces.len()).sum();
            assert_eq!(faces, 6);
        }
    }

    #[test]
    fn many_long_edges_over_many_corners_end_soon() {
        // Every sheet has an edge on one line, each reaching over the corners of the others.
        let count = 600;
        let pieces = (0..count).map(|index| {
            let (from, to) = (f64::from(index), f64::from(2 * count - index));
            let (sin, cos) = f64::from(index).sin_cos();
            sheet(&[[from, 0.0, 0.0], [to, 0.0, 0.0], [to, sin, cos]])
        });
        let doc = sewn(pieces.collect());
        assert_eq!(doc.sewn, Sewn::default());
    }
}
