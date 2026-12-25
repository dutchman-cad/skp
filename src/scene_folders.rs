//! The tags a scene hides through tag folders. OpenSKP gives only those that a scene hides
//! themselves, so what is in a hidden folder would seem to show.
//!
//! The record of a scene has a list of folder IDs in the form of its list of tag IDs, and a folder
//! has its ID in the form of that of a tag.
//!
//! The list of the section planes that cut in a scene has that form, too. OpenSKP gives the first
//! one alone, and nothing for a list that is empty, missing, or damaged, so we look at it here.

use std::collections::{HashMap, HashSet};

use openskp::model::Page;

use crate::folders::{
    first, number, Records, DEEPEST, FOLDER, FOLDERS_INSIDE, FOLDER_TREE, ID, IDS, MOST, TAG,
    TAGS_INSIDE, TAG_LIST, TAG_MANAGER, TAG_NAME,
};
use crate::scenes::MOST_SCENES;

/// The records on the way to the scenes. There can be more than one of the last two.
const MODEL: u16 = 0xF401;
const SCENES: u16 = 0x0702;
const SCENE_LISTS: u16 = 0x606D;
const SCENE_LIST: u16 = 0x616D;

const SCENE: u16 = 0x4871;
const HIDDEN_FOLDERS: u16 = 0x5971;
const CUTTING: u16 = 0x5171;

/// How many folders, and tags in them, may be looked at for all scenes together.
const MOST_WORK: usize = 4_000_000;

/// What each scene hides through folders, and whether its cut is certain.
#[derive(Default)]
pub(crate) struct ByScene {
    /// The names of all tags.
    names: Vec<String>,
    /// For each scene up to the bound, places in `names`, or `None` where its folders can't be
    /// read.
    scenes: Vec<Option<Vec<usize>>>,
    /// For each scene there is, whether its list of section planes is whole and has one at most.
    cuts: Vec<bool>,
    /// Some scene hides a folder.
    any: bool,
}

pub(crate) fn read(model: &[u8]) -> ByScene {
    let (lists, cuts): (Vec<&[u8]>, Vec<bool>) = scenes(model).into_iter().unzip();
    if lists.iter().all(|list| list.is_empty()) {
        return ByScene {
            cuts,
            ..ByScene::default()
        };
    }
    let tree = first(model, MODEL).and_then(Tree::new);
    let mut left = MOST_WORK;
    let listed = lists.iter().take(MOST_SCENES);
    let scenes = listed.map(|list| {
        if list.is_empty() {
            return Some(Vec::new());
        }
        let tree = tree.as_ref()?;
        left = left.checked_sub(tree.folders.len() + tree.tags.len())?;
        Some(tree.hidden(&ids(list)?))
    });
    let scenes = scenes.collect();
    ByScene {
        scenes,
        names: tree.map(|tree| tree.names).unwrap_or_default(),
        cuts,
        any: true,
    }
}

/// The list of hidden folders of each scene, and whether its cut is certain. The scenes are found
/// just as OpenSKP finds them, so that both have the same ones in the same order.
fn scenes(model: &[u8]) -> Vec<(&[u8], bool)> {
    let node = first(model, MODEL).and_then(|model| first(model, SCENES));
    let mut found = Vec::new();
    for (_, lists) in items(node.unwrap_or_default(), SCENE_LISTS) {
        for (_, list) in items(lists, SCENE_LIST) {
            for (_, scene) in items(list, SCENE) {
                if whole(scene) {
                    let folders = first(scene, HIDDEN_FOLDERS).unwrap_or_default();
                    let cut = first(scene, CUTTING).is_some_and(one_at_most);
                    found.push((folders, cut));
                }
            }
        }
    }
    found
}

/// Whether there are records here, and all of them fit and have a tag. OpenSKP passes over
/// everything in what isn't so.
fn whole(bytes: &[u8]) -> bool {
    let mut records = Records(bytes);
    !bytes.is_empty() && records.all(|record| record.is_some_and(|(tag, _)| tag != 0))
}

/// The records with this tag.
fn items(bytes: &[u8], wanted: u16) -> impl Iterator<Item = (u16, &[u8])> {
    let bytes = if whole(bytes) { bytes } else { &[] };
    let records = Records(bytes).flatten();
    records.filter(move |&(tag, _)| tag == wanted)
}

/// IDs, each after its length in one byte.
fn ids(mut list: &[u8]) -> Option<HashSet<u64>> {
    let mut found = HashSet::new();
    while let Some((&length, rest)) = list.split_first() {
        let (id, rest) = rest.split_at_checked(length.into())?;
        found.insert(number(id)?);
        list = rest;
    }
    Some(found)
}

/// Whether a list of such IDs is whole and has one at most.
fn one_at_most(list: &[u8]) -> bool {
    list.split_first().is_none_or(|(&length, id)| {
        // An empty ID is none.
        id.len() == usize::from(length) && number(id).is_some()
    })
}

struct Folder {
    id: Option<u64>,
    /// The folder that holds it, which comes earlier.
    parent: Option<usize>,
}

struct Tree {
    folders: Vec<Folder>,
    /// The tags in folders, as places in `names`, each with the folder that names it. Sorted, so
    /// that a tag named in several folders has them side by side.
    tags: Vec<(usize, usize)>,
    names: Vec<String>,
}

impl Tree {
    /// The folders of a model, or `None` if they are damaged, nest too deep, or are too many.
    fn new(model: &[u8]) -> Option<Tree> {
        let mut inside = TAG_MANAGER.iter().skip(1);
        let manager = inside.try_fold(model, |inside, &tag| first(inside, tag))?;
        let mut names = Vec::new();
        let mut by_id = HashMap::new();
        for record in Records(first(manager, TAG_LIST)?) {
            let (TAG, tag) = record? else {
                continue;
            };
            if let (Some(name), Some(id)) = (first(tag, TAG_NAME), own_id(tag)) {
                by_id.insert(id, names.len());
                names.push(String::from_utf8_lossy(name).into_owned());
            }
        }
        let mut folders = Vec::new();
        let mut tags = Vec::new();
        let mut left = MOST;
        let root = first(first(manager, FOLDER_TREE)?, FOLDER)?;
        let mut open = vec![(root, 0, None)];
        while let Some((folder, depth, parent)) = open.pop() {
            if depth > DEEPEST {
                return None;
            }
            let index = folders.len();
            // SketchUp doesn't show the outermost folder, so no scene hides it.
            let id = own_id(folder).filter(|_| depth > 0);
            folders.push(Folder { id, parent });
            for record in Records(folder) {
                match record? {
                    (FOLDERS_INSIDE, inside) => {
                        for record in Records(inside) {
                            let (FOLDER, folder) = record? else {
                                continue;
                            };
                            left = left.checked_sub(1)?;
                            open.push((folder, depth + 1, Some(index)));
                        }
                    }
                    (TAGS_INSIDE, inside) => {
                        for id in ids(inside)? {
                            left = left.checked_sub(1)?;
                            tags.extend(by_id.get(&id).map(|&name| (name, index)));
                        }
                    }
                    _ => {}
                }
            }
        }
        tags.sort_unstable();
        Some(Tree {
            folders,
            tags,
            names,
        })
    }

    /// The tags that are out of sight when the folders with these IDs are hidden. One in several
    /// folders is so when all of them are, as in [`crate::folders`].
    fn hidden(&self, ids: &HashSet<u64>) -> Vec<usize> {
        let mut hidden: Vec<bool> = Vec::with_capacity(self.folders.len());
        for folder in &self.folders {
            let itself = folder.id.is_some_and(|id| ids.contains(&id));
            let above = folder.parent.and_then(|parent| hidden.get(parent));
            let above = above.copied().unwrap_or(false);
            hidden.push(itself || above);
        }
        let folder_hidden = |&(_, folder): &(usize, usize)| hidden.get(folder) == Some(&true);
        let tags = self.tags.chunk_by(|a, b| a.0 == b.0);
        let tags = tags.filter(|folders| folders.iter().all(folder_hidden));
        tags.filter_map(|folders| folders.first().map(|&(tag, _)| tag))
            .collect()
    }
}

/// The ID in the record of a tag or a folder.
fn own_id(record: &[u8]) -> Option<u64> {
    number(first(first(record, IDS)?, ID)?)
}

impl ByScene {
    /// Whether the cut of each scene is certain. Nothing when OpenSKP has another number of them,
    /// as which scene is which isn't known then.
    pub(crate) fn certain_cuts(&self, scenes: usize) -> &[bool] {
        if scenes == self.cuts.len() {
            &self.cuts
        } else {
            &[]
        }
    }

    /// Adds the tags in hidden folders to those each scene hides. Stops once more than `most`
    /// bytes of names are added, as they then count past the limit on names when they are mapped.
    /// Returns for each scene whether it hides folders that could not be read.
    pub(crate) fn hide(&self, pages: &mut [Page], most: usize) -> Vec<bool> {
        let mut unread = vec![false; pages.len()];
        if !self.any {
            return unread;
        }
        // Which scene is which isn't known then.
        let same = pages.len() == self.cuts.len();
        let mut used = 0_usize;
        let scenes = self.scenes.iter().zip(pages).zip(&mut unread);
        for ((tags, page), unread) in scenes {
            if page.use_hidden_layers() == Some(false) {
                continue;
            }
            let Some(tags) = tags.as_ref().filter(|_| same) else {
                *unread = true;
                continue;
            };
            let mut more = Vec::new();
            {
                let known = page.hidden_layers.iter().map(String::as_str);
                let mut known: HashSet<&str> = known.collect();
                for name in tags.iter().filter_map(|&tag| self.names.get(tag)) {
                    if used <= most && known.insert(name) {
                        used = used.saturating_add(name.len());
                        more.push(name.clone());
                    }
                }
            }
            page.hidden_layers.extend(more);
            if used > most {
                break;
            }
        }
        unread
    }
}
