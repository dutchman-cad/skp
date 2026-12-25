//! Files in the format of SketchUp 2021 and later, written record by record: a header, and then a
//! ZIP container whose `model.dat` and `meta/meta.dat` are records of a two-byte tag, a four-byte
//! length, and that many bytes. What the tags mean is taken from OpenSKP's reader.

// Each test uses only a part of this.
#![allow(dead_code)]

use openskp::zip::crc32;

/// The name and the bytes of an entry.
pub type Entry = (Vec<u8>, Vec<u8>);

/// The shortest header that OpenSKP takes.
pub const HEADER: [u8; 4] = [0xff, 0xfe, 0xff, 0x0e];

pub fn record(tag: u16, inside: &[u8]) -> Vec<u8> {
    let length = (inside.len() as u32).to_le_bytes();
    [&tag.to_be_bytes()[..], &length, inside].concat()
}

pub fn number(tag: u16, value: u32) -> Vec<u8> {
    record(tag, &value.to_le_bytes())
}

pub fn doubles(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// A face to write: its outer loop and then its holes, each a list of corner numbers.
pub struct Polygon {
    pub loops: Vec<Vec<usize>>,
    /// Records of the face beside its loops, such as its tag and its paint.
    pub more: Vec<u8>,
}

impl Polygon {
    pub fn plain(outer: &[usize]) -> Polygon {
        Polygon {
            loops: vec![outer.to_vec()],
            more: Vec::new(),
        }
    }
}

/// The vertices, edges, and faces of a shape. The IDs of the vertices start at `first`, those of
/// the edges follow them, and those of the faces start at `first_face`. An edge that a loop walks
/// the other way around than an earlier one is the same edge.
pub fn shape(first: u32, first_face: u32, corners: &[[f64; 3]], faces: &[Polygon]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, corner) in corners.iter().enumerate() {
        let id = number(0xDE05, first + i as u32);
        let at = record(0xC509, &doubles(corner));
        out.extend(record(0xC409, &[id, at].concat()));
    }
    let first_edge = first + corners.len() as u32;
    let mut edges: Vec<(usize, usize)> = Vec::new();
    let mut records = Vec::new();
    for (index, face) in faces.iter().enumerate() {
        let mut loops = Vec::new();
        for around in &face.loops {
            let mut uses = Vec::new();
            for (k, &a) in around.iter().enumerate() {
                let b = around[(k + 1) % around.len()];
                let known = edges.iter().position(|&edge| edge == (b, a));
                let (edge, backward) = match known {
                    Some(edge) => (edge, 1),
                    None => {
                        edges.push((a, b));
                        (edges.len() - 1, 0)
                    }
                };
                let used = [
                    number(0xA10F, first_edge + edge as u32),
                    number(0xA20F, backward),
                ];
                uses.extend(record(0xA00F, &used.concat()));
            }
            loops.extend(record(0x9411, &uses));
        }
        let id = number(0xDE05, first_face + index as u32);
        let loops = record(0xAE0D, &loops);
        records.extend(record(0xAC0D, &[&id[..], &loops, &face.more].concat()));
    }
    for (index, &(a, b)) in edges.iter().enumerate() {
        let parts = [
            number(0xDE05, first_edge + index as u32),
            number(0xB90B, first + a as u32),
            number(0xBA0B, first + b as u32),
        ];
        out.extend(record(0xB80B, &parts.concat()));
    }
    out.extend(records);
    out
}

/// A placement of a definition. The matrix is a 3x3 by rows, a move, and a scale.
pub fn placement(id: u32, definition: u32, matrix: &[f64; 13]) -> Vec<u8> {
    let parts = [
        number(0xDE05, id),
        number(0x6719, definition),
        record(0x6619, &doubles(matrix)),
    ];
    record(0x6419, &parts.concat())
}

/// The ID of an entity in a list of IDs: its length, and that many bytes of it.
pub fn listed(ids: &[u32]) -> Vec<u8> {
    let mut out = Vec::new();
    for id in ids {
        out.push(4);
        out.extend(id.to_le_bytes());
    }
    out
}

/// A camera, in inches. It is parallel with a height, and otherwise in perspective.
pub fn camera(eye: [f64; 3], target: [f64; 3], up: [f64; 3], height: Option<f64>) -> Vec<u8> {
    let parts = [
        record(0xBD34, &doubles(&eye)),
        record(0xBE34, &doubles(&target)),
        record(0xBF34, &doubles(&up)),
        record(0xC234, &[u8::from(height.is_none())]),
        record(0xC334, &doubles(&[height.unwrap_or(10.0)])),
        record(0xC434, &doubles(&[50.0])),
    ];
    record(0xBC34, &parts.concat())
}

/// A saved scene.
pub struct Saved<'a> {
    pub id: u32,
    pub name: &'a str,
    /// What the scene saves, as bits.
    pub flags: u32,
    pub camera: Vec<u8>,
    pub hidden: &'a [u32],
    pub hidden_tags: &'a [u32],
    pub hidden_folders: &'a [u32],
    /// The section planes that cut. `None` leaves out the record, and a file has it empty when no
    /// plane does.
    pub cutting: Option<&'a [u32]>,
}

/// The scenes of a model, with the ID of the selected one.
pub fn scenes(selected: u32, scenes: &[Saved]) -> Vec<u8> {
    let mut list = Vec::new();
    for scene in scenes {
        let head = [
            record(0xDC05, &number(0xDE05, scene.id)),
            record(0x556F, scene.name.as_bytes()),
        ];
        let cutting = scene.cutting.map(|ids| record(0x5171, &listed(ids)));
        let parts = [
            number(0x4971, scene.flags),
            record(0x546F, &head.concat()),
            record(0x4A71, &scene.camera),
            record(0x4B71, &listed(scene.hidden)),
            record(0x5071, &listed(scene.hidden_tags)),
            record(0x5971, &listed(scene.hidden_folders)),
            cutting.unwrap_or_default(),
        ];
        list.extend(record(0x4871, &parts.concat()));
    }
    let all = [record(0x616D, &list), number(0x626D, selected)];
    record(0x0702, &record(0x606D, &all.concat()))
}

/// `before`, then a ZIP container with the entries stored as they are, with their checksums.
pub fn pack(before: &[u8], entries: &[Entry]) -> Vec<u8> {
    let (mut zip, mut directory) = (Vec::new(), Vec::new());
    let short = |out: &mut Vec<u8>, value: usize| out.extend((value as u16).to_le_bytes());
    let long = |out: &mut Vec<u8>, value: usize| out.extend((value as u32).to_le_bytes());
    for (name, data) in entries {
        let at = zip.len();
        zip.extend(b"PK\x03\x04");
        zip.extend([0u8; 22]);
        short(&mut zip, name.len());
        short(&mut zip, 0);
        zip.extend(name);
        zip.extend(data);

        directory.extend(b"PK\x01\x02");
        // Versions, flags, method, time, and date.
        for value in [20, 20, 0, 0, 0, 0] {
            short(&mut directory, value);
        }
        long(&mut directory, crc32(data) as usize);
        long(&mut directory, data.len());
        long(&mut directory, data.len());
        short(&mut directory, name.len());
        // Extra field, comment, disk, and attributes.
        directory.extend([0u8; 12]);
        long(&mut directory, at);
        directory.extend(name);
    }
    let at = zip.len();
    zip.extend(&directory);
    zip.extend(b"PK\x05\x06");
    for value in [0, 0, entries.len(), entries.len()] {
        short(&mut zip, value);
    }
    long(&mut zip, directory.len());
    long(&mut zip, at);
    short(&mut zip, 0);
    [before, &zip].concat()
}
