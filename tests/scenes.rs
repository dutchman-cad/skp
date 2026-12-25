//! Scenes and the saved view, in files written record by record.

mod common;

use common::{
    camera, doubles, listed, number, pack, placement, record, scenes, shape, Polygon, Saved, HEADER,
};
use dutchman_skp::{read, Document, Error, LeftOut, Limits, Projection, Scene, SceneSection};
use openskp::create::{create, FaceOptions, PolylineOptions, SceneOptions, SkpBuilder};

/// Every property that a scene can save.
const ALL: u32 = 0x1ff;

const PLACE: [f64; 13] = [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1.];

const BOX: [[usize; 4]; 6] = [
    [0, 2, 3, 1],
    [4, 5, 7, 6],
    [0, 1, 5, 4],
    [2, 6, 7, 3],
    [0, 4, 6, 2],
    [1, 3, 7, 5],
];

/// The ID of the tag `Notes`.
const NOTES: u32 = 11;

/// A box in a component, which is placed twice, with these records beside them.
fn file(with_box: bool, more: &[Vec<u8>]) -> Vec<u8> {
    let corners: Vec<[f64; 3]> = (0..8)
        .map(|i| [i & 1, i >> 1 & 1, i >> 2].map(f64::from))
        .collect();
    let faces = BOX.map(|face| Polygon::plain(&face));
    let solid = if with_box {
        shape(100, 500, &corners, &faces)
    } else {
        Vec::new()
    };
    let block = [number(0xDE05, 1000), record(0x7E15, b"Box"), solid];
    let holder = [
        number(0xDE05, 1100),
        record(0x7E15, b"Holder"),
        placement(2100, 1000, &PLACE),
    ];
    let root = [placement(2000, 1100, &PLACE), placement(2001, 1100, &PLACE)];
    let tag = [
        record(0xDC05, &number(0xDE05, NOTES)),
        record(0x8D3C, b"Notes"),
        record(0x8E3C, &[0]),
    ];
    let tags = record(0x993A, &record(0x8C3C, &tag.concat()));
    let records = [
        record(0xF801, &record(0x983A, &tags)),
        record(0x7C15, &block.concat()),
        record(0x7C15, &holder.concat()),
        record(0xF601, &root.concat()),
        more.concat(),
    ];
    let model = record(0xF401, &records.concat());
    pack(&HEADER, &[(b"model.dat".to_vec(), model)])
}

fn two_scenes() -> Vec<u8> {
    let front = Saved {
        id: 5000,
        name: "Front",
        flags: ALL,
        camera: camera([0.0, -100.0, 0.0], [0.0; 3], [0.0, 0.0, 1.0], None),
        // A copy of the holder, the box in both of them, and an edge.
        hidden: &[2001, 2100, 108],
        hidden_tags: &[NOTES],
        hidden_folders: &[],
        cutting: None,
    };
    let plan = Saved {
        id: 5001,
        name: "Plan",
        flags: 0x001,
        camera: camera([0.0, 0.0, 100.0], [0.0; 3], [0.0, 1.0, 0.0], Some(8.0)),
        hidden: &[],
        hidden_tags: &[],
        hidden_folders: &[],
        cutting: None,
    };
    scenes(5001, &[front, plan])
}

fn document(more: &[Vec<u8>]) -> Document {
    read(&file(true, more), &Limits::default()).unwrap()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn the_scenes_of_a_packed_file_are_read() {
    let doc = document(&[two_scenes()]);
    assert_eq!(doc.left_out, LeftOut::default());
    let [front, plan] = &doc.scenes[..] else {
        panic!("{:?}", doc.scenes);
    };
    assert_eq!((front.name.as_str(), front.shown), ("Front", false));
    assert_eq!((plan.name.as_str(), plan.shown), ("Plan", true));

    let view = front.view.unwrap();
    assert!(near(view.eye[1], -2540.0), "{view:?}");
    assert_eq!(view.up, [0.0, 0.0, 1.0]);
    let expected = Projection::Perspective {
        field_of_view: 50.0,
    };
    assert_eq!(view.projection, expected);
    match plan.view.unwrap().projection {
        Projection::Parallel { height } => assert!(near(height, 203.2), "{height}"),
        other => panic!("{other:?}"),
    }

    assert_eq!(front.hidden_tags, Some(vec!["Notes".to_owned()]));
    // The instances are a holder, its box, the other holder, and its box.
    assert_eq!(front.hidden_instances, Some(vec![1, 2, 3]));
    assert_eq!(front.hidden_elsewhere, 1);
    assert_eq!((&plan.hidden_tags, &plan.hidden_instances), (&None, &None));
    assert_eq!(plan.hidden_elsewhere, 0);
}

#[test]
fn the_view_of_a_packed_file_is_read() {
    assert_eq!(document(&[]).view, None);
    let saved = camera([100.0, 0.0, 0.0], [0.0; 3], [0.0, 0.0, 1.0], None);
    let view = document(&[record(0xFA01, &saved)]).view.unwrap();
    assert!(near(view.eye[0], 2540.0), "{view:?}");
    assert_eq!(view.target, [0.0; 3]);
}

#[test]
fn a_file_with_scenes_and_no_faces_says_so() {
    let expected = LeftOut {
        scenes: 2,
        ..LeftOut::default()
    };
    let refused = read(&file(false, &[two_scenes()]), &Limits::default());
    assert_eq!(refused, Err(Error::NoFaces(expected)));
    let empty = read(&file(false, &[]), &Limits::default());
    assert_eq!(empty, Err(Error::Empty));
}

/// A folder with an ID, and other folders and tags in it.
fn folder(id: u32, folders: &[Vec<u8>], tags: &[u32]) -> Vec<u8> {
    let parts = [
        record(0xDC05, &number(0xDE05, id)),
        record(0x833E, &folders.concat()),
        record(0x843E, &listed(tags)),
        record(0x823E, &[0]),
    ];
    record(0x803E, &parts.concat())
}

/// The scenes of a file with the tags `One`, `Two`, `Three`, and `Four`, with the IDs 11 to 14.
/// Each scene hides the tag `Four` and these folders.
fn hiding(folders: &[u8], flags: u32, hidden: &[&[u32]]) -> Vec<Scene> {
    let mut list = Vec::new();
    for (id, name) in (11..).zip(["One", "Two", "Three", "Four"]) {
        let tag = [
            record(0xDC05, &number(0xDE05, id)),
            record(0x8D3C, name.as_bytes()),
        ];
        list.extend(record(0x8C3C, &tag.concat()));
    }
    let manager = [record(0x993A, &list), record(0x9B3A, folders)];
    let saved: Vec<Saved> = (5000..)
        .zip(hidden)
        .map(|(id, folders)| Saved {
            id,
            name: "Scene",
            flags,
            camera: Vec::new(),
            hidden: &[],
            hidden_tags: &[14],
            hidden_folders: folders,
            cutting: None,
        })
        .collect();
    let corners: Vec<[f64; 3]> = (0..8)
        .map(|i| [i & 1, i >> 1 & 1, i >> 2].map(f64::from))
        .collect();
    let faces = BOX.map(|face| Polygon::plain(&face));
    let records = [
        record(0xF801, &record(0x983A, &manager.concat())),
        record(0xF601, &shape(100, 500, &corners, &faces)),
        scenes(5000, &saved),
    ];
    let model = record(0xF401, &records.concat());
    let file = pack(&HEADER, &[(b"model.dat".to_vec(), model)]);
    read(&file, &Limits::default()).unwrap().scenes
}

/// The folder 21 with the tag `One` and the folder 22, which has the tag `Two`. Beside it the
/// folder 23, with the tags `Two` and `Three`.
fn folders() -> Vec<u8> {
    let inner = folder(22, &[], &[12]);
    let outer = folder(21, &[inner], &[11]);
    folder(20, &[outer, folder(23, &[], &[12, 13])], &[])
}

#[test]
fn a_scene_hides_what_is_in_its_hidden_folders() {
    let hidden: [&[u32]; 6] = [&[], &[21], &[22], &[23], &[21, 23], &[99]];
    let found = hiding(&folders(), ALL, &hidden);
    assert!(found.iter().all(|scene| !scene.unread_tag_folders));
    let tags: Vec<_> = found
        .iter()
        .map(|scene| scene.hidden_tags.clone().unwrap().join(" "))
        .collect();
    // `Two` is in two folders, and is out of sight only when both are.
    let expected = [
        "Four",
        "Four One",
        "Four",
        "Four Three",
        "Four One Two Three",
        "Four",
    ];
    assert_eq!(tags, expected);
}

#[test]
fn folders_count_only_in_a_scene_that_saves_its_tags() {
    let found = hiding(&folders(), 0x001, &[&[21]]);
    assert_eq!(found[0].hidden_tags, None);
    assert!(!found[0].unread_tag_folders);
}

#[test]
fn a_scene_says_when_its_hidden_folders_can_not_be_read() {
    // Too deep, and a list that ends in the middle of an ID.
    let deep = (0..200).fold(folder(21, &[], &[11]), |inside, _| {
        folder(30, &[inside], &[])
    });
    let cut = record(0x803E, &record(0x843E, &[4, 11]));
    for folders in [deep, cut, Vec::new()] {
        let found = hiding(&folders, ALL, &[&[], &[21]]);
        let unread: Vec<_> = found.iter().map(|scene| scene.unread_tag_folders).collect();
        assert_eq!(unread, [false, true]);
        let tags = vec!["Four".to_owned()];
        assert_eq!(found[1].hidden_tags, Some(tags));
    }
}

/// The cut of each scene in a file with the section planes 900 and 901, and the scenes that name
/// each of the two. Each scene has these flags, and its list of planes that cut as `cutting`.
fn cuts(cutting: &[(u32, Option<&[u32]>)]) -> (Vec<SceneSection>, [Vec<usize>; 2]) {
    let plane = |id, height: f64| {
        let parts = [
            number(0xDE05, id),
            record(0x5D44, &doubles(&[0.0, 0.0, 1.0, -height])),
        ];
        record(0x5C44, &parts.concat())
    };
    let planes = [plane(900, 1.0), plane(901, 2.0)].concat();
    let saved: Vec<Saved> = (5000..)
        .zip(cutting)
        .map(|(id, &(flags, cutting))| Saved {
            id,
            name: "Cut",
            flags,
            camera: Vec::new(),
            hidden: &[],
            hidden_tags: &[],
            hidden_folders: &[],
            cutting,
        })
        .collect();
    let corners: Vec<[f64; 3]> = (0..8)
        .map(|i| [i & 1, i >> 1 & 1, i >> 2].map(f64::from))
        .collect();
    let faces = BOX.map(|face| Polygon::plain(&face));
    let mut root = shape(100, 500, &corners, &faces);
    root.extend(record(0x9313, &planes));
    let records = [record(0xF601, &root), scenes(5000, &saved)];
    let model = record(0xF401, &records.concat());
    let file = pack(&HEADER, &[(b"model.dat".to_vec(), model)]);
    let doc = read(&file, &Limits::default()).unwrap();
    let [low, high] = doc.parts[0].section_planes.as_slice() else {
        panic!("{:?}", doc.parts[0].section_planes);
    };
    let sections = doc.scenes.iter().map(|scene| scene.section);
    let scenes = [low.scenes.clone(), high.scenes.clone()];
    (sections.collect(), scenes)
}

#[test]
fn the_plane_that_cuts_in_each_scene_of_a_packed_file_is_read() {
    use SceneSection::{NoPlane, NotSaved, Plane};
    let (found, scenes) = cuts(&[
        (ALL, Some(&[901])),
        (ALL, Some(&[])),
        (0x001, Some(&[900])),
        (0x040, Some(&[901])),
        (ALL, Some(&[900])),
    ]);
    assert_eq!(found, [Plane, NoPlane, NotSaved, Plane, Plane]);
    assert_eq!(scenes, [vec![4], vec![0, 3]]);
}

#[test]
fn a_list_of_cuts_that_is_missing_or_names_more_than_one_is_not_known() {
    let lists = [None, Some(&[900, 901][..]), Some(&[77][..])];
    let (found, scenes) = cuts(&lists.map(|list| (ALL, list)));
    assert_eq!(found, [SceneSection::Unknown; 3]);
    assert_eq!(scenes, [vec![], vec![]]);
}

/// A file from before SketchUp 2021 with two scenes, and a square or only a line.
fn older(with_square: bool) -> SkpBuilder {
    let mut skp = create();
    if with_square {
        let square = [[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]];
        skp.add_face(&square, &FaceOptions::default()).unwrap();
    } else {
        let line = [[0.0; 3], [1.0, 0.0, 0.0]];
        skp.add_polyline(&line, &PolylineOptions::default())
            .unwrap();
    }
    for name in ["First", "Second"] {
        let options = SceneOptions::default();
        skp.add_scene(name, [0.0, -10.0, 5.0], [0.0; 3], &options)
            .unwrap();
    }
    skp
}

/// The file with a bit in what its scene `name` saves that OpenSKP doesn't know, so that it can't
/// read the scenes.
fn with_unknown_bit(mut file: Vec<u8>, name: &str) -> Vec<u8> {
    let mut before = vec![0xff, 0xfe, 0xff, name.len() as u8];
    before.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
    // No description, and then the bits.
    before.extend([0xff, 0xfe, 0xff, 0, 0x7f, 0, 0, 0]);
    let at = file.windows(before.len()).position(|part| part == before);
    let bits = at.unwrap() + before.len() - 4;
    file[bits + 1] = 0x10;
    file
}

#[test]
fn an_older_file_does_not_say_which_plane_cuts_in_a_scene() {
    let file = older(true).to_bytes().unwrap();
    let doc = read(&file, &Limits::default()).unwrap();
    assert_eq!(doc.left_out, LeftOut::default());
    let found: Vec<_> = doc.scenes.iter().map(|scene| scene.section).collect();
    assert_eq!(found, [SceneSection::Unknown; 2]);
}

#[test]
fn scenes_of_an_older_file_that_can_not_be_read_are_counted() {
    let lost = LeftOut {
        scenes: 2,
        ..LeftOut::default()
    };
    for name in ["First", "Second"] {
        let file = with_unknown_bit(older(true).to_bytes().unwrap(), name);
        let doc = read(&file, &Limits::default()).unwrap();
        assert_eq!((doc.scenes.len(), doc.left_out), (0, lost), "{name}");
    }
    let file = with_unknown_bit(older(false).to_bytes().unwrap(), "First");
    let refused = read(&file, &Limits::default());
    let held = LeftOut { edges: 1, ..lost };
    assert_eq!(refused, Err(Error::NoFaces(held)));
}
