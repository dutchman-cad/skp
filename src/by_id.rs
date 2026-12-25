//! The corners and edges of a definition by their numbers. Every face names each of its edges, and
//! every edge its corners, so they are looked up more often than anything else in a file.

use std::collections::BTreeMap;

use openskp::{Definition, Edge, EntityId, Vertex};

/// How many places a table may have for each thing in it. Numbers farther apart than that are
/// looked up in the tree they came in.
const MOST_PLACES: usize = 8;

/// Things by their numbers.
enum ById<'a, T> {
    /// The things from the number `first` on, with `None` for a number that has none.
    Table {
        first: EntityId,
        places: Vec<Option<&'a T>>,
    },
    Tree(&'a BTreeMap<EntityId, T>),
}

impl<'a, T> ById<'a, T> {
    fn new(all: &'a BTreeMap<EntityId, T>) -> Self {
        let table = || {
            let (&first, _) = all.first_key_value()?;
            let (&last, _) = all.last_key_value()?;
            let after = usize::try_from(last.checked_sub(first)?).ok()?;
            let count = after.checked_add(1)?;
            if count > all.len().saturating_mul(MOST_PLACES) {
                return None;
            }
            let mut places = vec![None; count];
            for (&id, thing) in all {
                *places.get_mut(place(first, id)?)? = Some(thing);
            }
            Some(ById::Table { first, places })
        };
        table().unwrap_or(ById::Tree(all))
    }

    fn get(&self, id: EntityId) -> Option<&'a T> {
        match self {
            ById::Table { first, places } => places.get(place(*first, id)?).copied().flatten(),
            ById::Tree(all) => all.get(&id),
        }
    }
}

/// Where the thing of this number is in a table that starts with the number `first`.
fn place(first: EntityId, id: EntityId) -> Option<usize> {
    usize::try_from(id.checked_sub(first)?).ok()
}

/// What the boundaries of the faces of a definition are made of.
pub(crate) struct Outlines<'a> {
    edges: ById<'a, Edge>,
    vertices: ById<'a, Vertex>,
}

impl<'a> Outlines<'a> {
    pub(crate) fn new(definition: &'a Definition) -> Self {
        Outlines {
            edges: ById::new(&definition.edges),
            vertices: ById::new(&definition.vertices),
        }
    }

    pub(crate) fn edge(&self, id: EntityId) -> Option<&'a Edge> {
        self.edges.get(id)
    }

    pub(crate) fn vertex(&self, id: EntityId) -> Option<&'a Vertex> {
        self.vertices.get(id)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// Whether these numbers get a table, after a look at each of them and at others.
    fn in_table(ids: &[EntityId]) -> bool {
        let all: BTreeMap<EntityId, usize> = ids.iter().copied().zip(0..).collect();
        let by_id = ById::new(&all);
        let beside = ids
            .iter()
            .flat_map(|&id| [id.saturating_sub(1), id, id.saturating_add(1)]);
        for id in beside.chain([EntityId::MIN, -1, 0, 1, EntityId::MAX]) {
            assert_eq!(by_id.get(id), all.get(&id), "{id} of {ids:?}");
        }
        matches!(by_id, ById::Table { .. })
    }

    #[test]
    fn everything_is_found_by_its_number_and_nothing_by_another() {
        assert!(!in_table(&[]));
        assert!(in_table(&[7]));
        assert!(in_table(&[EntityId::MIN]));
        assert!(in_table(&[EntityId::MAX, EntityId::MAX - 1]));
        assert!(in_table(&[-3, 4, 0, 5]));
        // As far apart as two may be, and one more.
        assert!(in_table(&[1, 16]));
        assert!(!in_table(&[1, 17]));
        assert!(!in_table(&[EntityId::MIN, EntityId::MAX]));
        assert!(!in_table(&[0, 1, 2, EntityId::MAX]));
    }
}
