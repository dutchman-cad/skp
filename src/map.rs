//! Maps the parsed file into a [`Document`]: inches to millimeters, loops to points, component
//! definitions to parts, and placements to instances.

use std::borrow::Borrow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use openskp::{CoEdge, Definition, EntityId, SkpModel};

use crate::attributes;
use crate::by_id::Outlines;
use crate::cells::{self, Split};
use crate::cylinders;
use crate::dimensions;
use crate::flat;
use crate::guides;
use crate::header;
use crate::info;
use crate::loops;
use crate::materials;
use crate::merge::{coplanar, find_joins, points};
use crate::notes;
use crate::partly;
use crate::scenes::{self, Hidden};
use crate::sew;
use crate::slabs;
use crate::tags::{Budget, Tags};
use crate::turned;
use crate::wires;
use crate::{
    Body, Cavity, Document, Error, Face, Instance, Limits, Open, OpenReason, Options, Part, Point,
};

/// SketchUp stores every length in inches, whatever unit the model displays.
pub(crate) const MM_PER_INCH: f64 = 25.4;

/// The volume of a shell, beside its area times its size, below which it is flat.
pub(crate) const FLAT: f64 = 1e-9;

/// Bounds the search for the body around each cavity. Real files stay far below it.
const MOST_CAVITY_WORK: usize = 200_000_000;

pub(crate) const IDENTITY: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

pub(crate) fn document(
    model: &SkpModel,
    limits: &Limits,
    options: &Options,
) -> Result<Document, Error> {
    if model.unread_root_entities > 0 {
        return Err(Error::Incomplete {
            unread: model.unread_root_entities,
        });
    }
    let unplaced = unplaced_groups(model);
    if unplaced > 0 {
        return Err(Error::Incomplete { unread: unplaced });
    }
    let mut doc = Document {
        unit: info::unit(model.units.as_deref()),
        version: info::version(&model.version),
        view: model.camera.as_ref().and_then(scenes::view),
        ..Document::default()
    };
    let tags = Tags::new(model);
    let look = Look::new(model, &tags);
    let mut budget = Budget::new(limits);
    budget.cylinder_work = options.cylinders.then_some(0);
    budget.turned_work = options.cylinders.then_some(0);
    budget.cell_work = options.cells.then_some(0);
    budget.slab_work = options.slabs.then(slabs::Work::new);
    budget.wires = options.wires;
    budget.attributes = options.attributes;
    doc.name = budget.stated(&model.name)?;
    doc.description = budget.stated(&model.description)?;
    doc.attributes = attributes::read(
        &model.attribute_dictionaries,
        &model.typed_attribute_dictionaries,
        &mut budget,
    )?;
    doc.materials = materials::read(model, &mut budget)?;
    let held = holds_any(model.root(), look.older);
    if held || budget.wires {
        let root = part(model.root(), "Model", &look, &mut budget, 1.0)?;
        if held || !root.wires.is_empty() {
            doc.root = Some(0);
            doc.parts.push(root);
        }
    }
    let mut hidden = Hidden::new(model);
    let (mut short, found) = place(&look, limits, &mut budget, &mut hidden, &mut doc)?;
    let (scenes, scenes_past) = scenes::read(model, &hidden, &mut budget)?;
    doc.scenes = scenes;
    scenes::sections(model, &found, look.older, &mut doc);
    if options.sew {
        sew::sew(&look, &found, &mut short, &mut budget, &mut doc)?;
    }
    doc.unnamed_tags = budget.unnamed_tags;
    doc.unnamed_placement_tags = budget.unnamed_placement_tags;
    doc.unnamed_wires = budget.unnamed_wires;
    doc.unnamed_drawn_tags = budget.unnamed_drawn_tags;
    (doc.shown_hidden_faces, doc.untagged_faces) =
        (budget.shown_hidden_faces, budget.untagged_faces);
    (doc.thin_faces, doc.bent_faces) = (budget.thin_faces, budget.bent_faces);
    doc.unchecked_slabs = budget.slab_work.as_ref().map_or(0, slabs::Work::unchecked);
    doc.cells = budget.cells;
    doc.left_out = crate::left_out::count(model);
    // Both look at the root and at each placed definition once.
    doc.left_out.edges = doc.left_out.edges.saturating_sub(budget.wire_edges);
    doc.left_out.scenes = scenes_past;
    let left = &budget.compare_left;
    (doc.invalid_faces, doc.unchecked_faces) =
        loops::count(&doc.parts, &short, &budget.sound, left);
    Ok(doc)
}

/// How many groups nothing places. A group's definition is there only for its placement, so the
/// placement of such a group was lost on the way here. An old file whose count of top-level
/// objects is too low reads like that.
fn unplaced_groups(model: &SkpModel) -> usize {
    let definitions = std::iter::once(model.root()).chain(model.definitions.values());
    let placed: HashSet<EntityId> = definitions
        .flat_map(|definition| &definition.instances)
        .filter_map(|placement| placement.ref_idx)
        .collect();
    model
        .definitions
        .values()
        .filter(|group| group.is_group && !group.is_image && !placed.contains(&group.id))
        .count()
}

/// Whether a part made of the definition would have anything in it.
fn holds_any(definition: &Definition, older: bool) -> bool {
    let (mut texts, mut dimensions) = (definition.texts.iter(), definition.dimensions.iter());
    !definition.faces.is_empty()
        || texts.any(|text| notes::place(text).is_some())
        || dimensions.any(|dimension| dimensions::place(dimension, older).is_some())
        || guides::returned(definition) > 0
}

/// One placement still to visit.
struct Pending<'a> {
    placement: &'a openskp::Instance,
    parent: Option<usize>,
    depth: usize,
}

/// Walks the placements from the model root, parents before children and in file order, adding a
/// part for each definition that is placed, in the order they are first placed. Returns the limit
/// for short edges of each part, and the definitions of the parts added here. `hidden` is told which
/// instances the placements became.
fn place<'a>(
    look: &Look<'a>,
    limits: &Limits,
    budget: &mut Budget,
    hidden: &mut Hidden<'a>,
    doc: &mut Document,
) -> Result<(Vec<f64>, Vec<&'a Definition>), Error> {
    let Look { model, tags, .. } = *look;
    // Made after the walk, when the scales they are placed at are known.
    let first = doc.parts.len();
    let mut found = Vec::new();
    let mut parts: HashMap<EntityId, usize> = HashMap::new();
    let mut stack = Vec::new();
    let mut visited = 0;
    push_children(
        model,
        model.root(),
        None,
        1,
        limits,
        &mut visited,
        &mut stack,
    )?;
    while let Some(next) = stack.pop() {
        if next.depth > limits.max_depth {
            return Err(Error::TooComplex {
                what: "levels of nested components",
                limit: limits.max_depth as u64,
            });
        }
        let id = next.placement.ref_idx;
        let definition = id
            .and_then(|id| model.definitions.get(&id))
            .ok_or_else(|| unreadable("a component placement names a missing definition"))?;
        let index = match parts.get(&definition.id) {
            Some(&index) => index,
            None => {
                let index = first + found.len();
                found.push(definition);
                parts.insert(definition.id, index);
                index
            }
        };
        if contains_itself(doc, index, next.parent) {
            return Err(unreadable("a component contains itself"));
        }
        let tag = tags.named(&next.placement.layer);
        if tag.is_none() && !next.placement.layer.is_empty() {
            budget.unnamed_placement_tags += 1;
        }
        let paint = look.paint(next.placement.material_id);
        let placed = doc.instances.len();
        hidden.placed(next.placement, placed);
        doc.instances.push(Instance {
            part: index,
            parent: next.parent,
            name: budget.stated(&next.placement.name)?,
            transform: transform(&next.placement.matrix)?,
            layer: budget.keep(tags.name(tag))?,
            hidden: next.placement.hidden || tags.hidden(tag),
            color: paint.map(|paint| paint.color),
            material: paint.map(|paint| paint.material),
            attributes: attributes::read(
                &next.placement.attribute_dictionaries,
                &next.placement.typed_attribute_dictionaries,
                budget,
            )?,
        });
        push_children(
            model,
            definition,
            Some(placed),
            next.depth + 1,
            limits,
            &mut visited,
            &mut stack,
        )?;
    }
    let scales = loops::scales(&doc.instances, first + found.len());
    for (&definition, &scale) in found.iter().zip(scales.iter().skip(first)) {
        let mut made = part(definition, &definition.name, look, budget, scale)?;
        made.attributes = attributes::read(
            &definition.parsed_dictionaries,
            &definition.typed_attribute_dictionaries,
            budget,
        )?;
        doc.parts.push(made);
    }
    let short = scales.into_iter().map(loops::short_at).collect();
    Ok((short, found))
}

fn push_children<'a>(
    model: &SkpModel,
    definition: &'a Definition,
    parent: Option<usize>,
    depth: usize,
    limits: &Limits,
    visited: &mut usize,
    stack: &mut Vec<Pending<'a>>,
) -> Result<(), Error> {
    // Counted before they are stored: components nested in components multiply, so a small file
    // can describe more placements than fit in memory.
    // Pictures count too, or skipping them could take forever.
    *visited += definition.instances.len();
    if *visited > limits.max_instances {
        return Err(Error::TooComplex {
            what: "placed components",
            limit: limits.max_instances as u64,
        });
    }
    // An imported picture is stored as a placed rectangle. It is not part of the design.
    let picture = |placement: &openskp::Instance| {
        let placed = placement.ref_idx.and_then(|id| model.definitions.get(&id));
        placed.is_some_and(|definition| definition.is_image)
    };
    let children = definition.instances.iter().rev();
    let children = children.filter(|placement| !picture(placement));
    stack.extend(children.map(|placement| Pending {
        placement,
        parent,
        depth,
    }));
    Ok(())
}

/// Whether `part` is already placed somewhere above, which no real model can do.
fn contains_itself(doc: &Document, part: usize, mut above: Option<usize>) -> bool {
    while let Some(instance) = above.and_then(|index| doc.instances.get(index)) {
        if instance.part == part {
            return true;
        }
        above = instance.parent;
    }
    false
}

/// OpenSKP's 13 values are a row-major 3x3, a translation in inches, and a scale that applies to
/// both. The result is column-major and in millimeters.
fn transform(matrix: &[f64]) -> Result<[f64; 16], Error> {
    let (values, scale) = match matrix {
        [] => return Ok(IDENTITY),
        [values @ .., scale] if values.len() == 12 => (values, *scale),
        values if values.len() == 12 => (values, 1.0),
        _ => return Err(unreadable("a component placement has a damaged transform")),
    };
    let &[a, b, c, d, e, f, g, h, i, x, y, z] = values else {
        return Err(unreadable("a component placement has a damaged transform"));
    };
    let mut out = [
        a,
        d,
        g,
        0.0, //
        b,
        e,
        h,
        0.0, //
        c,
        f,
        i,
        0.0, //
        x * MM_PER_INCH,
        y * MM_PER_INCH,
        z * MM_PER_INCH,
        0.0,
    ]
    .map(|value| value * scale);
    if let Some(last) = out.last_mut() {
        *last = 1.0;
    }
    if out.iter().all(|value| value.is_finite()) {
        Ok(out)
    } else {
        Err(unreadable("a component placement has a damaged transform"))
    }
}

/// What everything in a part looks up in the model: its tag and its paint.
pub(crate) struct Look<'a> {
    model: &'a SkpModel,
    pub(crate) tags: &'a Tags,
    /// The file is from before SketchUp 2021.
    pub(crate) older: bool,
}

impl<'a> Look<'a> {
    fn new(model: &'a SkpModel, tags: &'a Tags) -> Self {
        Look {
            model,
            tags,
            older: header::says_older(&model.version),
        }
    }

    pub(crate) fn paint(&self, material: Option<EntityId>) -> Option<Paint> {
        let index = self.model.material_index(material?)?;
        let color = materials::color(self.model.materials.get(index)?);
        Some(Paint {
            color,
            material: index,
        })
    }
}

/// A material, by its place in the model's list, and its color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Paint {
    pub(crate) color: [u8; 4],
    pub(crate) material: usize,
}

fn part(
    definition: &Definition,
    name: &str,
    look: &Look,
    budget: &mut Budget,
    scale: f64,
) -> Result<Part, Error> {
    let faces = definition.faces.values();
    budget.unnamed_tags += faces.filter(|face| look.tags.unnamed(face)).count();
    part_of(definition, name, &[], look, budget, scale)
}

/// [`part`] without counting unnamed tags. `placed` has the paint that each face, by its place among
/// them, takes from its placement where it has none of its own.
pub(crate) fn part_of(
    definition: &Definition,
    name: &str,
    placed: &[Option<Paint>],
    look: &Look,
    budget: &mut Budget,
    scale: f64,
) -> Result<Part, Error> {
    // How far a bent face may be to be split is about the shape as it is placed.
    let limit = loops::short_at(scale);
    let most_off = flat::MOST_SPLIT_OFF / scale;
    let outlines = Outlines::new(definition);
    let faces = definition.faces.values();
    let faces = faces
        .enumerate()
        .map(|(source, face)| {
            let mut bounded = Bounded::new(&outlines, (source, face), look)?;
            bounded.placed = placed.get(source).copied().flatten();
            Ok(bounded)
        })
        .collect::<Result<Vec<_>, Error>>()?;
    drop(outlines);
    let faces = flat::drop_thin(faces, budget);
    let (faces, stuck) = loops::clean(faces, limit, &budget.compare_left);
    let faces = flat::split_bent(faces, (limit, most_off), budget);
    Ok(Part {
        name: name.to_owned(),
        guid: info::guid(&definition.guid),
        description: budget.stated(&definition.description)?,
        bodies: bodies(definition, faces, (&stuck, limit), look.tags, budget)?,
        wires: wires::find(definition, look.tags, budget)?,
        notes: notes::read(definition, look, budget)?,
        dimensions: dimensions::read(definition, look, budget)?,
        guides: guides::read_guides(definition, look, budget)?,
        section_planes: guides::read_planes(definition, look, budget)?,
        // Those of a component are added where it is placed.
        attributes: Vec::new(),
    })
}

/// A face with the edges of its loops, each with the direction it is walked in.
#[derive(Clone)]
pub(crate) struct Bounded {
    pub(crate) face: Face,
    pub(crate) edges: Vec<Side>,
    pub(crate) tag: Option<usize>,
    pub(crate) hidden: bool,
    pub(crate) front: Option<Paint>,
    pub(crate) back: Option<Paint>,
    /// The paint it was placed with, for a face sewn to those of other placements.
    pub(crate) placed: Option<Paint>,
    /// It runs the other way around than in the file.
    pub(crate) flipped: bool,
    /// What [`flat::flaw`] says of the face, once asked.
    pub(crate) known: OnceCell<Option<(OpenReason, Point)>>,
    /// What it took to find that a kernel can take the loops, for a joined face found so.
    pub(crate) sound: Option<usize>,
    /// Its place among the faces of the definition. The pieces of a split face share it, and a
    /// joined face has that of one of its faces.
    pub(crate) source: usize,
}

/// One edge as a face walks it.
#[derive(Clone, Copy)]
pub(crate) struct Side {
    pub(crate) edge: EntityId,
    pub(crate) forward: bool,
    pub(crate) from: (EntityId, Point),
    pub(crate) to: (EntityId, Point),
}

impl Bounded {
    fn new(
        outlines: &Outlines,
        (source, face): (usize, &openskp::Face),
        look: &Look,
    ) -> Result<Self, Error> {
        let mut loops = face.loops.iter().map(|edges| boundary(outlines, edges));
        let (outer, mut edges) = loops
            .next()
            .ok_or_else(|| unreadable("a face has no boundary"))??;
        let up = area_vector(&outer);
        let mut holes = Vec::new();
        for hole in loops {
            let (mut points, mut around) = hole?;
            if dot(area_vector(&points), up) > 0.0 {
                points.reverse();
                reverse(&mut around);
            }
            holes.push(points);
            edges.append(&mut around);
        }
        let tag = look.tags.of_face(face);
        let hidden = face.hidden || look.tags.hidden(tag);
        let (front, back) = (face.material_id, face.back_material_id);
        let (front, back) = (look.paint(front), look.paint(back));
        let face = Face {
            outer,
            holes,
            ..Face::default()
        };
        Ok(Bounded {
            face,
            edges,
            tag,
            hidden,
            front,
            back,
            placed: None,
            flipped: false,
            known: OnceCell::new(),
            sound: None,
            source,
        })
    }

    /// [`flat::flaw`] of the face, worked out once.
    pub(crate) fn flaw(&self) -> Option<(OpenReason, Point)> {
        *self.known.get_or_init(|| flat::flaw(&self.face))
    }

    /// The face with the paint of the side that shows. In a closed body that is its front, which
    /// looks out by now, and so it is in an open one whose fronts clearly look out. Both sides of
    /// any other open face show, and the front counts first. The paint it was placed with is for
    /// what has none.
    fn painted(self, front_only: bool) -> Face {
        let back = self.back.filter(|_| !front_only);
        let paint = self.front.or(back).or(self.placed);
        Face {
            color: paint.map(|paint| paint.color),
            material: paint.map(|paint| paint.material),
            ..self.face
        }
    }

    fn flip(&mut self) {
        self.face.outer.reverse();
        self.face.holes.iter_mut().for_each(|hole| hole.reverse());
        reverse(&mut self.edges);
        std::mem::swap(&mut self.front, &mut self.back);
        self.flipped = !self.flipped;
        // The place to look may be another one now.
        self.known.take();
        self.sound = None;
    }

    /// Whether nothing one can see tells the two faces apart.
    pub(crate) fn looks_like(&self, other: &Bounded, closed: bool) -> bool {
        (self.tag, self.hidden, self.front, self.placed)
            == (other.tag, other.hidden, other.front, other.placed)
            && (closed || self.back == other.back)
    }

    /// A face that looks like this one, with another outline.
    pub(crate) fn outlined(&self, outer: Vec<Side>, holes: Vec<Vec<Side>>) -> Bounded {
        Bounded {
            face: Face {
                outer: points(&outer),
                holes: holes.iter().map(|hole| points(hole)).collect(),
                ..Face::default()
            },
            edges: std::iter::once(outer).chain(holes).flatten().collect(),
            known: OnceCell::new(),
            sound: None,
            ..*self
        }
    }

    pub(crate) fn loops(&self) -> impl Iterator<Item = &Vec<Point>> {
        std::iter::once(&self.face.outer).chain(&self.face.holes)
    }
}

fn reverse(edges: &mut [Side]) {
    edges.reverse();
    for side in edges {
        side.forward = !side.forward;
        std::mem::swap(&mut side.from, &mut side.to);
    }
}

type Boundary = (Vec<Point>, Vec<Side>);

/// The points and edges of one loop, in order, after checking that each edge starts where the
/// last ended.
fn boundary(outlines: &Outlines, edges: &[CoEdge]) -> Result<Boundary, Error> {
    if edges.len() < 3 {
        return Err(unreadable("a face boundary has fewer than three edges"));
    }
    let mut ends = Vec::with_capacity(edges.len());
    for used in edges {
        let edge = outlines
            .edge(used.edge_id)
            .ok_or_else(|| unreadable("a face names a missing edge"))?;
        if edge.v1_id == edge.v2_id {
            return Err(unreadable("an edge has no length"));
        }
        ends.push(if used.orientation < 0 {
            (edge.v2_id, edge.v1_id)
        } else {
            (edge.v1_id, edge.v2_id)
        });
    }
    let next = ends.iter().cycle().skip(1);
    if ends.iter().zip(next).any(|(edge, next)| edge.1 != next.0) {
        return Err(unreadable("a face boundary is not a closed loop"));
    }
    let point = |(start, _): &(EntityId, EntityId)| {
        let vertex = outlines
            .vertex(*start)
            .ok_or_else(|| unreadable("an edge names a missing vertex"))?;
        let point = [vertex.x, vertex.y, vertex.z].map(|value| value * MM_PER_INCH);
        if point.iter().all(|value| value.is_finite()) {
            Ok(point)
        } else {
            Err(unreadable("a vertex has no usable position"))
        }
    };
    let points = ends.iter().map(point).collect::<Result<Vec<_>, _>>()?;
    let corners = ends.iter().map(|end| end.0).zip(points.iter().copied());
    let next = corners.clone().cycle().skip(1);
    let walked = edges.iter().zip(corners.zip(next));
    let walked = walked.map(|(used, (from, to))| Side {
        edge: used.edge_id,
        forward: used.orientation >= 0,
        from,
        to,
    });
    {
        let walked = walked.collect();
        Ok((points, walked))
    }
}

/// Splits faces into the pieces that hang together through shared edges, in the order of each
/// piece's first face, and turns the faces of a closed piece outward.
fn bodies(
    definition: &Definition,
    faces: Vec<Bounded>,
    (stuck, limit): (&HashSet<EntityId>, f64),
    tags: &Tags,
    budget: &mut Budget,
) -> Result<Vec<Body>, Error> {
    let uses = edge_uses(&faces);
    let mut groups = Groups::new(faces.len());
    for pair in uses.windows(2) {
        if let [a, b] = pair {
            if a.edge == b.edge {
                groups.join(a.face, b.face);
            }
        }
    }
    let mut pieces: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for index in 0..faces.len() {
        pieces.entry(groups.first(index)).or_default().push(index);
    }
    let mut faults: BTreeMap<usize, Option<Open>> =
        pieces.keys().map(|&first| (first, None)).collect();
    let mut neighbors = Neighbors::new(&faces);
    for users in uses.chunk_by(|a, b| a.edge == b.edge) {
        match users {
            // Neighbors that walk their edge the same way face opposite sides of the shell.
            [a, b] if a.face != b.face => {
                neighbors.join(a.face, b.face, a.forward == b.forward);
            }
            users => {
                let Some(first) = users.first() else { continue };
                if let Some(fault) = faults.get_mut(&groups.first(first.face)) {
                    let walks = users.iter().map(|user| user.face);
                    Open::edge(fault, walks, || middle(&faces, first));
                }
            }
        }
    }
    drop(uses);
    let mut turned = vec![None; faces.len()];
    let mut taken: Vec<Option<Bounded>> = faces.into_iter().map(Some).collect();
    let mut shells = Vec::with_capacity(pieces.len());
    let mut splits = Vec::with_capacity(pieces.len());
    for (first, members) in pieces {
        let fault = faults.get(&first).copied().flatten();
        let mut piece: Vec<Bounded> = members
            .iter()
            .filter_map(|&index| taken.get_mut(index).and_then(Option::take))
            .collect();
        // Every wall inside a body, and every edge where two touch, has an edge like that.
        let many = fault.is_some_and(|open| open.many_faces > 0);
        let work = budget.cell_work.as_mut().filter(|_| many);
        splits.push(work.and_then(|work| cells::split(&piece, stuck, work)));
        let closed = match fault {
            Some(open) => Err(open),
            None => {
                if turns(first, &neighbors, &mut turned) {
                    let flips = members.iter().map(|&index| turned.get(index));
                    let flips: Vec<bool> = flips.map(|flip| flip == Some(&Some(true))).collect();
                    close(&mut piece, &flips)
                        .ok_or_else(|| Open::whole(OpenReason::NoVolume, corner(&piece)))
                } else {
                    Err(Open::whole(OpenReason::OneSided, corner(&piece)))
                }
            }
        };
        shells.push(Shell {
            faces: piece,
            closed,
        });
    }
    // Large for a part with many faces, and not needed while the bodies are made.
    drop((taken, turned, neighbors));
    let (mut shells, holders) = settle(shells, splits, budget)?;
    let looks = shells.iter().map(|shell| shell.faces.as_slice());
    let (hidden, untagged) = partly::count(looks, tags);
    budget.shown_hidden_faces += hidden;
    budget.untagged_faces += untagged;
    let mut cavities: BTreeMap<usize, Vec<Vec<Bounded>>> = BTreeMap::new();
    for (shell, holder) in shells.iter_mut().zip(&holders) {
        if let Some(holder) = *holder {
            let mut faces = std::mem::take(&mut shell.faces);
            faces.iter_mut().for_each(Bounded::flip);
            cavities.entry(holder).or_default().push(faces);
        }
    }
    let mut out = Vec::new();
    for ((index, shell), holder) in shells.into_iter().enumerate().zip(&holders) {
        if holder.is_some() {
            continue;
        }
        let hollows = cavities.remove(&index).unwrap_or_default();
        let short = (stuck, limit);
        finish(definition, shell, hollows, short, tags, budget, &mut out)?;
    }
    Ok(out)
}

/// How often the holders of split shells are looked for. Past it, all bodies stay whole. Rooms that
/// turn out to be a cavity are made into one, which has to be a cavity too, and a body that stays
/// whole can no longer be around others.
const MOST_ROUNDS: usize = 8;

/// The shells with those that split in place of what they were made from, and the holder of each as
/// [`holders`] has it.
fn settle(
    shells: Vec<Shell>,
    mut splits: Vec<Option<Split>>,
    budget: &mut Budget,
) -> Result<(Vec<Shell>, Vec<Option<usize>>), Error> {
    for _ in 0..MOST_ROUNDS {
        if splits.iter().all(Option::is_none) {
            break;
        }
        let mut seen: Vec<&Shell> = Vec::new();
        for (whole, split) in shells.iter().zip(&splits) {
            let one = std::slice::from_ref(whole);
            seen.extend(split.as_ref().map_or(one, |split| split.shells.as_slice()));
        }
        let mut work = budget.cavity_work;
        let Ok(found) = holders(&seen, &mut work) else {
            // More shells take more steps, and a file that opens without them has to open.
            budget.cell_work = None;
            break;
        };
        let mut settled = true;
        let mut held = found.iter().map(Option::is_some);
        for (whole, slot) in shells.iter().zip(&mut splits) {
            let count = slot.as_ref().map_or(1, |split| split.shells.len());
            let held: Vec<bool> = held.by_ref().take(count).collect();
            let Some(split) = slot else {
                continue;
            };
            match split.join_hollows(&whole.faces, &held) {
                Some(changed) => settled &= !changed,
                None => {
                    *slot = None;
                    settled = false;
                }
            }
        }
        if settled {
            budget.cavity_work = work;
            let mut out = Vec::with_capacity(found.len());
            for (whole, split) in shells.into_iter().zip(splits) {
                match split {
                    Some(split) => {
                        budget.cells.add(&split.found);
                        out.extend(split.shells);
                    }
                    None => out.push(whole),
                }
            }
            return Ok((out, found));
        }
    }
    let found = holders(&shells, &mut budget.cavity_work)?;
    Ok((shells, found))
}

/// Adds a shell with its cavities as one body. When a face without a plane, or an edge in `stuck`
/// that is too short, keeps it from being solid, each cavity is a body of its own, closed if its
/// own faces are sound.
fn finish(
    definition: &Definition,
    shell: Shell,
    hollows: Vec<Vec<Bounded>>,
    (stuck, limit): (&HashSet<EntityId>, f64),
    tags: &Tags,
    budget: &mut Budget,
    out: &mut Vec<Body>,
) -> Result<(), Error> {
    let Shell { faces, closed } = shell;
    let open = closed.err();
    let solid = open.is_none();
    // Joining goes by whether the body is closed, so the joins are not made yet.
    let before = budget.compare_left.get();
    let joins = find_joins(&faces, solid, limit, &budget.compare_left);
    let spent = before - budget.compare_left.get();
    let inner: Vec<_> = hollows
        .iter()
        .map(|hollow| find_joins(hollow, true, limit, &budget.compare_left))
        .collect();
    // Looked for in the joined faces, as joining can take a thin one or a short edge in.
    let own = worst(joins.seen(&faces), stuck);
    let theirs = hollows.iter().zip(&inner);
    let theirs = theirs.map(|(hollow, joins)| worst(joins.seen(hollow), stuck));
    let flaws: Vec<_> = std::iter::once(own).chain(theirs).collect();
    if flaws.iter().all(Option::is_none) {
        let faces = joins.made(faces);
        let hollows = inner.into_iter().zip(hollows);
        let hollows = hollows.map(|(joins, hollow)| joins.made(hollow)).collect();
        out.push(body(definition, faces, hollows, open, tags, budget)?);
        return Ok(());
    }
    let flaw = own.or_else(|| flaws.iter().flatten().copied().min_by_key(|flaw| flaw.0));
    let whole = |(reason, at)| Open::whole(reason, at);
    let open = open.or_else(|| flaw.map(whole));
    // Faces that were open and as in the file before are the same ones, and with as much left as
    // it took, looking again would find the same joins. It is only spent again.
    let same = !solid && !faces.iter().any(|face| face.flipped);
    let faces = if same && loops::spend_again(&budget.compare_left, spent) {
        joins.made(faces)
    } else {
        coplanar(as_in_file(faces), false, limit, &budget.compare_left)
    };
    out.push(body(definition, faces, Vec::new(), open, tags, budget)?);
    for (mut hollow, flaw) in hollows.into_iter().zip(flaws.into_iter().skip(1)) {
        let faces = match flaw {
            // As a solid of its own, it looks the other way.
            None => {
                hollow.iter_mut().for_each(Bounded::flip);
                coplanar(hollow, true, limit, &budget.compare_left)
            }
            Some(_) => coplanar(as_in_file(hollow), false, limit, &budget.compare_left),
        };
        let open = flaw.map(whole);
        out.push(body(definition, faces, Vec::new(), open, tags, budget)?);
    }
    Ok(())
}

/// The first reason these faces of one shell can't be part of a solid.
fn worst<'a>(
    faces: impl Iterator<Item = &'a Bounded> + Clone,
    stuck: &HashSet<EntityId>,
) -> Option<(OpenReason, Point)> {
    let flaws = faces.clone().filter_map(Bounded::flaw);
    let flaws = flaws.chain(loops::short_edge(faces, stuck));
    flaws.min_by_key(|&(reason, _)| reason)
}

/// The faces running as the file has them, so that front and back are what they were.
fn as_in_file(mut faces: Vec<Bounded>) -> Vec<Bounded> {
    for face in faces.iter_mut().filter(|face| face.flipped) {
        face.flip();
    }
    faces
}

fn body(
    definition: &Definition,
    faces: Vec<Bounded>,
    hollows: Vec<Vec<Bounded>>,
    open: Option<Open>,
    tags: &Tags,
    budget: &mut Budget,
) -> Result<Body, Error> {
    let closed = open.is_none();
    let (layer, hidden) = shown(&faces, tags, budget)?;
    let looks: Vec<_> = hollows
        .iter()
        .map(|hollow| shown(hollow, tags, budget))
        .collect::<Result<_, _>>()?;
    // Found on the final faces, while they still know their edges.
    let work = budget.cylinder_work.as_mut();
    let (mut cylinders, mut cones) = work.map_or_else(Default::default, |work| {
        cylinders::find(definition, &faces, &hollows, closed, work)
    });
    let turned = budget.turned_work.as_mut().map_or_else(Vec::new, |work| {
        turned::find(
            definition,
            &faces,
            &hollows,
            closed,
            (&mut cylinders, &mut cones),
            work,
        )
    });
    let plain = closed && hollows.is_empty();
    let slabs = budget.slab_work.as_mut().filter(|_| plain);
    let slabs = slabs.and_then(|work| slabs::find(definition, &faces, work));
    // In the order of `Body::all_faces`.
    for bounded in faces.iter().chain(hollows.iter().flatten()) {
        budget
            .sound
            .extend(bounded.sound.map(|spent| (budget.made, spent)));
        budget.made += 1;
    }
    let front_only = closed || fronts_look_out(&faces);
    let paint = |faces: Vec<Bounded>, front_only| -> Vec<Face> {
        let faces = faces.into_iter();
        let mut faces: Vec<Face> = faces.map(|bounded| bounded.painted(front_only)).collect();
        // It can still have the room of the larger faces it was made from, joined ones included.
        faces.shrink_to_fit();
        faces
    };
    Ok(Body {
        layer,
        hidden,
        faces: paint(faces, front_only),
        cavities: hollows
            .into_iter()
            .zip(looks)
            .map(|(hollow, (layer, hidden))| Cavity {
                faces: paint(hollow, true),
                layer,
                hidden,
            })
            .collect(),
        cylinders,
        cones,
        slabs,
        turned,
        closed,
        open,
    })
}

/// The name of the tag all these faces have, and whether they are all hidden.
fn shown(
    faces: &[Bounded],
    tags: &Tags,
    budget: &mut Budget,
) -> Result<(Option<String>, bool), Error> {
    let (tag, hidden) = partly::alike(faces);
    Ok((budget.keep(tags.name(tag))?, hidden))
}

/// One walk of a face along an edge.
pub(crate) struct Use {
    pub(crate) edge: EntityId,
    pub(crate) face: usize,
    pub(crate) forward: bool,
}

/// Every walk along an edge, those along one edge together and in the order of the faces.
pub(crate) fn edge_uses(faces: &[Bounded]) -> Vec<Use> {
    let count = faces.iter().map(|face| face.edges.len()).sum();
    let mut uses = Vec::with_capacity(count);
    for (index, face) in faces.iter().enumerate() {
        uses.extend(face.edges.iter().map(|side| Use {
            edge: side.edge,
            face: index,
            forward: side.forward,
        }));
    }
    // Keeps the order of those along one edge.
    uses.sort_by_key(|used| used.edge);
    uses
}

/// The middle of an edge, found on the face of its first use.
pub(crate) fn middle(faces: &[Bounded], first: &Use) -> Point {
    let face = faces.get(first.face);
    let side = face.and_then(|face| face.edges.iter().find(|side| side.edge == first.edge));
    side.map_or([0.0; 3], |side| {
        let ([a, b, c], [x, y, z]) = (side.from.1, side.to.1);
        // Halved first, as the sum of two huge numbers is infinite.
        [a / 2.0 + x / 2.0, b / 2.0 + y / 2.0, c / 2.0 + z / 2.0]
    })
}

/// Whether the faces of an open body bound a space, but for some gaps, with their fronts looking
/// out of it. Only asked for faces that need it: those with nothing but their back painted.
///
/// Without gaps, the volume the faces bound is the same from every point it is measured from. The
/// answer is yes when it is above zero from every point of the box around the faces.
fn fronts_look_out(faces: &[Bounded]) -> bool {
    let mut needed = faces.iter();
    if !needed.any(|face| face.front.is_none() && face.back.is_some()) {
        return false;
    }
    let uses = faces.iter().flat_map(|face| &face.edges);
    let mut walks: HashMap<EntityId, (usize, usize)> = HashMap::new();
    for side in uses {
        let (count, forward) = walks.entry(side.edge).or_default();
        *count += 1;
        *forward += usize::from(side.forward);
    }
    // Neighbors that look to the same side walk their edge in opposite ways.
    let pairs = walks.values().filter(|(count, _)| *count == 2);
    let (turned, all) = pairs.fold((0, 0), |(turned, all), &(_, forward)| {
        (turned + usize::from(forward != 1), all + 1)
    });
    if turned * MOST_TURNED > all {
        return false;
    }
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for point in faces.iter().flat_map(|face| &face.face.outer) {
        for ((low, high), &value) in low.iter_mut().zip(&mut high).zip(point) {
            (*low, *high) = (low.min(value), high.max(value));
        }
    }
    let half = minus(high, low).map(|size| size / 2.0);
    let middle = minus(high, half);
    // Three times the volume from the middle, and how much of all area is left on one side.
    let (mut volume, mut size) = (0.0, 0.0);
    let mut left = [0.0; 3];
    for face in faces {
        let Some(&at) = face.face.outer.first() else {
            continue;
        };
        for area in face.loops().map(|points| area_vector(points)) {
            let from_middle = minus(at, middle);
            volume += dot(from_middle, area);
            size += length(from_middle) * length(area);
            for (left, area) in left.iter_mut().zip(area) {
                *left += area;
            }
        }
    }
    // Two faces on each other bound nothing, and rounding must not make that a volume.
    volume > size * FLAT && volume > CLEARLY * dot(half, left.map(f64::abs))
}

/// One in so many edges may have neighbors that look to different sides.
const MOST_TURNED: usize = 100;

/// How many times the bound the volume must be. Three sides of a box that meet in a corner come out
/// at 1, and have no clear outside.
const CLEARLY: f64 = 1.1;

/// The first corner of a piece.
pub(crate) fn corner(piece: &[Bounded]) -> Point {
    let first = piece.first().and_then(|bounded| bounded.face.outer.first());
    first.copied().unwrap_or_default()
}

pub(crate) struct Shell {
    pub(crate) faces: Vec<Bounded>,
    pub(crate) closed: Result<Closed, Open>,
}

pub(crate) struct Closed {
    pub(crate) volume: f64,
    /// The file has most of its area facing the inside.
    pub(crate) inward: bool,
    pub(crate) low: Point,
    pub(crate) high: Point,
}

/// For each shell that is a cavity, the body it is in: the smallest one around it. In the file a
/// cavity's faces look into it, away from the material. A shell that looks outward is a separate
/// body, wherever it is. `work` counts over the whole file.
fn holders<S: Borrow<Shell>>(shells: &[S], work: &mut usize) -> Result<Vec<Option<usize>>, Error> {
    let mut out = Vec::with_capacity(shells.len());
    let shells = shells.iter().map(<S as Borrow<Shell>>::borrow);
    let solids: Vec<_> = shells
        .clone()
        .enumerate()
        .filter_map(|(index, shell)| Some((index, shell, shell.closed.as_ref().ok()?)))
        .filter(|(_, _, closed)| !closed.inward)
        .collect();
    for shell in shells {
        let inward = shell.closed.as_ref().ok().filter(|closed| closed.inward);
        let Some(inner) = inward else {
            out.push(None);
            continue;
        };
        let mut best: Option<(f64, usize)> = None;
        *work += solids.len();
        busy(*work)?;
        for &(index, solid, closed) in &solids {
            let around = closed.low.iter().zip(&inner.low).all(|(a, b)| a <= b)
                && closed.high.iter().zip(&inner.high).all(|(a, b)| a >= b);
            if !around || best.is_some_and(|(volume, _)| volume <= closed.volume) {
                continue;
            }
            if holds(solid, shell, work)? {
                best = Some((closed.volume, index));
            }
        }
        out.push(best.map(|(_, index)| index));
    }
    Ok(out)
}

/// For each of these definitions, the one it is a hollow in, if any, as [`holders`] has it. Only
/// those count that are one closed shell as they are, with every face of a hollow looking into it
/// and every face of what is around it looking out. `work` counts over all calls, and past its bound
/// there are no more hollows.
pub(crate) fn hollows(
    definitions: &[&Definition],
    look: &Look,
    work: &mut usize,
) -> Result<Vec<Option<usize>>, Error> {
    let mut shells = Vec::with_capacity(definitions.len());
    for &definition in definitions {
        let faces = definition.faces.values().enumerate();
        let outlines = Outlines::new(definition);
        let faces = faces.map(|face| Bounded::new(&outlines, face, look));
        shells.push(as_drawn(faces.collect::<Result<_, Error>>()?));
    }
    Ok(holders(&shells, work).unwrap_or_else(|_| vec![None; shells.len()]))
}

/// These faces as one shell. It counts as closed only if they hang together, and each edge joins two
/// that look to the same side of the shell without any being turned over.
fn as_drawn(mut faces: Vec<Bounded>) -> Shell {
    let uses = edge_uses(&faces);
    let mut groups = Groups::new(faces.len());
    let mut edges = uses.chunk_by(|a, b| a.edge == b.edge);
    let paired = edges.all(|users| match users {
        [a, b] if a.face != b.face && a.forward != b.forward => {
            groups.join(a.face, b.face);
            true
        }
        _ => false,
    });
    let whole = paired && (0..faces.len()).all(|index| groups.first(index) == 0);
    let none_turned = vec![false; faces.len()];
    let closed = whole
        .then(|| close(&mut faces, &none_turned))
        .flatten()
        .ok_or_else(|| Open::whole(OpenReason::NoVolume, corner(&faces)));
    Shell { faces, closed }
}

fn busy(work: usize) -> Result<(), Error> {
    if work > MOST_CAVITY_WORK {
        return Err(Error::TooComplex {
            what: "steps to match cavities to bodies",
            limit: MOST_CAVITY_WORK as u64,
        });
    }
    Ok(())
}

/// Whether an outward shell is around another one. The first corner, or else the first middle of
/// an edge or a triangle, that isn't on the outward shell itself decides, as a cavity may touch the
/// outside. A shell that then has a corner outside sticks out, so it isn't a cavity.
fn holds(solid: &Shell, inner: &Shell, work: &mut usize) -> Result<bool, Error> {
    const CLEAR: f64 = 1e-6;
    // Corners checked for sticking out. All of them would be slow for a detailed cavity.
    const CHECKED: usize = 16;
    let cost = solid.faces.iter().map(|b| b.edges.len()).sum::<usize>();
    let sides = || inner.faces.iter().flat_map(|b| &b.edges);
    let corners = sides().map(|side| side.from.1);
    let middles = sides().map(|side| {
        let ([a, b, c], [x, y, z]) = (side.from.1, side.to.1);
        [(a + x) / 2.0, (b + y) / 2.0, (c + z) / 2.0]
    });
    let triangles = inner
        .faces
        .iter()
        .filter_map(|b| match b.face.outer.as_slice() {
            &[a, b, c] => Some(std::array::from_fn(|i| {
                [a, b, c].iter().filter_map(|p| p.get(i)).sum::<f64>() / 3.0
            })),
            _ => None,
        });
    let mut inside = false;
    for point in corners.clone().chain(middles).chain(triangles) {
        *work += cost;
        busy(*work)?;
        let covered = covered(solid, point);
        if covered.abs() < CLEAR {
            return Ok(false);
        }
        if (covered - 4.0 * std::f64::consts::PI).abs() < CLEAR {
            inside = true;
            break;
        }
    }
    if !inside {
        return Ok(false);
    }
    let step = sides().count().div_ceil(CHECKED).max(1);
    for point in corners.step_by(step) {
        *work += cost;
        busy(*work)?;
        if covered(solid, point).abs() < CLEAR {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The solid angle an outward shell covers around a point: 4 pi from inside, nothing from
/// outside, and something between the two from a point on the shell.
fn covered(shell: &Shell, at: Point) -> f64 {
    let mut covered = 0.0;
    for points in shell.faces.iter().flat_map(Bounded::loops) {
        let Some(&base) = points.first() else {
            continue;
        };
        let a = minus(base, at);
        let la = length(a);
        // Each corner is the end of one triangle and the start of the next.
        let (mut b, mut lb) = (a, la);
        for &next in points.iter().skip(1) {
            let c = minus(next, at);
            let lc = length(c);
            let across = dot(a, cross(b, c));
            // Seen edge on, a triangle covers nothing. Rounding would make it half the view.
            let edge_on = across.abs() <= FLAT * la * lb * lc;
            if !edge_on {
                let along = la * lb * lc + dot(a, b) * lc + dot(b, c) * la + dot(c, a) * lb;
                covered += 2.0 * across.atan2(along);
            }
            (b, lb) = (c, lc);
        }
    }
    covered
}

/// For each face, the faces across those of its edges that join two.
struct Neighbors {
    /// Where the faces across each face start in `across`, and how many there are so far. Each is
    /// across a side of its own, so there is room for as many as the face has sides.
    of: Vec<(usize, usize)>,
    /// A face, and whether it faces the opposite side of the shell.
    across: Vec<(usize, bool)>,
}

impl Neighbors {
    fn new(faces: &[Bounded]) -> Self {
        let mut of = Vec::with_capacity(faces.len());
        let mut start = 0;
        for face in faces {
            of.push((start, 0));
            start += face.edges.len();
        }
        Neighbors {
            of,
            across: vec![(0, false); start],
        }
    }

    /// Makes two faces neighbors.
    fn join(&mut self, a: usize, b: usize, opposed: bool) {
        for (from, to) in [(a, b), (b, a)] {
            let Some((start, count)) = self.of.get_mut(from) else {
                continue;
            };
            if let Some(slot) = self.across.get_mut(*start + *count) {
                *slot = (to, opposed);
                *count += 1;
            }
        }
    }

    fn across(&self, face: usize) -> &[(usize, bool)] {
        let of = self.of.get(face);
        let found = of.and_then(|&(start, count)| self.across.get(start..start + count));
        found.unwrap_or_default()
    }
}

/// Finds which faces of the piece with the face `first` to flip so that all face the same side of
/// the shell, and puts that in `turned`, which has nothing for them before. False for a one-sided
/// surface, which encloses no volume.
fn turns(first: usize, neighbors: &Neighbors, turned: &mut [Option<bool>]) -> bool {
    if let Some(slot) = turned.get_mut(first) {
        *slot = Some(false);
    }
    let mut queue = vec![(first, false)];
    while let Some((face, flip)) = queue.pop() {
        for &(next, opposed) in neighbors.across(face) {
            let wanted = flip != opposed;
            let Some(slot) = turned.get_mut(next) else {
                continue;
            };
            match *slot {
                Some(have) if have != wanted => return false,
                Some(_) => {}
                None => {
                    *slot = Some(wanted);
                    queue.push((next, wanted));
                }
            }
        }
    }
    true
}

/// Turns the faces outward and measures the volume they enclose. `flips` says for each face whether
/// it has to be turned over to look the way the others do. A flat shell is left as it was.
pub(crate) fn close(piece: &mut [Bounded], flips: &[bool]) -> Option<Closed> {
    let base = *piece.first()?.face.outer.first()?;
    let (mut volume, mut size) = (0.0, 0.0);
    for (bounded, &flip) in piece.iter().zip(flips) {
        let sign = if flip { -1.0 } else { 1.0 };
        for points in bounded.loops() {
            let area = area_vector(points);
            let Some(&on_plane) = points.first() else {
                continue;
            };
            let from_base = minus(on_plane, base);
            volume += sign * dot(area, from_base) / 3.0;
            size += length(area) * length(from_base);
        }
    }
    if !volume.is_finite() || volume.abs() <= size * FLAT {
        return None;
    }
    let mut outward = 0.0;
    let (mut low, mut high) = (base, base);
    for (bounded, &flip) in piece.iter_mut().zip(flips) {
        let flip = flip != (volume < 0.0);
        let area = length(area_vector(&bounded.face.outer));
        outward += if flip { -area } else { area };
        if flip {
            bounded.flip();
        }
        for point in &bounded.face.outer {
            for ((low, high), value) in low.iter_mut().zip(&mut high).zip(point) {
                *low = low.min(*value);
                *high = high.max(*value);
            }
        }
    }
    Some(Closed {
        volume: volume.abs(),
        inward: outward < 0.0,
        low,
        high,
    })
}

/// A point of the file in millimeters, or `None` for one that is not finite.
pub(crate) fn millimeters(inches: Point) -> Option<Point> {
    let point = inches.map(|value| value * MM_PER_INCH);
    point.iter().all(|value| value.is_finite()).then_some(point)
}

/// The area of a loop along the normal it winds counterclockwise about.
pub(crate) fn area_vector(points: &[Point]) -> Point {
    let Some(&base) = points.first() else {
        return [0.0; 3];
    };
    let mut sum = [0.0; 3];
    for pair in points.windows(2) {
        if let &[a, b] = pair {
            let cross = cross(minus(a, base), minus(b, base));
            for (total, value) in sum.iter_mut().zip(cross) {
                *total += value / 2.0;
            }
        }
    }
    sum
}

pub(crate) fn minus([a, b, c]: Point, [x, y, z]: Point) -> Point {
    [a - x, b - y, c - z]
}

pub(crate) fn cross([a, b, c]: Point, [x, y, z]: Point) -> Point {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}

pub(crate) fn dot([a, b, c]: Point, [x, y, z]: Point) -> f64 {
    a * x + b * y + c * z
}

pub(crate) fn length(p: Point) -> f64 {
    dot(p, p).sqrt()
}

/// Union-find over face indices; each group is named by its lowest index.
pub(crate) struct Groups(Vec<usize>);

impl Groups {
    pub(crate) fn new(count: usize) -> Self {
        Groups((0..count).collect())
    }

    pub(crate) fn first(&mut self, mut index: usize) -> usize {
        while let Some(&up) = self.0.get(index) {
            if up == index {
                break;
            }
            let above = self.0.get(up).copied().unwrap_or(up);
            if let Some(slot) = self.0.get_mut(index) {
                *slot = above;
            }
            index = above;
        }
        index
    }

    pub(crate) fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.first(a), self.first(b));
        if let Some(slot) = self.0.get_mut(a.max(b)) {
            *slot = a.min(b);
        }
    }
}

fn unreadable(why: &str) -> Error {
    Error::Unreadable(why.to_owned())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn document(model: &SkpModel, limits: &Limits) -> Result<Document, Error> {
        super::document(model, limits, &Options::default())
    }

    /// A definition with these faces, each a list of loops over the corner numbers. Edges between
    /// the same two corners are shared, as in a SketchUp file.
    pub(crate) fn shape(corners: &[Point], faces: &[Vec<Vec<usize>>]) -> Definition {
        let mut definition = Definition::default();
        for (index, &[x, y, z]) in corners.iter().enumerate() {
            let id = index as EntityId + 1;
            let vertex = openskp::Vertex { id, x, y, z };
            definition.vertices.insert(id, vertex);
        }
        let mut known: HashMap<(usize, usize), EntityId> = HashMap::new();
        for (index, loops) in faces.iter().enumerate() {
            let mut face = openskp::Face::default();
            for corners in loops {
                let next = corners.iter().cycle().skip(1);
                let walked = corners.iter().zip(next).map(|(&a, &b)| {
                    let count = known.len() as EntityId + 1;
                    let edge_id = *known.entry((a.min(b), a.max(b))).or_insert(count);
                    let edge = openskp::Edge {
                        id: edge_id,
                        v1_id: a.min(b) as EntityId + 1,
                        v2_id: a.max(b) as EntityId + 1,
                        ..Default::default()
                    };
                    definition.edges.insert(edge_id, edge);
                    let orientation = if a < b { 1 } else { -1 };
                    CoEdge {
                        edge_id,
                        orientation,
                    }
                });
                face.loops.push(walked.collect());
            }
            definition.faces.insert(index as EntityId, face);
        }
        definition
    }

    pub(crate) fn corners(from: Point, to: Point) -> Vec<Point> {
        let pick = |i: usize, axis: usize| if (i >> axis) & 1 == 0 { from } else { to }[axis];
        (0..8)
            .map(|i| [pick(i, 0), pick(i, 1), pick(i, 2)])
            .collect()
    }

    /// The faces of a box over corners numbered as [`corners`] does, turned outward.
    pub(crate) fn box_faces(first: usize) -> Vec<Vec<Vec<usize>>> {
        [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ]
        .map(|face| vec![face.map(|corner| corner + first).to_vec()])
        .to_vec()
    }

    fn untagged(definition: &Definition) -> Result<Part, Error> {
        let model = &SkpModel::default();
        let tags = &Tags::new(model);
        let look = Look::new(model, tags);
        let budget = &mut Budget::new(&Limits::default());
        part(definition, "", &look, budget, 1.0)
    }

    pub(crate) fn mapped(definition: &Definition) -> Vec<Body> {
        untagged(definition).unwrap().bodies
    }

    fn summary(bodies: &[Body]) -> Vec<(usize, bool)> {
        bodies.iter().map(|b| (b.faces.len(), b.closed)).collect()
    }

    /// Cubic inches, positive when the faces are turned outward.
    fn volume(body: &Body) -> f64 {
        let faces = body.faces.iter();
        let loops = faces.flat_map(|face| std::iter::once(&face.outer).chain(&face.holes));
        let sum: f64 = loops.map(|p| dot(area_vector(p), p[0]) / 3.0).sum();
        sum / MM_PER_INCH.powi(3)
    }

    #[test]
    fn a_shell_is_closed_only_when_every_edge_joins_two_faces() {
        let points = corners([0.0; 3], [1.0; 3]);
        let mut faces = box_faces(0);
        assert_eq!(summary(&mapped(&shape(&points, &faces))), [(6, true)]);
        faces.pop();
        assert_eq!(summary(&mapped(&shape(&points, &faces))), [(5, false)]);
    }

    /// [`covered`] with every value worked out anew for each triangle.
    fn long_covered(shell: &Shell, at: Point) -> f64 {
        let mut covered = 0.0;
        for points in shell.faces.iter().flat_map(Bounded::loops) {
            for pair in points.windows(2) {
                let [a, b, c] = [points[0], pair[0], pair[1]].map(|point| minus(point, at));
                let (la, lb, lc) = (length(a), length(b), length(c));
                let across = dot(a, cross(b, c));
                if across.abs() <= FLAT * la * lb * lc {
                    continue;
                }
                let along = la * lb * lc + dot(a, b) * lc + dot(b, c) * la + dot(c, a) * lb;
                covered += 2.0 * across.atan2(along);
            }
        }
        covered
    }

    #[test]
    fn what_a_shell_covers_is_the_same_as_when_every_value_is_worked_out_anew() {
        let model = &SkpModel::default();
        let tags = &Tags::new(model);
        let look = Look::new(model, tags);
        let mut state = 17_u64;
        let mut unit = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as f64 / (1_u64 << 31) as f64
        };
        for _ in 0..500 {
            let mut points = corners([0.0; 3], [1.0; 3]);
            points
                .iter_mut()
                .flatten()
                .for_each(|value| *value += unit() * 0.2);
            let definition = shape(&points, &box_faces(0));
            let outlines = Outlines::new(&definition);
            let faces = definition.faces.values().enumerate();
            let faces = faces.map(|face| Bounded::new(&outlines, face, &look).unwrap());
            let shell = Shell {
                faces: faces.collect(),
                closed: Err(Open::whole(OpenReason::NoVolume, [0.0; 3])),
            };
            let anywhere = [0; 3].map(|_| (unit() * 2.0 - 0.5) * MM_PER_INCH);
            let on_it = points[0].map(|value| value * MM_PER_INCH);
            for at in [anywhere, on_it] {
                let (short, long) = (covered(&shell, at), long_covered(&shell, at));
                assert_eq!(short.to_bits(), long.to_bits(), "{at:?}");
            }
        }
    }

    #[test]
    fn faces_are_turned_alike_when_every_way_around_agrees() {
        let mut state = 5_u64;
        let mut below = |count: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % count
        };
        // How many are one-sided, and how many are not.
        let mut seen = [0; 2];
        for _ in 0..2000 {
            // Joined in a way that agrees with how each looks, but for a few.
            let count = 2 + below(12);
            let looks: Vec<bool> = (0..count).map(|_| below(2) == 0).collect();
            let mut joins = Vec::new();
            for _ in 0..below(2 * count) {
                let (a, b) = (below(count), below(count));
                if a != b {
                    joins.push((a, b, (looks[a] != looks[b]) != (below(30) == 0)));
                }
            }
            let mut start = 0;
            let of = (0..count).map(|face| {
                let ends = joins.iter().flat_map(|&(a, b, _)| [a, b]);
                let from = start;
                start += ends.filter(|&end| end == face).count();
                (from, 0)
            });
            let of = of.collect();
            let mut neighbors = Neighbors {
                of,
                across: vec![(0, false); start],
            };
            for &(a, b, opposed) in &joins {
                neighbors.join(a, b, opposed);
            }
            let first = below(count);
            // Passed on along each join until nothing changes.
            let mut wanted = vec![None; count];
            wanted[first] = Some(false);
            for _ in 0..count {
                for &(a, b, opposed) in &joins {
                    for (from, to) in [(a, b), (b, a)] {
                        if let (Some(flip), None) = (wanted[from], wanted[to]) {
                            wanted[to] = Some(flip != opposed);
                        }
                    }
                }
            }
            let agrees = joins.iter().all(|&(a, b, opposed)| {
                let ends = wanted[a].zip(wanted[b]);
                ends.is_none_or(|(one, other)| (one != other) == opposed)
            });
            let mut turned = vec![None; count];
            assert_eq!(turns(first, &neighbors, &mut turned), agrees, "{joins:?}");
            if agrees {
                assert_eq!(turned, wanted, "{joins:?}");
            }
            seen[usize::from(agrees)] += 1;
        }
        assert!(seen.iter().all(|&count| count > 100), "{seen:?}");
    }

    #[test]
    fn a_body_keeps_no_room_for_the_faces_that_were_joined() {
        let mut faces = box_faces(0);
        faces.pop();
        faces.extend([vec![vec![1, 3, 7]], vec![vec![1, 7, 5]]]);
        let bodies = mapped(&shape(&corners([0.0; 3], [1.0; 3]), &faces));
        assert_eq!(summary(&bodies), [(6, true)]);
        assert_eq!(bodies[0].faces.capacity(), 6);
    }

    #[test]
    fn a_wall_inside_a_shell_keeps_it_open() {
        let points = corners([0.0; 3], [1.0; 3]);
        let mut faces = box_faces(0);
        faces.push(vec![vec![0, 1, 7, 6]]);
        assert_eq!(summary(&mapped(&shape(&points, &faces))), [(7, false)]);
    }

    #[test]
    fn a_flat_shell_is_not_closed() {
        let points = corners([0.0; 3], [1.0; 3]);
        let faces = [vec![vec![0, 1, 3, 2]], vec![vec![0, 2, 3, 1]]];
        assert_eq!(summary(&mapped(&shape(&points, &faces))), [(2, false)]);
    }

    #[test]
    fn a_tilted_flat_shell_is_not_closed_by_rounding() {
        for step in 1..50 {
            let (sin, cos) = (f64::from(step) * 0.031).sin_cos();
            let tilt = |[x, y, _]: Point| [x * cos + 7.3, y + 0.1, x * sin - 5.9];
            let points: Vec<_> = corners([0.0; 3], [1.7; 3]).into_iter().map(tilt).collect();
            let faces = [vec![vec![0, 1, 3, 2]], vec![vec![3, 1, 0, 2]]];
            let bodies = mapped(&shape(&points, &faces));
            assert_eq!(summary(&bodies), [(2, false)], "{step}");
        }
    }

    #[test]
    fn separate_pieces_are_separate_bodies() {
        let mut points = corners([0.0; 3], [1.0; 3]);
        points.extend(corners([5.0; 3], [6.0; 3]));
        points.extend(corners([9.0; 3], [10.0; 3]));
        let mut faces = box_faces(0);
        faces.push(vec![vec![8, 9, 11]]);
        faces.extend(box_faces(16));
        let bodies = mapped(&shape(&points, &faces));
        assert_eq!(summary(&bodies), [(6, true), (1, false), (6, true)]);
    }

    #[test]
    fn closed_bodies_face_outward_whichever_way_the_file_has_them() {
        // Far from the origin, so a wrong sign can't hide.
        let points = corners([100.0; 3], [101.0, 102.0, 103.0]);
        for flipped in 0..64 {
            let mut faces = box_faces(0);
            for (index, face) in faces.iter_mut().enumerate() {
                if (flipped >> index) & 1 == 1 {
                    face[0].reverse();
                }
            }
            let bodies = mapped(&shape(&points, &faces));
            assert_eq!(summary(&bodies), [(6, true)]);
            assert!((volume(&bodies[0]) - 6.0).abs() < 1e-6, "{flipped}");
        }
    }

    /// Boxes in one group, each with whether its faces look inward.
    fn nested(boxes: &[(Point, Point, bool)]) -> Vec<Body> {
        let (mut points, mut faces) = (Vec::new(), Vec::new());
        for &(from, to, inward) in boxes {
            let mut own = box_faces(points.len());
            if inward {
                own.iter_mut().for_each(|face| face[0].reverse());
            }
            faces.extend(own);
            points.extend(corners(from, to));
        }
        mapped(&shape(&points, &faces))
    }

    fn cavities(bodies: &[Body]) -> Vec<usize> {
        bodies.iter().map(|body| body.cavities.len()).collect()
    }

    #[test]
    fn a_sealed_cavity_stays_in_its_body_and_keeps_facing_inward() {
        // The cavity comes first in the file, and a second box is around neither.
        let cavity = ([4.0; 3], [6.0; 3], true);
        let around = ([0.0; 3], [10.0; 3], false);
        let bodies = nested(&[cavity, around, ([20.0; 3], [40.0; 3], false)]);
        assert_eq!(summary(&bodies), [(6, true), (6, true)]);
        assert_eq!(cavities(&bodies), [1, 0]);
        let inner = Body {
            faces: bodies[0].cavities[0].faces.clone(),
            ..bodies[1].clone()
        };
        assert!((volume(&inner) + 8.0).abs() < 1e-6);
        assert!((volume(&bodies[0]) - 1000.0).abs() < 1e-6);
    }

    #[test]
    fn a_cavity_may_touch_the_outside_with_its_first_corner() {
        let mut points = corners([0.0; 3], [10.0; 3]);
        points.extend([
            [0.0, 5.0, 5.0],
            [4.0, 4.0, 4.0],
            [4.0, 7.0, 4.0],
            [4.0, 5.0, 7.0],
        ]);
        let mut faces = box_faces(0);
        // Looking into the tetrahedron.
        faces.extend([[8, 9, 10], [8, 10, 11], [8, 11, 9], [9, 11, 10]].map(|f| vec![f.to_vec()]));
        let bodies = mapped(&shape(&points, &faces));
        assert_eq!(summary(&bodies), [(6, true)]);
        assert_eq!(cavities(&bodies), [1]);
        assert_eq!(bodies[0].cavities[0].faces.len(), 4);
    }

    #[test]
    fn a_cavity_may_touch_the_outside_with_every_corner() {
        let mut points = corners([0.0; 3], [10.0; 3]);
        for axis in 0..3 {
            for end in [0.0, 10.0] {
                let mut point = [5.0; 3];
                point[axis] = end;
                points.push(point);
            }
        }
        let mut faces = box_faces(0);
        for (x, y, z) in (0..8).map(|i| (8 + (i & 1), 10 + (i >> 1 & 1), 12 + (i >> 2))) {
            // Looking inward: each step to the far side of an axis turns the triangle over.
            let outward = (x + y + z) % 2 == 1;
            let around = if outward {
                vec![x, z, y]
            } else {
                vec![x, y, z]
            };
            faces.push(vec![around]);
        }
        let bodies = mapped(&shape(&points, &faces));
        assert_eq!(summary(&bodies), [(6, true)]);
        assert_eq!(cavities(&bodies), [1]);
    }

    #[test]
    fn a_cavity_may_touch_the_outside_with_every_corner_and_edge() {
        let mut points = corners([0.0; 3], [10.0; 3]);
        // Every other corner of the box. Each edge lies in a side of the box.
        let low = points.len();
        points.extend([
            [0.0; 3],
            [10.0, 10.0, 0.0],
            [10.0, 0.0, 10.0],
            [0.0, 10.0, 10.0],
        ]);
        let mut faces = box_faces(0);
        let inward = [[0, 2, 1], [0, 3, 2], [0, 1, 3], [1, 2, 3]];
        faces.extend(inward.map(|face| vec![face.map(|i| low + i).to_vec()]));
        let bodies = mapped(&shape(&points, &faces));
        assert_eq!(summary(&bodies), [(6, true)]);
        assert_eq!(cavities(&bodies), [1]);
    }

    #[test]
    fn an_inward_box_that_sticks_out_is_not_a_cavity() {
        // An L with arms 3 wide, and an inward box that starts in an arm and ends in the notch.
        let flat = [[0, 0], [10, 0], [10, 3], [3, 3], [3, 10], [0, 10]];
        let mut points: Vec<Point> = [0.0, 10.0]
            .iter()
            .flat_map(|&z| flat.map(|[x, y]| [f64::from(x), f64::from(y), z]))
            .collect();
        let mut faces = vec![vec![(0..6).rev().collect()], vec![(6..12).collect()]];
        faces.extend((0..6).map(|i| {
            let next = (i + 1) % 6;
            vec![vec![i, next, next + 6, i + 6]]
        }));
        points.extend(corners([2.0, 5.0, 2.0], [5.0, 7.0, 4.0]));
        faces.extend(box_faces(12).into_iter().map(|mut face| {
            face.iter_mut().for_each(|around| around.reverse());
            face
        }));
        let bodies = mapped(&shape(&points, &faces));
        assert_eq!(bodies.len(), 2);
        assert_eq!(cavities(&bodies), [0, 0]);
    }

    #[test]
    fn a_solid_inside_a_solid_stays_its_own_body() {
        let bodies = nested(&[([0.0; 3], [10.0; 3], false), ([4.0; 3], [6.0; 3], false)]);
        assert_eq!(cavities(&bodies), [0, 0]);
    }

    #[test]
    fn a_cavity_belongs_to_the_smallest_body_around_it() {
        let bodies = nested(&[
            ([0.0; 3], [20.0; 3], false),
            ([1.0; 3], [19.0; 3], true),
            ([4.0; 3], [12.0; 3], false),
            ([6.0; 3], [8.0; 3], true),
        ]);
        assert_eq!(cavities(&bodies), [1, 1]);
        assert!((volume(&bodies[0]) - 8000.0).abs() < 1e-6);
        assert!((volume(&bodies[1]) - 512.0).abs() < 1e-6);
    }

    #[test]
    fn an_inward_shell_in_the_notch_of_a_body_is_a_solid() {
        // In mid-air, then standing on the same ground plane as the body.
        for (from, to) in [([5.0; 3], [7.0; 3]), ([5.0, 5.5, 0.0], [5.4, 5.9, 2.0])] {
            let bodies = beside_notch(from, to);
            assert_eq!(summary(&bodies), [(8, true), (6, true)]);
            assert_eq!(cavities(&bodies), [0, 0]);
            assert!(volume(&bodies[1]) > 0.1);
        }
    }

    fn beside_notch(from: Point, to: Point) -> Vec<Body> {
        // An L-shaped body whose outline box is around the other shell, but not its material.
        let outline = [
            [0., 0.],
            [10., 0.],
            [10., 3.],
            [3., 3.],
            [3., 10.],
            [0., 10.],
        ];
        let mut points: Vec<Point> = Vec::new();
        for z in [0.0, 10.0] {
            points.extend(outline.map(|[x, y]| [x, y, z]));
        }
        let mut faces = vec![vec![(0..6).rev().collect()], vec![(6..12).collect()]];
        faces.extend((0..6).map(|i| vec![vec![i, (i + 1) % 6, (i + 1) % 6 + 6, i + 6]]));
        let mut inner = box_faces(12);
        inner.iter_mut().for_each(|face| face[0].reverse());
        faces.extend(inner);
        points.extend(corners(from, to));
        mapped(&shape(&points, &faces))
    }

    #[test]
    fn cavity_work_is_limited_even_when_nothing_is_around_anything() {
        let shells: Vec<Shell> = (0..2000)
            .map(|index| Shell {
                faces: vec![Bounded {
                    face: Face {
                        outer: vec![[0.0; 3]; 3],
                        ..Face::default()
                    },
                    edges: Vec::new(),
                    tag: None,
                    hidden: false,
                    front: None,
                    back: None,
                    placed: None,
                    flipped: false,
                    known: OnceCell::new(),
                    sound: None,
                    source: 0,
                }],
                closed: Ok(Closed {
                    volume: 1.0,
                    inward: index % 2 == 0,
                    low: [f64::from(index); 3],
                    high: [f64::from(index) + 0.5; 3],
                }),
            })
            .collect();
        assert!(holders(&shells, &mut 0).is_ok());
        let mut nearly = MOST_CAVITY_WORK - 500_000;
        assert!(holders(&shells, &mut nearly).is_err());
    }

    /// A hollow box with one corner raised by 1 mm, the faces of the hollow red in front and blue
    /// behind.
    fn bent_hollow(corner: usize) -> Vec<Body> {
        let mut points = corners([0.0; 3], [10.0; 3]);
        points.extend(corners([4.0; 3], [6.0; 3]));
        points[corner][2] += 1.0 / MM_PER_INCH;
        let mut faces = box_faces(0);
        faces.extend(box_faces(8).into_iter().map(|mut face| {
            face[0].reverse();
            face
        }));
        let definition = shape(&points, &faces);
        let model = &SkpModel::default();
        let tags = &Tags::new(model);
        let look = Look::new(model, tags);
        let outlines = Outlines::new(&definition);
        let mut faces: Vec<Bounded> = definition
            .faces
            .values()
            .enumerate()
            .map(|face| Bounded::new(&outlines, face, &look).unwrap())
            .collect();
        for face in faces.iter_mut().skip(6) {
            (face.front, face.back) = (Some(RED), Some(BLUE));
        }
        let mut budget = Budget::new(&Limits::default());
        let none = (&HashSet::new(), loops::SHORT);
        bodies(&definition, faces, none, tags, &mut budget).unwrap()
    }

    #[test]
    fn a_box_not_looked_at_to_the_end_for_slabs_is_counted() {
        let definition = shape(&corners([0.0; 3], [10.0; 3]), &box_faces(0));
        let model = &SkpModel::default();
        let tags = &Tags::new(model);
        let look = Look::new(model, tags);
        let outlines = Outlines::new(&definition);
        let found = |work: slabs::Work| {
            let faces = definition.faces.values().enumerate();
            let faces = faces.map(|face| Bounded::new(&outlines, face, &look).unwrap());
            let mut budget = Budget::new(&Limits::default());
            budget.slab_work = Some(work);
            let none = (&HashSet::new(), loops::SHORT);
            let made = bodies(&definition, faces.collect(), none, tags, &mut budget).unwrap();
            assert!(made.len() == 1 && made[0].closed);
            (
                made[0].slabs.is_some(),
                budget.slab_work.unwrap().unchecked(),
            )
        };
        assert_eq!(found(slabs::Work::new()), (true, 0));
        let (much, enough) = (1_000_000, loops::MOST_COMPARED);
        assert_eq!(found(slabs::Work::with(much, enough)), (true, 0));
        // With too few steps from the start or on the way, and with too few comparisons.
        assert_eq!(found(slabs::Work::with(0, enough)), (false, 1));
        assert_eq!(found(slabs::Work::with(60, enough)), (false, 1));
        assert_eq!(found(slabs::Work::with(much, 3)), (false, 1));
    }

    /// [`finish`] the long way: the joins are made first, and made anew from a copy of the faces
    /// when one of them has a flaw.
    fn finish_anew(
        definition: &Definition,
        shell: Shell,
        hollows: Vec<Vec<Bounded>>,
        (stuck, limit): (&HashSet<EntityId>, f64),
        tags: &Tags,
        budget: &mut Budget,
        out: &mut Vec<Body>,
    ) {
        let open = shell.closed.err();
        let kept = (shell.faces.clone(), hollows.clone());
        let faces = coplanar(shell.faces, open.is_none(), limit, &budget.compare_left);
        let hollows: Vec<_> = hollows
            .into_iter()
            .map(|hollow| coplanar(hollow, true, limit, &budget.compare_left))
            .collect();
        let shells = std::iter::once(&faces).chain(&hollows);
        let flaws: Vec<_> = shells.map(|faces| worst(faces.iter(), stuck)).collect();
        if flaws.iter().all(Option::is_none) {
            out.push(super::body(definition, faces, hollows, open, tags, budget).unwrap());
            return;
        }
        let (faces, hollows) = kept;
        let flaw = flaws[0].or_else(|| flaws.iter().flatten().copied().min_by_key(|flaw| flaw.0));
        let whole = |(reason, at)| Open::whole(reason, at);
        let open = open.or_else(|| flaw.map(whole));
        let faces = coplanar(as_in_file(faces), false, limit, &budget.compare_left);
        out.push(super::body(definition, faces, Vec::new(), open, tags, budget).unwrap());
        for (mut hollow, &flaw) in hollows.into_iter().zip(&flaws[1..]) {
            let faces = if flaw.is_none() {
                hollow.iter_mut().for_each(Bounded::flip);
                coplanar(hollow, true, limit, &budget.compare_left)
            } else {
                coplanar(as_in_file(hollow), false, limit, &budget.compare_left)
            };
            let open = flaw.map(whole);
            out.push(super::body(definition, faces, Vec::new(), open, tags, budget).unwrap());
        }
    }

    /// Three squares in a row, each cut in two triangles, painted behind on some, with a corner
    /// `lifted` and one brought `near` to another.
    fn strip(lifted: f64, near: f64) -> Vec<Bounded> {
        let mut points: Vec<Point> = (0..8)
            .map(|i| [f64::from(i / 2), f64::from(i % 2), 0.0])
            .collect();
        points[7][2] = lifted;
        points[5] = [1.0 + near, 1.0, 0.0];
        let faces: Vec<_> = [0, 2, 4]
            .iter()
            .flat_map(|i| [vec![vec![*i, i + 2, i + 3]], vec![vec![*i, i + 3, i + 1]]])
            .chain([vec![vec![6, 4, 5, 7]]])
            .collect();
        let definition = shape(&points, &faces);
        let model = &SkpModel::default();
        let tags = &Tags::new(model);
        let look = Look::new(model, tags);
        let outlines = Outlines::new(&definition);
        let made = definition.faces.values();
        let made = made
            .enumerate()
            .map(|face| Bounded::new(&outlines, face, &look).unwrap());
        let mut made: Vec<_> = made.collect();
        made[1].back = Some(RED);
        made
    }

    #[test]
    fn joins_found_once_are_the_same_as_when_found_again() {
        let definition = Definition::default();
        let model = &SkpModel::default();
        let tags = &Tags::new(model);
        let fault = Open::whole(OpenReason::OneSided, [0.0; 3]);
        let stuck = HashSet::from([1]);
        let mut seen = HashSet::new();
        for case in 0..96 {
            let on = |bit: usize| (case >> bit) & 1 == 1;
            let faces = strip(if on(0) { 0.1 } else { 0.0 }, if on(1) { 0.0 } else { 1.0 });
            let mut hollows = Vec::new();
            let solid = on(2);
            if solid && on(3) {
                let mut hollow = strip(if on(4) { 0.1 } else { 0.0 }, 1.0);
                hollow.iter_mut().for_each(Bounded::flip);
                hollows.push(hollow);
            }
            let shell = |mut faces: Vec<Bounded>| {
                if solid {
                    faces.iter_mut().skip(3).for_each(Bounded::flip);
                }
                let closed = Closed {
                    volume: 1.0,
                    inward: false,
                    low: [0.0; 3],
                    high: [1.0; 3],
                };
                Shell {
                    faces,
                    closed: if solid { Ok(closed) } else { Err(fault) },
                }
            };
            let none = HashSet::new();
            let short = (if case >= 64 { &stuck } else { &none }, loops::SHORT);
            // With little left, and with more than it takes.
            for most in (0..200).chain([loops::MOST_COMPARED]) {
                let budget = || {
                    let budget = Budget::new(&Limits::default());
                    budget.compare_left.set(most);
                    budget
                };
                let (mut one, mut two) = (budget(), budget());
                let (mut bodies, mut wanted) = (Vec::new(), Vec::new());
                let (first, second) = (shell(faces.clone()), shell(faces.clone()));
                let copy = hollows.clone();
                finish(&definition, first, copy, short, tags, &mut one, &mut bodies).unwrap();
                let copy = hollows.clone();
                finish_anew(
                    &definition,
                    second,
                    copy,
                    short,
                    tags,
                    &mut two,
                    &mut wanted,
                );
                assert_eq!(bodies, wanted, "{case} {most}");
                assert_eq!(one.compare_left, two.compare_left, "{case} {most}");
                assert_eq!(one.sound, two.sound, "{case} {most}");
                // Counting with what is known of joined faces, and without.
                let part = Part {
                    bodies,
                    ..Part::default()
                };
                let parts = std::slice::from_ref(&part);
                let count = |sound: &[(usize, usize)], left: &std::cell::Cell<usize>| {
                    (loops::count(parts, &[], sound, left), left.get())
                };
                let known = count(&one.sound, &one.compare_left);
                assert_eq!(known, count(&[], &two.compare_left), "{case} {most}");
                seen.insert((one.sound.is_empty(), part.bodies.len(), known.0));
            }
        }
        assert!(
            seen.iter().any(|&(none, ..)| !none) && seen.len() > 4,
            "{seen:?}"
        );
    }

    #[test]
    fn a_placement_with_an_unknown_tag_counts_each_time() {
        let mut model = SkpModel::default();
        let boxed = shape(&corners([0.0; 3], [1.0; 3]), &box_faces(0));
        model.definitions.insert(1, Definition { id: 1, ..boxed });
        let placed = |layer: &str, scale| openskp::Instance {
            ref_idx: Some(1),
            layer: layer.into(),
            matrix: vec![
                1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, scale,
            ],
            ..Default::default()
        };
        model.root_mut().instances = vec![placed("99", 1.0), placed("", 1.0), placed("99", 2.0)];
        let doc = document(&model, &Limits::default()).unwrap();
        assert!(doc.instances.iter().all(|placed| placed.layer.is_none()));
        assert_eq!((doc.unnamed_placement_tags, doc.unnamed_drawn_tags), (2, 0));
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        assert_eq!(rigid.unnamed_placement_tags, 2);
    }

    const RED: Paint = Paint {
        color: [255, 0, 0, 255],
        material: 0,
    };
    const BLUE: Paint = Paint {
        color: [0, 0, 255, 255],
        material: 1,
    };

    fn colored(body: &Body, color: Paint) -> bool {
        body.faces
            .iter()
            .all(|face| (face.color, face.material) == (Some(color.color), Some(color.material)))
    }

    #[test]
    fn a_body_remembers_how_each_cavity_shows() {
        let mut points = corners([0.0; 3], [10.0; 3]);
        points.extend(corners([4.0; 3], [6.0; 3]));
        let mut faces = box_faces(0);
        faces.extend(box_faces(8).into_iter().map(|mut face| {
            face[0].reverse();
            face
        }));
        let mut definition = shape(&points, &faces);
        for (id, face) in &mut definition.faces {
            face.hidden = *id >= 6;
        }
        let bodies = mapped(&definition);
        assert!(!bodies[0].hidden);
        let cavity = &bodies[0].cavities[0];
        assert_eq!((&cavity.layer, cavity.hidden), (&None, true));
    }

    #[test]
    fn a_sound_cavity_of_a_bent_body_is_a_solid_of_its_own() {
        let bodies = bent_hollow(7);
        assert_eq!(summary(&bodies), [(6, false), (6, true)]);
        assert_eq!(cavities(&bodies), [0, 0]);
        assert_eq!(bodies[0].open.unwrap().reason, OpenReason::BentFace);
        // Turned outward, what faces out is the back in the file.
        assert!((volume(&bodies[1]) - 8.0).abs() < 1e-6);
        assert!(colored(&bodies[1], BLUE));
    }

    #[test]
    fn a_bent_cavity_keeps_its_direction_and_its_front_paint() {
        let bodies = bent_hollow(15);
        assert_eq!(summary(&bodies), [(6, false), (6, false)]);
        assert_eq!(cavities(&bodies), [0, 0]);
        assert!(bodies.iter().all(|body| body.open.is_some()));
        assert!(volume(&bodies[1]) < -7.0);
        assert!(colored(&bodies[1], RED));
    }

    #[test]
    fn a_hole_through_a_box_is_kept_and_closed() {
        let mut points = corners([0.0; 3], [3.0; 3]);
        points.extend(corners([1.0, 1.0, 0.0], [2.0, 2.0, 3.0]));
        let mut faces = box_faces(0);
        faces.extend(box_faces(8).into_iter().skip(2));
        for reversed in [false, true] {
            let mut faces = faces.clone();
            for (face, mut hole) in [(0, vec![8, 9, 11, 10]), (1, vec![12, 14, 15, 13])] {
                if reversed {
                    hole.reverse();
                }
                faces[face].push(hole);
            }
            let bodies = mapped(&shape(&points, &faces));
            assert_eq!(summary(&bodies), [(10, true)]);
            assert!((volume(&bodies[0]) - 24.0).abs() < 1e-6);
            let holes: Vec<_> = bodies[0].faces.iter().map(|f| f.holes.len()).collect();
            assert_eq!(holes, [1, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        }
    }

    #[test]
    fn transforms_become_column_major_millimeters_with_the_scale_folded_in() {
        let rows = [1., 2., 3., 4., 5., 6., 7., 8., 9., 1., 2., 3.];
        let mut scaled = rows.to_vec();
        scaled.push(2.0);
        let expected = [
            2., 8., 14., 0., 4., 10., 16., 0., 6., 12., 18., 0., 50.8, 101.6, 152.4, 1.,
        ];
        let got = transform(&scaled).unwrap();
        for (got, want) in got.iter().zip(expected) {
            assert!((got - want).abs() < 1e-9, "{got} is not {want}");
        }
        assert_eq!(transform(&[]).unwrap(), IDENTITY);
        assert!(transform(&rows).is_ok());
        assert!(transform(&rows[..9]).is_err());
        scaled[4] = f64::NAN;
        assert!(transform(&scaled).is_err());
    }

    /// A model whose definition 1 holds `copies` placements of definition 2, and so on down.
    fn chain(levels: i64, copies: usize, last: Option<i64>) -> SkpModel {
        let place = |id| openskp::Instance {
            ref_idx: Some(id),
            ..Default::default()
        };
        let mut model = SkpModel::default();
        model.root_mut().instances.push(place(1));
        for id in 1..=levels {
            let below = if id < levels { Some(id + 1) } else { last };
            let definition = Definition {
                id,
                instances: below.map(|id| vec![place(id); copies]).unwrap_or_default(),
                ..Default::default()
            };
            model.definitions.insert(id, definition);
        }
        model
    }

    #[test]
    fn nested_placements_share_parts_and_name_their_parent() {
        let doc = document(&chain(3, 2, None), &Limits::default()).unwrap();
        assert_eq!(doc.parts.len(), 3);
        let parents: Vec<_> = doc.instances.iter().map(|i| (i.part, i.parent)).collect();
        assert_eq!(
            parents,
            [
                (0, None),
                (1, Some(0)),
                (2, Some(1)),
                (2, Some(1)),
                (1, Some(0)),
                (2, Some(4)),
                (2, Some(4)),
            ]
        );
    }

    #[test]
    fn runaway_nesting_is_refused() {
        let limits = Limits::default();
        assert!(matches!(
            document(&chain(40, 2, None), &limits),
            Err(Error::TooComplex { .. })
        ));
        assert!(matches!(
            document(&chain(500, 1, None), &limits),
            Err(Error::TooComplex { .. })
        ));
        for last in [1, 3, 99] {
            assert!(matches!(
                document(&chain(3, 1, Some(last)), &limits),
                Err(Error::Unreadable(_))
            ));
        }
    }

    #[test]
    fn a_partly_read_file_is_refused() {
        let mut model = SkpModel::default();
        model.unread_root_entities = 2;
        assert_eq!(
            document(&model, &Limits::default()),
            Err(Error::Incomplete { unread: 2 })
        );
    }

    #[test]
    fn a_group_that_is_placed_nowhere_is_refused() {
        let mut model = chain(2, 1, None);
        let group = Definition {
            id: 90,
            is_group: true,
            ..Definition::default()
        };
        model.definitions.insert(90, group);
        assert_eq!(
            document(&model, &Limits::default()),
            Err(Error::Incomplete { unread: 1 })
        );
    }

    #[test]
    fn a_broken_boundary_is_refused() {
        let points = corners([0.0; 3], [1.0; 3]);
        let whole = shape(&points, &box_faces(0));
        assert!(untagged(&whole).is_ok());
        let refused = |change: &dyn Fn(&mut Definition)| {
            let mut broken = whole.clone();
            change(&mut broken);
            match untagged(&broken) {
                Err(Error::Unreadable(why)) => why,
                other => panic!("{other:?}"),
            }
        };
        let first = |d: &mut Definition| d.faces.values_mut().next().unwrap().loops[0].clone();
        let missing_edge = refused(&|d| {
            let id = first(d)[0].edge_id;
            d.edges.remove(&id);
        });
        assert!(missing_edge.contains("missing edge"), "{missing_edge}");
        let gap = refused(&|d| {
            d.faces.values_mut().next().unwrap().loops[0].remove(1);
        });
        assert!(gap.contains("not a closed loop"), "{gap}");
        let missing_vertex = refused(&|d| {
            d.vertices.remove(&1);
        });
        assert!(
            missing_vertex.contains("missing vertex"),
            "{missing_vertex}"
        );
        let no_length = refused(&|d| {
            let id = first(d)[0].edge_id;
            let edge = d.edges.get_mut(&id).unwrap();
            edge.v2_id = edge.v1_id;
        });
        assert!(no_length.contains("no length"), "{no_length}");
        let not_a_number = refused(&|d| d.vertices.get_mut(&1).unwrap().x = f64::NAN);
        assert!(
            not_a_number.contains("no usable position"),
            "{not_a_number}"
        );
    }

    #[test]
    fn long_names_in_many_copies_are_refused() {
        let mut model = chain(10, 2, None);
        let deepest = model.definitions.get_mut(&9).unwrap();
        for placement in &mut deepest.instances {
            placement.name = "x".repeat(1 << 20);
        }
        assert!(matches!(
            document(&model, &Limits::default()),
            Err(Error::TooComplex { .. })
        ));
    }

    #[test]
    fn pictures_are_left_out() {
        let mut model = chain(1, 1, None);
        model.definitions.get_mut(&1).unwrap().is_image = true;
        let doc = document(&model, &Limits::default()).unwrap();
        let mut expected = Document::default();
        expected.left_out.pictures = 1;
        assert_eq!(doc, expected);
    }

    #[test]
    fn many_copies_of_many_pictures_are_refused() {
        let mut model = chain(2, 2000, None);
        let placement = model.root().instances[0].clone();
        model.root_mut().instances = vec![placement; 2000];
        model.definitions.get_mut(&2).unwrap().is_image = true;
        assert!(matches!(
            document(&model, &Limits::default()),
            Err(Error::TooComplex { .. })
        ));
    }

    /// A box in a group, in a model with the tags `Layer0`, `Legs`, and `Notes` (switched off).
    fn tagged(change: impl FnOnce(&mut Definition, &mut openskp::Instance)) -> Document {
        let mut model = chain(1, 0, None);
        for (name, hidden) in [("Layer0", false), ("Legs", false), ("Notes", true)] {
            model.layers.push(openskp::Layer {
                name: name.into(),
                hidden,
                ..Default::default()
            });
        }
        let mut boxed = shape(&corners([0.0; 3], [1.0; 3]), &box_faces(0));
        boxed.id = 1;
        let mut placement = model.root().instances[0].clone();
        change(&mut boxed, &mut placement);
        model.definitions.insert(1, boxed);
        model.root_mut().instances = vec![placement];
        document(&model, &Limits::default()).unwrap()
    }

    fn body(doc: &Document) -> (Option<&str>, bool) {
        let body = &doc.parts[0].bodies[0];
        (body.layer.as_deref(), body.hidden)
    }

    #[test]
    fn a_placement_keeps_its_tag_and_is_hidden_through_it() {
        for (layer, tag, hide, hidden) in [
            ("", None, false, false),
            ("", None, true, true),
            ("Layer0", None, false, false),
            ("Legs", Some("Legs"), false, false),
            ("Notes", Some("Notes"), false, true),
            ("Lost", None, false, false),
        ] {
            let doc = tagged(|_, placement| {
                placement.layer = layer.into();
                placement.hidden = hide;
            });
            let placed = &doc.instances[0];
            assert_eq!(
                (placed.layer.as_deref(), placed.hidden),
                (tag, hidden),
                "{layer}"
            );
            assert_eq!(body(&doc), (None, false), "{layer}");
            assert_eq!(doc.unnamed_placement_tags, usize::from(layer == "Lost"));
            let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
            assert_eq!(rigid.unnamed_placement_tags, doc.unnamed_placement_tags);
        }
    }

    #[test]
    fn a_body_has_a_tag_only_when_all_its_faces_do() {
        let all = tagged(|boxed, _| {
            boxed
                .faces
                .values_mut()
                .for_each(|f| f.layer = "Legs".into())
        });
        assert_eq!(body(&all), (Some("Legs"), false));
        let but_one = tagged(|boxed, _| {
            let faces = boxed.faces.values_mut().skip(1);
            faces.for_each(|f| f.layer = "Legs".into());
        });
        assert_eq!(body(&but_one), (None, false));
    }

    #[test]
    fn a_body_is_hidden_only_when_all_its_faces_are() {
        // Some hidden one by one, the rest through their tag.
        let hide = |face: &mut openskp::Face| match face.id % 2 {
            0 => face.hidden = true,
            _ => face.layer = "Notes".into(),
        };
        let all = tagged(|boxed, _| boxed.faces.values_mut().for_each(hide));
        assert_eq!(body(&all), (None, true));
        let but_one = tagged(|boxed, _| boxed.faces.values_mut().skip(1).for_each(hide));
        assert_eq!(body(&but_one), (None, false));
    }

    #[test]
    fn faces_in_older_files_get_their_tag_by_number() {
        use openskp::create::{create, FaceOptions, GroupOptions, LayerOptions};

        let mut skp = create();
        let off = LayerOptions {
            hidden: true,
            ..Default::default()
        };
        let notes = skp.add_layer("Notes", &off).unwrap();
        let mut group = skp.add_group(&GroupOptions::default()).unwrap();
        let points = corners([0.0; 3], [1.0; 3]);
        for face in box_faces(0) {
            let face: Vec<Point> = face[0].iter().map(|&corner| points[corner]).collect();
            let options = FaceOptions {
                layer: Some(notes),
                ..Default::default()
            };
            group.add_face(&face, &options).unwrap();
        }
        group.close().unwrap();
        let doc = crate::read(&skp.to_bytes().unwrap(), &Limits::default()).unwrap();
        assert_eq!(body(&doc), (Some("Notes"), true));
        assert_eq!(doc.unnamed_tags, 0);
    }

    #[test]
    fn faces_with_a_number_that_no_tag_has_are_counted() {
        let numbered = |id| {
            tagged(|boxed, _| {
                boxed.faces.values_mut().for_each(|f| f.layer_id = Some(id));
            })
        };
        assert_eq!(body(&numbered(8)), (None, false));
        assert_eq!([0, 8].map(|id| numbered(id).unnamed_tags), [0, 6]);
    }

    #[test]
    fn one_long_tag_name_on_many_copies_is_refused() {
        let mut model = chain(2, 100, None);
        let name = "x".repeat(1000);
        model.layers.push(openskp::Layer {
            name: name.clone(),
            ..Default::default()
        });
        let copies = &mut model.definitions.get_mut(&1).unwrap().instances;
        copies.iter_mut().for_each(|copy| copy.layer = name.clone());
        let limits = Limits {
            max_name_bytes: 99_999,
            ..Limits::default()
        };
        let refused = document(&model, &limits);
        assert!(matches!(refused, Err(Error::TooComplex { .. })));
    }
}
