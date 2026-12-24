//! Counts the faces whose hiding or tag is lost, because it is kept for a whole shell only.

use crate::map::Bounded;
use crate::tags::Tags;

/// The tag all these faces have, and whether they are all hidden.
pub(crate) fn alike(faces: &[Bounded]) -> (Option<usize>, bool) {
    let tag = faces.first().and_then(|bounded| bounded.tag);
    let shared = faces.iter().all(|bounded| bounded.tag == tag);
    let hidden = faces.iter().all(|bounded| bounded.hidden);
    (tag.filter(|_| shared), hidden)
}

/// For the shells of one part, before their faces are joined: how many faces of the file are hidden
/// in a shell that is not, and how many have a named tag in a shell that has none.
pub(crate) fn count<'a>(
    shells: impl Iterator<Item = &'a [Bounded]>,
    tags: &Tags,
) -> (usize, usize) {
    let (mut hidden, mut tagged) = (Vec::new(), Vec::new());
    for faces in shells {
        let (tag, all_hidden) = alike(faces);
        if !all_hidden {
            let some = faces.iter().filter(|bounded| bounded.hidden);
            hidden.extend(some.map(|bounded| bounded.source));
        }
        if tags.name(tag).is_none() {
            let named = |bounded: &&Bounded| tags.name(bounded.tag).is_some();
            tagged.extend(faces.iter().filter(named).map(|bounded| bounded.source));
        }
    }
    (different(hidden), different(tagged))
}

/// How many faces of the file these are. One that was split is there for each of its pieces.
pub(crate) fn different(mut sources: Vec<usize>) -> usize {
    sources.sort_unstable();
    sources.dedup();
    sources.len()
}

#[cfg(test)]
mod tests {
    use openskp::{Definition, EntityId, Face, Instance, Layer, SkpModel};

    use crate::map::tests::{box_faces, corners, shape};
    use crate::{Document, Limits, Options};

    /// The definition placed at each of `scales`, the last time hidden, in a model with the tags
    /// `Layer0`, `Legs`, `Arms`, and `Notes` (switched off).
    fn placed(mut definition: Definition, scales: &[f64]) -> Document {
        let mut model = SkpModel::default();
        for name in ["Layer0", "Legs", "Arms", "Notes"] {
            model.layers.push(Layer {
                name: name.into(),
                hidden: name == "Notes",
                ..Default::default()
            });
        }
        definition.id = 1;
        model.definitions.insert(1, definition);
        for (index, &scale) in scales.iter().enumerate() {
            model.root_mut().instances.push(Instance {
                ref_idx: Some(1),
                matrix: vec![
                    1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, scale,
                ],
                hidden: index + 1 == scales.len(),
                ..Default::default()
            });
        }
        crate::map::document(&model, &Limits::default(), &Options::default()).unwrap()
    }

    /// A box, with `change` made to each face by its number.
    fn boxed(change: impl Fn(EntityId, &mut Face)) -> Document {
        let mut definition = shape(&corners([0.0; 3], [1.0; 3]), &box_faces(0));
        for (id, face) in &mut definition.faces {
            change(*id, face);
        }
        placed(definition, &[1.0])
    }

    fn counts(doc: &Document) -> (usize, usize) {
        (doc.shown_hidden_faces, doc.untagged_faces)
    }

    fn look(doc: &Document) -> (Option<&str>, bool) {
        let body = &doc.parts[0].bodies[0];
        (body.layer.as_deref(), body.hidden)
    }

    #[test]
    fn hidden_faces_count_when_their_shell_shows() {
        let one = boxed(|id, face| face.hidden = id == 2);
        assert_eq!((counts(&one), look(&one)), ((1, 0), (None, false)));
        let all = boxed(|_, face| face.hidden = true);
        assert_eq!((counts(&all), look(&all)), ((0, 0), (None, true)));
    }

    #[test]
    fn a_face_on_a_hidden_tag_counts_as_both() {
        let one = boxed(|id, face| {
            if id == 2 {
                face.layer = "Notes".into();
            }
        });
        assert_eq!((counts(&one), look(&one)), ((1, 1), (None, false)));
        let all = boxed(|_, face| face.layer = "Notes".into());
        assert_eq!((counts(&all), look(&all)), ((0, 0), (Some("Notes"), true)));
    }

    #[test]
    fn faces_whose_tags_differ_count() {
        let two = boxed(|id, face| face.layer = if id < 2 { "Legs" } else { "Arms" }.into());
        assert_eq!((counts(&two), look(&two)), ((0, 6), (None, false)));
        let one = boxed(|id, face| face.layer = if id < 1 { "Legs" } else { "Layer0" }.into());
        assert_eq!((counts(&one), look(&one)), ((0, 1), (None, false)));
        let all = boxed(|_, face| face.layer = "Legs".into());
        assert_eq!((counts(&all), look(&all)), ((0, 0), (Some("Legs"), false)));
    }

    #[test]
    fn a_face_with_an_unnamed_tag_counts_as_that_alone() {
        let doc = boxed(|id, face| face.layer = if id < 2 { "Lost" } else { "Legs" }.into());
        assert_eq!((counts(&doc), doc.unnamed_tags), ((0, 4), 2));
    }

    #[test]
    fn a_cavity_is_a_shell_of_its_own() {
        let mut points = corners([0.0; 3], [10.0; 3]);
        points.extend(corners([4.0; 3], [6.0; 3]));
        let mut faces = box_faces(0);
        let mut inner = box_faces(8);
        inner.iter_mut().for_each(|face| face[0].reverse());
        faces.extend(inner);
        for (first, wanted) in [(6, (0, 0)), (7, (5, 5))] {
            let mut definition = shape(&points, &faces);
            for (_, face) in definition.faces.iter_mut().filter(|(id, _)| **id >= first) {
                face.layer = "Notes".into();
            }
            let doc = placed(definition, &[1.0]);
            assert_eq!(counts(&doc), wanted);
            let cavity = &doc.parts[0].bodies[0].cavities[0];
            assert_eq!(cavity.hidden, first == 6);
        }
    }

    #[test]
    fn a_part_placed_at_two_sizes_counts_once() {
        let mut definition = shape(&corners([0.0; 3], [1.0; 3]), &box_faces(0));
        definition.faces.get_mut(&2).unwrap().layer = "Notes".into();
        let doc = placed(definition, &[1.0, 2.0]);
        assert_eq!((doc.parts.len(), counts(&doc)), (1, (1, 1)));
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        assert_eq!((rigid.parts.len(), counts(&rigid)), (2, (1, 1)));
    }

    #[test]
    fn faces_that_are_joined_count_as_in_the_file() {
        let mut faces = box_faces(0);
        faces.pop();
        faces.extend([vec![vec![1, 3, 7]], vec![vec![1, 7, 5]]]);
        let mut definition = shape(&corners([0.0; 3], [1.0; 3]), &faces);
        for id in [5, 6] {
            definition.faces.get_mut(&id).unwrap().hidden = true;
        }
        let doc = placed(definition, &[1.0]);
        assert_eq!(doc.parts[0].bodies[0].faces.len(), 6);
        assert_eq!(counts(&doc), (2, 0));
    }

    #[test]
    fn a_face_that_is_split_counts_once() {
        // Two squares that meet at a corner, drawn as one face, each with a flap.
        let points = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 4.0, 0.0],
            [8.0, 4.0, 0.0],
            [8.0, 8.0, 0.0],
            [4.0, 8.0, 0.0],
            [0.0, 4.0, 0.0],
            [2.0, 0.0, 3.0],
            [8.0, 6.0, 3.0],
        ];
        let faces = [
            vec![vec![0, 1, 2, 3, 4, 5, 2, 6]],
            vec![vec![1, 0, 7]],
            vec![vec![4, 3, 8]],
        ];
        let mut definition = shape(&points, &faces);
        let pinched = definition.faces.get_mut(&0).unwrap();
        (pinched.hidden, pinched.layer) = (true, "Legs".into());
        let doc = placed(definition, &[1.0]);
        assert_eq!(doc.parts[0].bodies.len(), 2);
        assert_eq!(counts(&doc), (1, 1));
    }
}
