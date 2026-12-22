//! Maps the parsed file into a [`Document`]: inches to millimeters, loops to points, component
//! definitions to parts, and placements to instances.

use std::collections::{BTreeMap, HashMap};

use openskp::{CoEdge, Definition, EntityId, SkpModel};

use crate::{Body, Document, Error, Face, Instance, Limits, Part, Point};

/// SketchUp stores every length in inches, whatever unit the model displays.
const MM_PER_INCH: f64 = 25.4;

const IDENTITY: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

pub(crate) fn document(model: &SkpModel, limits: &Limits) -> Result<Document, Error> {
    if model.unread_root_entities > 0 {
        return Err(Error::Incomplete {
            unread: model.unread_root_entities,
        });
    }
    let mut doc = Document::default();
    if !model.root().faces.is_empty() {
        doc.root = Some(0);
        doc.parts.push(part(model.root(), "Model")?);
    }
    place(model, limits, &mut doc)?;
    Ok(doc)
}

/// One placement still to visit.
struct Pending<'a> {
    placement: &'a openskp::Instance,
    parent: Option<usize>,
    depth: usize,
}

/// Walks the placements from the model root, parents before children and in file order, adding a
/// part the first time a definition is placed.
fn place(model: &SkpModel, limits: &Limits, doc: &mut Document) -> Result<(), Error> {
    let mut parts: HashMap<EntityId, usize> = HashMap::new();
    let mut stack = Vec::new();
    push_children(model.root(), None, 1, doc, limits, &mut stack)?;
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
                doc.parts.push(part(definition, &definition.name)?);
                parts.insert(definition.id, doc.parts.len() - 1);
                doc.parts.len() - 1
            }
        };
        if contains_itself(doc, index, next.parent) {
            return Err(unreadable("a component contains itself"));
        }
        let placed = doc.instances.len();
        doc.instances.push(Instance {
            part: index,
            parent: next.parent,
            name: Some(next.placement.name.clone()).filter(|name| !name.is_empty()),
            transform: transform(&next.placement.matrix)?,
            hidden: next.placement.hidden,
        });
        push_children(
            definition,
            Some(placed),
            next.depth + 1,
            doc,
            limits,
            &mut stack,
        )?;
    }
    Ok(())
}

fn push_children<'a>(
    definition: &'a Definition,
    parent: Option<usize>,
    depth: usize,
    doc: &Document,
    limits: &Limits,
    stack: &mut Vec<Pending<'a>>,
) -> Result<(), Error> {
    // Counted before they are stored: components nested in components multiply, so a small file
    // can describe more placements than fit in memory.
    let total = doc.instances.len() + stack.len() + definition.instances.len();
    if total > limits.max_instances {
        return Err(Error::TooComplex {
            what: "placed components",
            limit: limits.max_instances as u64,
        });
    }
    let children = definition.instances.iter().rev();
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

fn part(definition: &Definition, name: &str) -> Result<Part, Error> {
    let source: Vec<&openskp::Face> = definition.faces.values().collect();
    let mut faces = Vec::with_capacity(source.len());
    for face in &source {
        faces.push(Some(map_face(definition, face)?));
    }
    let bodies = pieces(&source)
        .into_iter()
        .map(|piece| Body {
            faces: piece
                .faces
                .iter()
                .filter_map(|&index| faces.get_mut(index).and_then(Option::take))
                .collect(),
            closed: piece.closed,
            layer: None,
            hidden: false,
        })
        .collect();
    Ok(Part {
        name: name.to_owned(),
        bodies,
    })
}

fn map_face(definition: &Definition, face: &openskp::Face) -> Result<Face, Error> {
    let mut loops = face.loops.iter().map(|edges| boundary(definition, edges));
    let outer = loops
        .next()
        .ok_or_else(|| unreadable("a face has no boundary"))??;
    Ok(Face {
        outer,
        holes: loops.collect::<Result<_, _>>()?,
        color: None,
    })
}

/// The points of one loop, in order, after checking that each edge starts where the last ended.
fn boundary(definition: &Definition, edges: &[CoEdge]) -> Result<Vec<Point>, Error> {
    if edges.len() < 3 {
        return Err(unreadable("a face boundary has fewer than three edges"));
    }
    let ends = edges
        .iter()
        .map(|used| {
            let edge = definition
                .edges
                .get(&used.edge_id)
                .ok_or_else(|| unreadable("a face names a missing edge"))?;
            Ok(if used.orientation < 0 {
                (edge.v2_id, edge.v1_id)
            } else {
                (edge.v1_id, edge.v2_id)
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let next = ends.iter().cycle().skip(1);
    if ends.iter().zip(next).any(|(edge, next)| edge.1 != next.0) {
        return Err(unreadable("a face boundary is not a closed loop"));
    }
    ends.iter()
        .map(|(start, _)| {
            let vertex = definition
                .vertices
                .get(start)
                .ok_or_else(|| unreadable("an edge names a missing vertex"))?;
            let point = [vertex.x, vertex.y, vertex.z].map(|value| value * MM_PER_INCH);
            if point.iter().all(|value| value.is_finite()) {
                Ok(point)
            } else {
                Err(unreadable("a vertex has no usable position"))
            }
        })
        .collect()
}

/// Faces that hang together through shared edges.
struct Piece {
    faces: Vec<usize>,
    closed: bool,
}

/// Splits faces into connected pieces, in the order of each piece's first face. A piece is closed
/// when every one of its edges joins exactly two different faces, with nothing patched.
fn pieces(faces: &[&openskp::Face]) -> Vec<Piece> {
    let mut uses: BTreeMap<EntityId, Vec<usize>> = BTreeMap::new();
    for (index, face) in faces.iter().enumerate() {
        for used in face.loops.iter().flatten() {
            uses.entry(used.edge_id).or_default().push(index);
        }
    }
    let mut groups = Groups::new(faces.len());
    for users in uses.values() {
        for pair in users.windows(2) {
            if let [a, b] = pair {
                groups.join(*a, *b);
            }
        }
    }
    let mut order: BTreeMap<usize, Piece> = BTreeMap::new();
    for index in 0..faces.len() {
        order
            .entry(groups.first(index))
            .or_insert(Piece {
                faces: Vec::new(),
                closed: true,
            })
            .faces
            .push(index);
    }
    for users in uses.values() {
        let joins_two = matches!(users.as_slice(), [a, b] if a != b);
        if !joins_two {
            if let Some(piece) = users
                .first()
                .and_then(|&index| order.get_mut(&groups.first(index)))
            {
                piece.closed = false;
            }
        }
    }
    order.into_values().collect()
}

/// Union-find over face indices; each group is named by its lowest index.
struct Groups(Vec<usize>);

impl Groups {
    fn new(count: usize) -> Self {
        Groups((0..count).collect())
    }

    fn first(&mut self, mut index: usize) -> usize {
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

    fn join(&mut self, a: usize, b: usize) {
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
mod tests {
    use super::*;

    fn face(edges: &[EntityId]) -> openskp::Face {
        openskp::Face {
            loops: vec![edges
                .iter()
                .map(|&edge_id| CoEdge {
                    edge_id,
                    orientation: 1,
                })
                .collect()],
            ..Default::default()
        }
    }

    fn closed(faces: &[openskp::Face]) -> Vec<(usize, bool)> {
        pieces(&faces.iter().collect::<Vec<_>>())
            .iter()
            .map(|piece| (piece.faces.len(), piece.closed))
            .collect()
    }

    /// A tetrahedron's four faces over edges 1 to 6.
    fn tetrahedron(first: EntityId) -> Vec<openskp::Face> {
        [[0, 1, 2], [0, 3, 4], [1, 4, 5], [2, 5, 3]]
            .iter()
            .map(|edges| face(&edges.map(|edge| edge + first)))
            .collect()
    }

    #[test]
    fn a_shell_is_closed_only_when_every_edge_joins_two_faces() {
        let mut faces = tetrahedron(1);
        assert_eq!(closed(&faces), [(4, true)]);
        faces.pop();
        assert_eq!(closed(&faces), [(3, false)]);
    }

    #[test]
    fn a_wall_inside_a_shell_keeps_it_open() {
        let mut faces = tetrahedron(1);
        faces.push(face(&[1, 2, 3]));
        assert_eq!(closed(&faces), [(5, false)]);
    }

    #[test]
    fn separate_pieces_are_separate_bodies() {
        let mut faces = tetrahedron(1);
        faces.push(face(&[20, 21, 22]));
        faces.extend(tetrahedron(10));
        assert_eq!(closed(&faces), [(4, true), (1, false), (4, true)]);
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
        let model = SkpModel {
            unread_root_entities: 2,
            ..Default::default()
        };
        assert_eq!(
            document(&model, &Limits::default()),
            Err(Error::Incomplete { unread: 2 })
        );
    }

    #[test]
    fn a_broken_boundary_is_refused() {
        let mut model = SkpModel::default();
        model.root_mut().faces.insert(1, face(&[1, 2, 3]));
        assert!(matches!(
            document(&model, &Limits::default()),
            Err(Error::Unreadable(_))
        ));
    }
}
