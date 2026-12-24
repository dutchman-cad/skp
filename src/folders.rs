//! What SketchUp's tag folders hide. Since SketchUp 2021 tags can sit in folders, and folders in
//! folders, and a hidden folder hides everything with a tag in it. OpenSKP gives only what is
//! hidden through the tag itself.
//!
//! The model holds a list of the tags, and beside it a folder that stands for the whole list. A
//! folder record holds its name, whether it is hidden (1, as for a tag), the folders in it, and the
//! IDs of the tags in it, each after its length in one byte.

use std::collections::{HashMap, HashSet};

use openskp::internal::text;
use openskp::SkpModel;

use crate::records::split;

/// The records on the way to the list of tags and to the folders.
const TAG_MANAGER: [u16; 3] = [0xF401, 0xF801, 0x983A];
const TAG_LIST: u16 = 0x993A;
const FOLDER_TREE: u16 = 0x9B3A;

const TAG: u16 = 0x8C3C;
const TAG_NAME: u16 = 0x8D3C;
const IDS: u16 = 0xDC05;
const ID: u16 = 0xDE05;

const FOLDER: u16 = 0x803E;
const FOLDER_HIDDEN: u16 = 0x823E;
const FOLDERS_INSIDE: u16 = 0x833E;
const TAGS_INSIDE: u16 = 0x843E;

/// How deep folders may nest, and how many folders and tags in them there may be.
const DEEPEST: usize = 100;
const MOST: usize = 1_000_000;

/// The records in some bytes, one after another. `None` once, at the end, where one doesn't fit.
struct Records<'a>(&'a [u8]);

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
fn first(bytes: &[u8], wanted: u16) -> Option<&[u8]> {
    let mut records = Records(bytes).flatten();
    records.find(|&(tag, _)| tag == wanted).map(|found| found.1)
}

fn number(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let add = |sum, &byte: &u8| sum << 8 | u64::from(byte);
    Some(bytes.iter().rev().fold(0, add))
}

/// The names of the tags in hidden folders, at any depth. None when the folders are damaged, nest
/// too deep, or are too many: every tag then shows or not by itself.
pub(crate) fn hidden_tags(model: &[u8]) -> HashSet<String> {
    read(model).unwrap_or_default()
}

fn read(model: &[u8]) -> Option<HashSet<String>> {
    let manager = TAG_MANAGER
        .iter()
        .try_fold(model, |inside, &tag| first(inside, tag))?;
    let ids = ids_in_folders(first(first(manager, FOLDER_TREE)?, FOLDER)?)?;
    if !ids.values().any(|&hidden| hidden) {
        return None;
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
        *names.entry(text(name)).or_insert(true) &= hidden;
    }
    let hidden = names.into_iter().filter(|&(_, hidden)| hidden);
    Some(hidden.map(|(name, _)| name).collect())
}

/// The IDs of the tags in folders, and whether every folder that names one is hidden, by itself or
/// through one that holds it.
fn ids_in_folders(root: &[u8]) -> Option<HashMap<u64, bool>> {
    let mut found = HashMap::new();
    let mut left = MOST;
    // Each with the number of folders that hold it, and whether one of those is hidden.
    let mut open = vec![(root, 0, false)];
    while let Some((folder, depth, hidden)) = open.pop() {
        if depth > DEEPEST {
            return None;
        }
        // SketchUp doesn't show the outermost folder, so a mark there has no known meaning.
        let hidden = hidden || depth > 0 && first(folder, FOLDER_HIDDEN) == Some(&[1][..]);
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
pub(crate) fn hide(model: &mut SkpModel, names: &HashSet<String>) {
    for tag in &mut model.layers {
        tag.hidden |= names.contains(&tag.name);
    }
}
