//! SketchUp's tags, called layers before 2020: their names, and which are switched off.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use openskp::{EntityId, SkpModel};

use crate::cells::Cells;
use crate::loops::MOST_COMPARED;
use crate::slabs;
use crate::{Error, Limits};

/// What SketchUp calls the tag of everything that has none.
const UNTAGGED: [&str; 2] = ["Layer0", "Untagged"];

/// The most further numbers of tags to look up. Faces with any other count as
/// [`Budget::unnamed_tags`].
const MOST_OTHER_NUMBERS: usize = 1000;

struct Tag {
    name: String,
    hidden: bool,
}

pub(crate) struct Tags {
    tags: Vec<Tag>,
    by_name: HashMap<String, usize>,
    by_id: HashMap<EntityId, usize>,
    untagged: Option<usize>,
}

impl Tags {
    pub(crate) fn new(model: &SkpModel) -> Self {
        let named = |layer: &openskp::Layer| Tag {
            name: layer.name.clone(),
            hidden: layer.hidden,
        };
        let tags: Vec<Tag> = model.layers.iter().map(named).collect();
        let mut by_name = HashMap::new();
        for (index, tag) in tags.iter().enumerate() {
            by_name.entry(tag.name.clone()).or_insert(index);
        }
        // Faces in files from before SketchUp 2021 give only the number of their tag. A tag comes
        // with one number, and can have more.
        let mut by_id: HashMap<_, _> = model
            .layers
            .iter()
            .enumerate()
            .filter_map(|(index, layer)| Some((layer.id?, index)))
            .collect();
        let definitions = std::iter::once(model.root()).chain(model.definitions.values());
        let numbers = definitions
            .flat_map(|definition| definition.faces.values())
            .filter(|face| face.layer.is_empty())
            .filter_map(|face| face.layer_id);
        let mut others = HashSet::new();
        for id in numbers {
            if others.len() == MOST_OTHER_NUMBERS {
                break;
            }
            if by_id.contains_key(&id) || !others.insert(id) {
                continue;
            }
            let named = model.layer_by_id(id);
            if let Some(&index) = named.and_then(|layer| by_name.get(&layer.name)) {
                by_id.insert(id, index);
            }
        }
        let untagged = UNTAGGED.iter().find_map(|name| by_name.get(*name).copied());
        Self {
            tags,
            by_name,
            by_id,
            untagged,
        }
    }

    pub(crate) fn named(&self, name: &str) -> Option<usize> {
        if name.is_empty() {
            return self.untagged;
        }
        self.by_name.get(name).copied()
    }

    pub(crate) fn of_face(&self, face: &openskp::Face) -> Option<usize> {
        match face.layer_id {
            Some(id) if face.layer.is_empty() && id != 0 => self.by_id.get(&id).copied(),
            _ => self.named(&face.layer),
        }
    }

    /// Whether a face has a tag number or name that no tag of the model has.
    pub(crate) fn unnamed(&self, face: &openskp::Face) -> bool {
        let numbered = face.layer_id.is_some_and(|id| id != 0);
        (numbered || !face.layer.is_empty()) && self.of_face(face).is_none()
    }

    /// The name to show, which the untagged have none of.
    pub(crate) fn name(&self, tag: Option<usize>) -> Option<&str> {
        let tag = tag.filter(|_| tag != self.untagged)?;
        self.tags.get(tag).map(|tag| tag.name.as_str())
    }

    pub(crate) fn hidden(&self, tag: Option<usize>) -> bool {
        tag.and_then(|tag| self.tags.get(tag))
            .is_some_and(|tag| tag.hidden)
    }

    /// The tag to show for a text, dimension, guide, or section plane that has this one, and whether
    /// it is hidden, by itself or through that tag. One with a tag that the model doesn't have is
    /// counted.
    pub(crate) fn drawn(
        &self,
        tag: &str,
        hidden: bool,
        budget: &mut Budget,
    ) -> Result<(Option<String>, bool), Error> {
        let found = self.named(tag);
        if found.is_none() && !tag.is_empty() {
            budget.unnamed_drawn_tags += 1;
        }
        Ok((budget.keep(self.name(found))?, hidden || self.hidden(found)))
    }
}

/// What a file has used up of the limits that count over the whole of it.
pub(crate) struct Budget {
    /// Bytes of names copied into the document. Every placed copy and every body holds its own,
    /// so one long name in a small file can add up to more than fits in memory.
    used: usize,
    limit: usize,
    /// Whether attributes are asked for, how many there are so far, and how many there may be.
    pub(crate) attributes: bool,
    attributes_used: usize,
    attribute_limit: usize,
    /// Steps spent to match cavities to bodies.
    pub(crate) cavity_work: usize,
    /// Steps spent to check cylinders and cones, when they are asked for.
    pub(crate) cylinder_work: Option<usize>,
    /// Steps spent to check parts of balls and rings. Counted apart, so that they never keep a
    /// cylinder from being found.
    pub(crate) turned_work: Option<usize>,
    /// Whether wires are asked for.
    pub(crate) wires: bool,
    /// Edges that are in a wire, and wires with a tag that the model doesn't have. Counted, not
    /// limited.
    pub(crate) wire_edges: usize,
    pub(crate) unnamed_wires: usize,
    /// What is left to look for slabs with, when they are asked for.
    pub(crate) slab_work: Option<slabs::Work>,
    /// Sides of faces looked at to find cells, when they are asked for.
    pub(crate) cell_work: Option<usize>,
    /// What was done to divide bodies into cells. Counted, not limited.
    pub(crate) cells: Cells,
    /// Faces with a tag that the model doesn't have. Counted, not limited.
    pub(crate) unnamed_tags: usize,
    /// The same for texts, dimensions, guides, and section planes.
    pub(crate) unnamed_drawn_tags: usize,
    /// The same for placements.
    pub(crate) unnamed_placement_tags: usize,
    /// Faces hidden in a shell that shows, and faces with a tag in a shell without one. Counted, not
    /// limited.
    pub(crate) shown_hidden_faces: usize,
    pub(crate) untagged_faces: usize,
    /// Steps spent to split bent faces.
    pub(crate) split_work: usize,
    /// Comparisons left to check the loops of faces with.
    pub(crate) compare_left: Cell<usize>,
    /// Faces too thin for a plane, and faces bent out of theirs. Counted, not limited.
    pub(crate) thin_faces: usize,
    pub(crate) bent_faces: usize,
    /// How many faces the bodies made so far have, and those of them known to be sound, as
    /// [`crate::loops::count`] takes them.
    pub(crate) made: usize,
    pub(crate) sound: Vec<(usize, usize)>,
}

impl Budget {
    pub(crate) fn new(limits: &Limits) -> Self {
        Self {
            used: 0,
            limit: limits.max_name_bytes,
            attributes: false,
            attributes_used: 0,
            attribute_limit: limits.max_attributes,
            cavity_work: 0,
            cylinder_work: None,
            wires: false,
            wire_edges: 0,
            unnamed_wires: 0,
            slab_work: None,
            cell_work: None,
            cells: Cells::default(),
            turned_work: None,
            unnamed_tags: 0,
            unnamed_drawn_tags: 0,
            unnamed_placement_tags: 0,
            shown_hidden_faces: 0,
            untagged_faces: 0,
            split_work: 0,
            compare_left: Cell::new(MOST_COMPARED),
            thin_faces: 0,
            bent_faces: 0,
            made: 0,
            sound: Vec::new(),
        }
    }

    pub(crate) fn keep<T: AsRef<str>>(&mut self, name: Option<T>) -> Result<Option<String>, Error> {
        let Some(name) = name else {
            return Ok(None);
        };
        let name = name.as_ref();
        self.used = self.used.saturating_add(name.len());
        if self.used > self.limit {
            return Err(Error::TooComplex {
                what: "bytes of names and texts",
                limit: self.limit as u64,
            });
        }
        Ok(Some(name.to_owned()))
    }

    /// [`Budget::keep`] for a text that the file may leave empty.
    pub(crate) fn stated(&mut self, text: &str) -> Result<Option<String>, Error> {
        self.keep(Some(text).filter(|text| !text.is_empty()))
    }

    /// [`Budget::keep`] for a text that is always there, if only empty.
    pub(crate) fn text(&mut self, text: &str) -> Result<String, Error> {
        Ok(self.keep(Some(text))?.unwrap_or_default())
    }

    /// Counts one more attribute, or set of them, before it is copied.
    pub(crate) fn attribute(&mut self) -> Result<(), Error> {
        self.attributes_used = self.attributes_used.saturating_add(1);
        if self.attributes_used > self.attribute_limit {
            return Err(Error::TooComplex {
                what: "attributes",
                limit: self.attribute_limit as u64,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openskp::{Face, Layer};

    /// A model with a tag of the number 7, and faces with only these numbers.
    fn numbered(numbers: impl Iterator<Item = EntityId>) -> SkpModel {
        let mut model = SkpModel::default();
        model.layers.push(Layer {
            name: "Roof".into(),
            id: Some(7),
            ..Default::default()
        });
        let mut definition = openskp::Definition::default();
        for (at, number) in numbers.enumerate() {
            let face = Face {
                layer_id: Some(number),
                ..Default::default()
            };
            definition.faces.insert(at as EntityId, face);
        }
        model.definitions.insert(1, definition);
        model
    }

    #[test]
    fn a_face_with_only_a_number_has_the_tag_of_that_number() {
        let model = numbered([7, 8].into_iter());
        let tags = Tags::new(&model);
        let mut names = model.definitions[&1].faces.values();
        assert_eq!(tags.name(tags.of_face(names.next().unwrap())), Some("Roof"));
        let other = names.next().unwrap();
        assert_eq!(tags.of_face(other), None);
        assert!(tags.unnamed(other));
    }

    #[test]
    fn many_unknown_numbers_leave_the_known_one() {
        let model = numbered((100..5000).chain([7]));
        let tags = Tags::new(&model);
        let last = model.definitions[&1].faces.values().last().unwrap();
        assert_eq!(tags.name(tags.of_face(last)), Some("Roof"));
    }
}
