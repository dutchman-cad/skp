//! What a file holds that is not read, counted so that the caller can tell the user.

use std::collections::HashSet;
use std::fmt;

use openskp::{Definition, Edge, EntityId, SkpModel};

use crate::Part;
use crate::{dimensions, guides, header, notes};

/// How much of what a file holds is left out of the [`Document`](crate::Document), by kind.
///
/// Each count is of things as the file holds them: something in a component counts once, however
/// often the component is placed. The model root and the placed components are looked in. What is
/// in a component placed nowhere is not counted apart from the component. Hidden things count too.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// Materials with a texture that are painted on a face, on either side, or on a placement.
    /// Only the base color of such a material is kept.
    pub textures: usize,
    /// Imported pictures (SketchUp's Image objects).
    pub pictures: usize,
    /// Edges that no face uses, and that are in no [`Wire`](crate::Wire) either. There are wires
    /// only with [`Options::wires`](crate::Options::wires). Each straight segment counts, those of
    /// arcs and circles too.
    pub edges: usize,
    /// Texts and labels, as far as OpenSKP reads them, about a point that can't be found. The
    /// others are in [`Part::notes`](crate::Part::notes).
    pub texts: usize,
    /// Linear dimensions with an end that OpenSKP can't find, or a line held to a direction we
    /// don't know. The others are in [`Part::dimensions`](crate::Part::dimensions). OpenSKP doesn't
    /// read those of radius and diameter, which are not counted.
    pub dimensions: usize,
    /// Guide lines and guide points without a usable place or direction. The others are in
    /// [`Part::guides`](crate::Part::guides).
    pub guides: usize,
    /// Section planes without a usable place or direction. The others are in
    /// [`Part::section_planes`](crate::Part::section_planes).
    pub section_planes: usize,
    /// Saved scenes past 10,000, and those that OpenSKP can't read in a file from before SketchUp
    /// 2021, by the number the file gives. The others are in
    /// [`Document::scenes`](crate::Document::scenes). In [`Error::NoFaces`](crate::Error::NoFaces),
    /// which returns no document, every one of them.
    pub scenes: usize,
    /// Components, not groups, that are placed neither at the model root nor in anything placed
    /// there.
    pub unplaced_components: usize,
}

/// The edges of a definition that no face uses, in the order of their numbers.
pub(crate) fn loose(definition: &Definition) -> impl Iterator<Item = &Edge> {
    let loops = definition.faces.values().flat_map(|face| &face.loops);
    let mut used: Vec<EntityId> = loops.flatten().map(|used| used.edge_id).collect();
    used.sort_unstable();
    // Both are in order now, so going through them once side by side is enough.
    let mut used = used.into_iter().peekable();
    let edges = definition.edges.iter().filter(move |&(&id, _)| {
        while used.next_if(|&other| other < id).is_some() {}
        used.peek() != Some(&id)
    });
    edges.map(|(_, edge)| edge)
}

/// Everything but the scenes, which only [`crate::scenes`] knows about. All edges that
/// no face uses count, whether or not they are in a wire.
pub(crate) fn count(model: &SkpModel) -> LeftOut {
    let mut out = LeftOut::default();
    let older = header::says_older(&model.version);
    // Materials by their index, as several ids can name one.
    let mut textured = HashSet::new();
    let textured_index = |id: EntityId| -> Option<usize> {
        model.material_by_id(id)?.texture.as_ref()?;
        model.material_index(id)
    };
    // Each definition is looked in once, when it is first found to be placed.
    let mut placed = HashSet::new();
    let mut next = vec![model.root()];
    while let Some(definition) = next.pop() {
        out.add(definition, older);
        let faces = definition.faces.values();
        let painted = faces.flat_map(|face| [face.material_id, face.back_material_id]);
        textured.extend(painted.flatten().filter_map(textured_index));
        for placement in &definition.instances {
            let Some(id) = placement.ref_idx else {
                continue;
            };
            let Some(held) = model.definitions.get(&id) else {
                continue;
            };
            if held.is_image {
                out.pictures += 1;
                continue;
            }
            textured.extend(placement.material_id.and_then(textured_index));
            if placed.insert(id) {
                next.push(held);
            }
        }
    }
    out.textures = textured.len();
    let unplaced = model.definitions.iter().filter(|(id, definition)| {
        !definition.is_group && !definition.is_image && !placed.contains(*id)
    });
    out.unplaced_components = unplaced.count();
    out
}

impl LeftOut {
    /// These, and what parts return of the same kinds.
    pub(crate) fn and_returned(mut self, parts: &[Part]) -> LeftOut {
        for part in parts {
            self.texts += part.notes.len();
            self.dimensions += part.dimensions.len();
            self.guides += part.guides.len();
            self.section_planes += part.section_planes.len();
        }
        self
    }

    /// Adds what one definition holds itself.
    fn add(&mut self, definition: &Definition, older: bool) {
        self.edges += loose(definition).count();
        let texts = definition.texts.iter();
        self.texts += texts.filter(|text| notes::place(text).is_none()).count();
        // One with an end that can't be found is in the list only in files from before SketchUp
        // 2021, but is counted apart in all.
        let dimensions = &definition.dimensions;
        let whole = dimensions.iter().filter(|d| d.a.is_some() && d.b.is_some());
        let unresolved = dimensions.len() - whole.count();
        let lost = dimensions
            .iter()
            .filter(|dimension| dimensions::place(dimension, older).is_none());
        self.dimensions +=
            lost.count() + (definition.unresolved_dimension_count).saturating_sub(unresolved);
        let (guides, planes) = guides::lost(definition);
        self.guides += guides;
        self.section_planes += planes;
    }
}

/// The kinds there are any of, as in "42 edges, 2 texts, and 1 scene".
impl fmt::Display for LeftOut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kinds = [
            (self.edges, "edge", "edges"),
            (self.guides, "guide", "guides"),
            (self.dimensions, "dimension", "dimensions"),
            (self.texts, "text", "texts"),
            (self.section_planes, "section plane", "section planes"),
            (self.pictures, "picture", "pictures"),
            (self.textures, "texture", "textures"),
            (self.scenes, "scene", "scenes"),
            (
                self.unplaced_components,
                "component placed nowhere",
                "components placed nowhere",
            ),
        ];
        let found: Vec<String> = kinds
            .iter()
            .filter(|(count, ..)| *count > 0)
            .map(|&(count, one, many)| format!("{count} {}", if count == 1 { one } else { many }))
            .collect();
        match found.as_slice() {
            [] => f.write_str("nothing"),
            [only] => f.write_str(only),
            [first, second] => write!(f, "{first} and {second}"),
            [rest @ .., last] => write!(f, "{}, and {last}", rest.join(", ")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placement(of: EntityId) -> openskp::Instance {
        openskp::Instance {
            ref_idx: Some(of),
            ..Default::default()
        }
    }

    /// A definition with a triangle and one more edge, which no face uses.
    fn triangle(id: EntityId) -> Definition {
        let mut definition = Definition {
            id,
            ..Default::default()
        };
        for edge in 1..=4 {
            let edge = openskp::Edge {
                id: edge,
                v1_id: edge,
                v2_id: edge + 1,
                ..Default::default()
            };
            definition.edges.insert(edge.id, edge);
        }
        let used = |edge_id| openskp::CoEdge {
            edge_id,
            orientation: 1,
        };
        let face = openskp::Face {
            loops: vec![vec![used(1), used(2), used(3)]],
            ..Default::default()
        };
        definition.faces.insert(1, face);
        definition
    }

    #[test]
    fn the_loose_edges_are_those_in_no_loop() {
        let mut state = 1_u64;
        let mut below = |count: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % count
        };
        let (mut loose_edges, mut others) = (0, 0);
        for _ in 0..300 {
            let mut definition = Definition::default();
            for _ in 0..below(30) {
                let id = below(40) as EntityId - 20;
                let edge = Edge {
                    id,
                    ..Default::default()
                };
                definition.edges.insert(id, edge);
            }
            // Some use an edge that is not there, and many use the same one.
            for id in 0..below(5) as EntityId {
                let mut around = || {
                    let used = (0..below(6)).map(|_| openskp::CoEdge {
                        edge_id: below(44) as EntityId - 22,
                        orientation: 1,
                    });
                    used.collect::<Vec<_>>()
                };
                let face = openskp::Face {
                    loops: vec![around(), around()],
                    ..Default::default()
                };
                definition.faces.insert(id, face);
            }
            let loops = definition.faces.values().flat_map(|face| &face.loops);
            let used: HashSet<EntityId> = loops.flatten().map(|used| used.edge_id).collect();
            let edges = definition.edges.keys().copied();
            let wanted: Vec<EntityId> = edges.filter(|id| !used.contains(id)).collect();
            let found: Vec<EntityId> = loose(&definition).map(|edge| edge.id).collect();
            assert_eq!(found, wanted);
            loose_edges += found.len();
            others += definition.edges.len() - found.len();
        }
        assert!(loose_edges > 200 && others > 200, "{loose_edges} {others}");
    }

    #[test]
    fn a_part_counts_once_however_often_it_is_placed() {
        let mut model = SkpModel::default();
        let mut part = triangle(1);
        part.instances = vec![placement(2)];
        model.definitions.insert(1, part);
        let mut picture = triangle(2);
        picture.is_image = true;
        model.definitions.insert(2, picture);
        model.root_mut().instances = vec![placement(1); 3];
        let expected = LeftOut {
            edges: 1,
            pictures: 1,
            ..LeftOut::default()
        };
        assert_eq!(count(&model), expected);
    }

    #[test]
    fn components_placed_nowhere_count_and_what_they_hold_does_not() {
        let mut model = SkpModel::default();
        let mut unused = triangle(1);
        unused.instances = vec![placement(2), placement(3)];
        model.definitions.insert(1, unused);
        model.definitions.insert(2, triangle(2));
        let mut group = triangle(3);
        group.is_group = true;
        model.definitions.insert(3, group);
        let expected = LeftOut {
            unplaced_components: 2,
            ..LeftOut::default()
        };
        assert_eq!(count(&model), expected);
    }

    #[test]
    fn a_dimension_with_a_lost_end_counts_once_listed_or_not() {
        let whole = openskp::Dimension {
            a: Some([0.0; 3]),
            b: Some([1.0; 3]),
            ..Default::default()
        };
        let lost = openskp::Dimension {
            b: None,
            ..whole.clone()
        };
        for listed in [vec![whole.clone(), lost], vec![whole]] {
            let mut model = SkpModel::default();
            model.root_mut().dimensions = listed;
            model.root_mut().unresolved_dimension_count = 1;
            assert_eq!(count(&model).dimensions, 1);
        }
    }

    #[test]
    fn the_kinds_are_listed_in_words() {
        let mut left = LeftOut {
            edges: 42,
            ..LeftOut::default()
        };
        assert_eq!(left.to_string(), "42 edges");
        left.scenes = 1;
        assert_eq!(left.to_string(), "42 edges and 1 scene");
        left.texts = 2;
        assert_eq!(left.to_string(), "42 edges, 2 texts, and 1 scene");
    }
}
