//! What SketchUp's tag folders hide. Since SketchUp 2021 tags can sit in folders, and folders in
//! folders, and a hidden folder hides everything with a tag in it. OpenSKP gives only what is
//! hidden through the tag itself.
//!
//! The model holds a list of the tags, and beside it a folder that stands for the whole list. A
//! folder record holds its name, whether it is hidden (1, as for a tag), the folders in it, and the
//! IDs of the tags in it, each after its length in one byte.

use std::collections::{HashMap, HashSet};

use openskp::SkpModel;

use crate::records::split;

/// The records on the way to the list of tags and to the folders.
pub(crate) const TAG_MANAGER: [u16; 3] = [0xF401, 0xF801, 0x983A];
pub(crate) const TAG_LIST: u16 = 0x993A;
pub(crate) const FOLDER_TREE: u16 = 0x9B3A;

pub(crate) const TAG: u16 = 0x8C3C;
pub(crate) const TAG_NAME: u16 = 0x8D3C;
pub(crate) const IDS: u16 = 0xDC05;
pub(crate) const ID: u16 = 0xDE05;

pub(crate) const FOLDER: u16 = 0x803E;
const FOLDER_HIDDEN: u16 = 0x823E;
pub(crate) const FOLDERS_INSIDE: u16 = 0x833E;
pub(crate) const TAGS_INSIDE: u16 = 0x843E;

/// How deep folders may nest, and how many folders and tags in them there may be.
pub(crate) const DEEPEST: usize = 100;
pub(crate) const MOST: usize = 1_000_000;

/// The records in some bytes, one after another. `None` once, at the end, where one doesn't fit.
pub(crate) struct Records<'a>(pub(crate) &'a [u8]);

impl<'a> Iterator for Records<'a> {
    type Item = Option<(u16, &'a [u8])>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.0.is_empty() {
            return None;
        }
        let found = split(self.0);
        self.0 = found.map_or(&[][..], |(_, _, next)| next);
        Some(found.map(|(tag, inside, _)| (tag, inside)))
    }
}

/// What the first record with this tag holds.
pub(crate) fn first(bytes: &[u8], wanted: u16) -> Option<&[u8]> {
    let mut records = Records(bytes).flatten();
    records.find(|&(tag, _)| tag == wanted).map(|found| found.1)
}

pub(crate) fn number(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let add = |sum, &byte: &u8| sum << 8 | u64::from(byte);
    Some(bytes.iter().rev().fold(0, add))
}

/// What the folders hide.
#[derive(Default)]
pub(crate) struct Hidden {
    /// The names of the tags in hidden folders, at any depth.
    names: HashSet<String>,
    /// The folders are damaged, nest too deep, or are too many, and then hide nothing, or one has a
    /// mark that is not known, and shows.
    pub(crate) unread: bool,
}

pub(crate) fn read(model: &[u8]) -> Hidden {
    let mut inside = TAG_MANAGER.iter();
    let manager = inside.try_fold(model, |inside, &tag| first(inside, tag));
    let tree = manager.and_then(|manager| Some((manager, first(manager, FOLDER_TREE)?)));
    match tree {
        Some((manager, tree)) if !tree.is_empty() => {
            let mut unknown = false;
            let names = names(manager, tree, &mut unknown);
            Hidden {
                unread: unknown || names.is_none(),
                names: names.unwrap_or_default(),
            }
        }
        _ => Hidden::default(),
    }
}

fn names(manager: &[u8], tree: &[u8], unknown: &mut bool) -> Option<HashSet<String>> {
    let ids = ids_in_folders(first(tree, FOLDER)?, unknown)?;
    if !ids.values().any(|&hidden| hidden) {
        return Some(HashSet::new());
    }
    // Tags are looked up by name after this, so of tags that share one, all must be hidden.
    let mut names = HashMap::new();
    for record in Records(first(manager, TAG_LIST)?) {
        let (TAG, tag) = record? else {
            continue;
        };
        let Some(name) = first(tag, TAG_NAME) else {
            continue;
        };
        let id = first(tag, IDS).and_then(|ids| number(first(ids, ID)?));
        let hidden = id.is_some_and(|id| ids.get(&id) == Some(&true));
        *names
            .entry(String::from_utf8_lossy(name).into_owned())
            .or_insert(true) &= hidden;
    }
    let hidden = names.into_iter().filter(|&(_, hidden)| hidden);
    Some(hidden.map(|(name, _)| name).collect())
}

/// The IDs of the tags in folders, and whether every folder that names one is hidden, by itself or
/// through one that holds it. A mark other than 0 and 1 is `unknown`.
fn ids_in_folders(root: &[u8], unknown: &mut bool) -> Option<HashMap<u64, bool>> {
    let mut found = HashMap::new();
    let mut left = MOST;
    // Each with the number of folders that hold it, and whether one of those is hidden.
    let mut open = vec![(root, 0, false)];
    while let Some((folder, depth, hidden)) = open.pop() {
        if depth > DEEPEST {
            return None;
        }
        // SketchUp doesn't show the outermost folder, so a mark there has no known meaning.
        let mark = first(folder, FOLDER_HIDDEN).filter(|_| depth > 0);
        *unknown |= mark.is_some_and(|mark| mark != [0] && mark != [1]);
        let hidden = hidden || mark == Some(&[1][..]);
        for record in Records(folder) {
            match record? {
                (FOLDERS_INSIDE, inside) => {
                    for record in Records(inside) {
                        let (FOLDER, folder) = record? else {
                            continue;
                        };
                        left = left.checked_sub(1)?;
                        open.push((folder, depth + 1, hidden));
                    }
                }
                (TAGS_INSIDE, mut ids) => {
                    while let Some((&length, rest)) = ids.split_first() {
                        let (id, rest) = rest.split_at_checked(length.into())?;
                        left = left.checked_sub(1)?;
                        *found.entry(number(id)?).or_insert(true) &= hidden;
                        ids = rest;
                    }
                }
                _ => {}
            }
        }
    }
    Some(found)
}

/// Marks the tags with these names as hidden, as if each were hidden itself.
pub(crate) fn hide(model: &mut SkpModel, hidden: &Hidden) {
    for tag in &mut model.layers {
        tag.hidden |= hidden.names.contains(&tag.name);
    }
}
