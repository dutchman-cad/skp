//! Reading a packed file never holds an unpacked copy of its model beside the finished document.
//! The only test here, as it watches every allocation of the program.

use dutchman_skp::{read, Limits};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Counts the bytes in use, and the most there are whenever a block of the watched size is made.
struct Watching;

static IN_USE: AtomicUsize = AtomicUsize::new(0);
static WATCHED: AtomicUsize = AtomicUsize::new(usize::MAX);
static COPIES: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Watching {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let size = layout.size();
        let in_use = IN_USE.fetch_add(size, Relaxed) + size;
        if size == WATCHED.load(Relaxed) {
            COPIES.fetch_add(1, Relaxed);
            MOST.fetch_max(in_use, Relaxed);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        IN_USE.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Watching = Watching;

/// The six faces of a box, by corner: bit 0 is far in x, bit 1 in y, bit 2 in z.
const BOX: [[u32; 4]; 6] = [
    [0, 2, 3, 1],
    [4, 5, 7, 6],
    [0, 1, 5, 4],
    [2, 6, 7, 3],
    [0, 4, 6, 2],
    [1, 3, 7, 5],
];

fn record(tag: u16, inside: &[u8]) -> Vec<u8> {
    let length = (inside.len() as u32).to_le_bytes();
    [&tag.to_be_bytes()[..], &length, inside].concat()
}

fn number(tag: u16, value: u32) -> Vec<u8> {
    record(tag, &value.to_le_bytes())
}

/// The vertices, edges, and faces of a box one inch wide, with its lowest corner at `x`.
fn packed_box(first: u32, x: f64) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..8 {
        let far = |bit: u32| f64::from((i >> bit) & 1);
        let at = [x + far(0), far(1), far(2)].map(f64::to_le_bytes).concat();
        let parts = [number(0xDE05, first + i), record(0xC509, &at)];
        out.extend(record(0xC409, &parts.concat()));
    }
    let mut edges: Vec<(u32, u32)> = Vec::new();
    let mut faces = Vec::new();
    for (index, face) in (0..).zip(BOX) {
        let mut uses = Vec::new();
        for k in 0..4 {
            let (a, b) = (face[k], face[(k + 1) % 4]);
            let known = edges.iter().position(|&edge| edge == (b, a));
            let edge = known.unwrap_or_else(|| {
                edges.push((a, b));
                edges.len() - 1
            });
            let used = [
                number(0xA10F, first + 8 + edge as u32),
                number(0xA20F, u32::from(known.is_some())),
            ];
            uses.extend(record(0xA00F, &used.concat()));
        }
        let id = number(0xDE05, first + 20 + index);
        let loops = record(0xAE0D, &record(0x9411, &uses));
        faces.extend(record(0xAC0D, &[id, loops].concat()));
    }
    for (index, (a, b)) in (0..).zip(edges) {
        let parts = [
            number(0xDE05, first + 8 + index),
            number(0xB90B, first + a),
            number(0xBA0B, first + b),
        ];
        out.extend(record(0xB80B, &parts.concat()));
    }
    out.extend(faces);
    out
}

/// A SketchUp header and a ZIP container with the model, stored as is.
fn pack(model: &[u8]) -> Vec<u8> {
    let name = b"model.dat";
    let size = (model.len() as u32).to_le_bytes();
    let short = |value: usize| (value as u16).to_le_bytes();
    let long = |value: usize| (value as u32).to_le_bytes();
    let mut zip = b"PK\x03\x04".to_vec();
    zip.extend([0; 22]);
    zip.extend(short(name.len()));
    zip.extend([0; 2]);
    zip.extend(name);
    zip.extend(model);

    let at = zip.len();
    zip.extend(b"PK\x01\x02\x14\x00\x14\x00");
    // Flags, method, time, and date.
    zip.extend([0; 8]);
    zip.extend(openskp::zip::crc32(model).to_le_bytes());
    zip.extend(size);
    zip.extend(size);
    zip.extend(short(name.len()));
    // Extra field, comment, disk, attributes, and where the entry is.
    zip.extend([0; 16]);
    zip.extend(name);
    let directory = zip.len() - at;

    zip.extend(b"PK\x05\x06\x00\x00\x00\x00\x01\x00\x01\x00");
    zip.extend(long(directory));
    zip.extend(long(at));
    zip.extend([0; 2]);
    [&[0xff, 0xfe, 0xff, 0x0e][..], &zip].concat()
}

#[test]
fn no_unpacked_model_is_held_beside_the_document() {
    const BOXES: u32 = 500;
    // What is held beside the two copies, far less than the document takes.
    const LITTLE: usize = 64 << 10;
    let boxes = (0..BOXES).flat_map(|i| packed_box(100 * (i + 1), 2.0 * f64::from(i)));
    let model = record(0xF401, &record(0xF601, &boxes.collect::<Vec<_>>()));
    let file = pack(&model);

    let before = IN_USE.load(Relaxed);
    WATCHED.store(model.len(), Relaxed);
    let document = read(&file, &Limits::default()).unwrap();
    WATCHED.store(usize::MAX, Relaxed);
    let document_takes = IN_USE.load(Relaxed) - before;

    assert_eq!(document.parts[0].bodies.len(), BOXES as usize);
    assert!(document_takes > 2 * LITTLE, "{document_takes}");
    // One for the check of the records, and one for parsing.
    assert_eq!(COPIES.load(Relaxed), 2);
    // Each beside only the packed copy that reading makes.
    let most = MOST.load(Relaxed) - before;
    assert!(most < file.len() + model.len() + LITTLE, "{most}");
}
