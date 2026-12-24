//! What is hidden through a tag folder, in files written record by record.

mod common;

use common::{doubles, number, pack, record, shape, Polygon, HEADER};
use dutchman_skp::{read, Document, Limits};

/// The tags of the test file. Only the last is hidden itself.
const TAGS: [(&str, u32); 3] = [("Inside", 0x0c4186), ("Beside", 11), ("Off", 300)];
const INSIDE: u32 = TAGS[0].1;

/// A folder with other folders and the IDs of tags in it, each ID after its length, with no zeros
/// at its end.
fn folder(mark: u8, folders: &[Vec<u8>], tags: &[u32]) -> Vec<u8> {
    let mut ids = Vec::new();
    for tag in tags {
        let bytes = tag.to_le_bytes();
        let length = 4 - tag.leading_zeros() as usize / 8;
        ids.push(length as u8);
        ids.extend(&bytes[..length]);
    }
    folder_of(mark, folders, &ids)
}

fn folder_of(mark: u8, folders: &[Vec<u8>], ids: &[u8]) -> Vec<u8> {
    let parts = [
        record(0x813E, b"Folder"),
        record(0x833E, &folders.concat()),
        record(0x843E, ids),
        record(0x823E, &[mark]),
        record(0x853E, &[0]),
    ];
    record(0x803E, &parts.concat())
}

/// The folder that stands for the whole list, with these in it.
fn all(folders: &[Vec<u8>]) -> Vec<u8> {
    folder(0, folders, &[])
}

/// A box placed once on each tag, and a loose one with all its faces on the tag `Inside`.
fn file(tags: &[(&str, u32)], folders: Option<&[u8]>) -> Vec<u8> {
    let corners: Vec<[f64; 3]> = (0..8)
        .map(|i| [i & 1, i >> 1 & 1, i >> 2].map(f64::from))
        .collect();
    let faces = |tag: Option<u32>| {
        [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ]
        .map(|face| Polygon {
            more: tag.map_or(Vec::new(), |tag| record(0xD007, &number(0xD207, tag))),
            ..Polygon::plain(&face)
        })
    };
    let (mut list, mut placed, mut entries) = (Vec::new(), Vec::new(), Vec::new());
    for (index, &(name, id)) in (0..).zip(tags) {
        let tag = [
            record(0xDC05, &number(0xDE05, id)),
            record(0x8D3C, name.as_bytes()),
            record(0x8E3C, &[u8::from(name == "Off")]),
        ];
        list.extend(record(0x8C3C, &tag.concat()));
        let matrix = [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1.];
        let placement = [
            number(0xDE05, 2000 + index),
            number(0x6719, 1000),
            record(0x6619, &doubles(&matrix)),
            record(0xD007, &number(0xD207, id)),
        ];
        placed.extend(record(0x6419, &placement.concat()));
        // OpenSKP lists only the tags that have a material.
        let xml = format!(
            r#"<material name="Layer_{name}" colorRed="1" colorGreen="2" colorBlue="3"></material>"#
        );
        let entry = format!("materials/Layer_{name}/material.xml");
        entries.push((entry.into_bytes(), xml.into_bytes()));
    }
    let mut manager = record(0x993A, &list);
    if let Some(folders) = folders {
        manager.extend(record(0x9B3A, folders));
    }
    let definition = [
        number(0xDE05, 1000),
        record(0x7E15, b"Box"),
        number(0x8315, 0),
        shape(100, 500, &corners, &faces(None)),
    ];
    placed.extend(shape(3000, 3500, &corners, &faces(Some(INSIDE))));
    let records = [
        record(0xF801, &record(0x983A, &manager)),
        record(0x7C15, &definition.concat()),
        record(0xF601, &placed),
    ];
    let model = record(0xF401, &records.concat());
    entries.push((b"model.dat".to_vec(), model));
    pack(&HEADER, &entries)
}

fn document(folders: Option<&[u8]>) -> Document {
    read(&file(&TAGS, folders), &Limits::default()).unwrap()
}

/// The tags of the placements that are hidden. The loose box must be hidden with `Inside`.
fn hidden(folders: Option<&[u8]>) -> Vec<String> {
    let document = document(folders);
    assert_eq!(document.instances.len(), TAGS.len());
    let hidden = document.instances.iter().filter(|placed| placed.hidden);
    let mut tags: Vec<_> = hidden.map(|placed| placed.layer.clone().unwrap()).collect();
    tags.sort();
    let loose = &document.parts[document.root.unwrap()].bodies[0];
    assert_eq!(loose.layer.as_deref(), Some("Inside"));
    assert_eq!(loose.hidden, tags.iter().any(|tag| tag == "Inside"));
    tags
}

fn unread(folders: Option<&[u8]>) -> bool {
    document(folders).unread_tag_folders
}

#[test]
fn without_folders_only_a_hidden_tag_hides() {
    assert_eq!(hidden(None), ["Off"]);
    assert_eq!(hidden(Some(&[])), ["Off"]);
    assert_eq!(hidden(Some(&all(&[]))), ["Off"]);
    assert!(!unread(None) && !unread(Some(&[])) && !unread(Some(&all(&[]))));
}

#[test]
fn a_hidden_folder_hides_the_tags_in_it_and_no_others() {
    for (mark, wanted) in [(0, &["Off"][..]), (1, &["Inside", "Off"]), (2, &["Off"])] {
        let folders = all(&[folder(mark, &[], &[INSIDE])]);
        assert_eq!(hidden(Some(&folders)), wanted, "{mark}");
        assert_eq!(unread(Some(&folders)), mark == 2);
    }
    let both = all(&[folder(0, &[], &[TAGS[1].1]), folder(1, &[], &[INSIDE])]);
    assert_eq!(hidden(Some(&both)), ["Inside", "Off"]);
}

#[test]
fn a_shown_folder_does_not_show_a_hidden_tag() {
    let folders = all(&[folder(0, &[], &[TAGS[2].1])]);
    assert_eq!(hidden(Some(&folders)), ["Off"]);
}

#[test]
fn a_hidden_folder_hides_the_folders_in_it() {
    let inner = folder(0, &[], &[INSIDE]);
    let outer = all(&[folder(1, &[inner], &[TAGS[1].1])]);
    assert_eq!(hidden(Some(&outer)), ["Beside", "Inside", "Off"]);
    let inner = folder(1, &[], &[INSIDE]);
    let outer = all(&[folder(0, &[inner], &[TAGS[1].1])]);
    assert_eq!(hidden(Some(&outer)), ["Inside", "Off"]);
}

#[test]
fn a_mark_on_the_folder_of_the_whole_list_hides_nothing() {
    let folders = folder(1, &[folder(0, &[], &[INSIDE])], &[TAGS[1].1]);
    assert_eq!(hidden(Some(&folders)), ["Off"]);
}

#[test]
fn a_tag_that_is_not_there_changes_nothing() {
    let folders = all(&[folder(1, &[], &[77, INSIDE])]);
    assert_eq!(hidden(Some(&folders)), ["Inside", "Off"]);
    assert_eq!(hidden(Some(&all(&[folder(1, &[], &[77])]))), ["Off"]);
}

#[test]
fn damaged_folders_hide_nothing_and_the_file_still_opens() {
    let good = folder(1, &[], &[INSIDE]);
    let whole = all(std::slice::from_ref(&good));
    for length in 0..whole.len() {
        assert_eq!(hidden(Some(&whole[..length])), ["Off"], "{length}");
        assert_eq!(unread(Some(&whole[..length])), length > 0, "{length}");
    }
    // An ID that runs past the end, one without bytes, and one too long for a number.
    for ids in [&[3, 11][..], &[0], &[9, 1, 0, 0, 0, 0, 0, 0, 0, 0]] {
        let folders = all(&[good.clone(), folder_of(1, &[], ids)]);
        assert_eq!(hidden(Some(&folders)), ["Off"], "{ids:?}");
        assert!(unread(Some(&folders)), "{ids:?}");
    }
}

#[test]
fn folders_that_nest_too_deep_hide_nothing() {
    let nested = |depth: usize| {
        let inner = folder(1, &[], &[INSIDE]);
        all(&[(1..depth).fold(inner, |inside, _| folder(0, &[inside], &[]))])
    };
    assert_eq!(hidden(Some(&nested(100))), ["Inside", "Off"]);
    assert_eq!(hidden(Some(&nested(101))), ["Off"]);
    assert_eq!(hidden(Some(&nested(2_000))), ["Off"]);
    assert!(!unread(Some(&nested(100))) && unread(Some(&nested(101))));
}

#[test]
fn tags_that_share_a_name_are_hidden_only_together() {
    let tags = [("Inside", INSIDE), ("Inside", 12)];
    for (ids, wanted) in [(&[INSIDE][..], false), (&[INSIDE, 12], true)] {
        let folders = all(&[folder(1, &[], ids)]);
        let document = read(&file(&tags, Some(&folders)), &Limits::default()).unwrap();
        let hidden: Vec<_> = document
            .instances
            .iter()
            .map(|placed| placed.hidden)
            .collect();
        assert_eq!(hidden, [wanted; 2]);
    }
}
