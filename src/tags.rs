//! SketchUp's tags, called layers before 2020: their names, and which are switched off.

use std::cell::Cell;
use std::collections::HashMap;

use openskp::{EntityId, SkpModel};

use crate::loops::MOST_COMPARED;
use crate::{Error, Limits};

/// What SketchUp calls the tag of everything that has none.
const UNTAGGED: [&str; 2] = ["Layer0", "Untagged"];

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
        // Faces in files from before SketchUp 2021 give only the number of their tag. Edges give
        // both the number and the name.
        let definitions = std::iter::once(model.root()).chain(model.definitions.values());
        let by_id = definitions
            .flat_map(|definition| definition.edges.values())
            .filter_map(|edge| Some((edge.layer_id?, *by_name.get(&edge.layer)?)))
            .collect();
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

    /// Whether a face has a tag, but one whose name is not known.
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
}

/// What a file has used up of the limits that count over the whole of it.
pub(crate) struct Budget {
    /// Bytes of names copied into the document. Every placed copy and every body holds its own,
    /// so one long name in a small file can add up to more than fits in memory.
    used: usize,
    limit: usize,
    /// Steps spent to match cavities to bodies.
    pub(crate) cavity_work: usize,
    /// Steps spent to check cylinders, when they are asked for.
    pub(crate) cylinder_work: Option<usize>,
    /// Whether wires are asked for.
    pub(crate) wires: bool,
    /// Edges that are in a wire, and wires with a tag that has no known name. Counted, not limited.
    pub(crate) wire_edges: usize,
    pub(crate) unnamed_wires: usize,
    /// Faces with a tag that has no known name. Counted, not limited.
    pub(crate) unnamed_tags: usize,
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
            cavity_work: 0,
            cylinder_work: None,
            wires: false,
            wire_edges: 0,
            unnamed_wires: 0,
            unnamed_tags: 0,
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
                what: "bytes of component and tag names",
                limit: self.limit as u64,
            });
        }
        Ok(Some(name.to_owned()))
    }
}
