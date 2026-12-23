//! Files damaged in repeatable ways. Every one must end in an error or a document: no panic that
//! gets out, no hang, and no huge allocation. `cargo test --test damaged -- --nocapture` lists
//! the damage that loses something without an error.
//!
//! Known gaps, where a damaged file reads as a complete document with less in it, because nothing
//! the file states, or OpenSKP tells, shows the loss:
//!
//! - Old files: a count of top-level objects that is too low. It is noticed only when it leaves a
//!   group unplaced, so components, and faces at the model root, go unnoticed.
//! - Old files: a zeroed object tag reads as an empty place in a list, so what it held is skipped,
//!   be it a face, a placement, or the loop of a hole.
//! - Packed files: a damaged tag turns a record into one that is skipped. So does a length that
//!   is wrong but still ends on the end of a later record. Records without an ID are skipped too.

use dutchman_skp::{read, Document, Error, Limits};
use openskp::create::{
    create, ComponentDefinitionBuilder, DefinitionOptions, FaceOptions, GroupOptions,
    InstanceOptions, SkpBuilder,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Remembers the largest single allocation anything here asks for.
struct Watching;

static LARGEST: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Watching {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LARGEST.fetch_max(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        unsafe { System.dealloc(at, layout) }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        LARGEST.fetch_max(size, Ordering::Relaxed);
        unsafe { System.realloc(at, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Watching = Watching;

const MOST_ALLOCATED: usize = 256 << 20;
const CASE_TIME: Duration = Duration::from_secs(3);
const TOTAL_TIME: Duration = Duration::from_secs(20);

fn limits() -> Limits {
    Limits {
        max_bytes: 16 << 20,
        max_unpacked_bytes: 16 << 20,
        max_instances: 10_000,
        ..Limits::default()
    }
}

/// xorshift64*, so that every run damages the same bytes.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as usize % limit
    }
}

// ── old files ───────────────────────────────────────────────────────────

/// The six faces of a 1 x 2 x 3 inch box, by corner: bit 0 is far in x, bit 1 in y, bit 2 in z.
const BOX: [[usize; 4]; 6] = [
    [0, 2, 3, 1],
    [4, 5, 7, 6],
    [0, 1, 5, 4],
    [2, 6, 7, 3],
    [0, 4, 6, 2],
    [1, 3, 7, 5],
];

fn corner(i: usize) -> [f64; 3] {
    let on = |bit: usize, size: f64| if i & bit != 0 { size } else { 0.0 };
    [on(1, 1.0), on(2, 2.0), on(4, 3.0)]
}

fn add_box(part: &mut ComponentDefinitionBuilder) {
    for face in BOX {
        part.add_face(&face.map(corner), &FaceOptions::default())
            .unwrap();
    }
}

fn add_blocks(skp: &mut SkpBuilder) {
    let mut block = skp
        .add_component_definition("Block", &DefinitionOptions::default())
        .unwrap();
    add_box(&mut block);
    let block = block.close().unwrap();
    for x in [0.0, 10.0, 20.0] {
        let place = InstanceOptions {
            translation: [x, 0.0, 0.0],
            ..Default::default()
        };
        skp.add_instance(block, &place).unwrap();
    }
}

fn add_groups(skp: &mut SkpBuilder) {
    for y in [10.0, 20.0] {
        let options = GroupOptions {
            translation: [0.0, y, 0.0],
            ..Default::default()
        };
        let mut group = skp.add_group(&options).unwrap();
        add_box(&mut group);
        group.close().unwrap();
    }
}

fn old_file(contents: &[fn(&mut SkpBuilder)]) -> Vec<u8> {
    let mut skp = create();
    skp.use_deterministic_ids(1_700_000_000);
    for add in contents {
        add(&mut skp);
    }
    skp.to_bytes().unwrap()
}

// ── packed files ────────────────────────────────────────────────────────

fn record(tag: u16, inside: &[u8]) -> Vec<u8> {
    let length = (inside.len() as u32).to_le_bytes();
    [&tag.to_be_bytes()[..], &length, inside].concat()
}

fn number(tag: u16, value: u32) -> Vec<u8> {
    record(tag, &value.to_le_bytes())
}

fn doubles(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// The vertices, edges, and faces of the box, with IDs from `first` on.
fn packed_box(first: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..8 {
        let id = number(0xDE05, first + i as u32);
        let at = record(0xC509, &doubles(&corner(i)));
        out.extend(record(0xC409, &[id, at].concat()));
    }
    let mut edges: Vec<(usize, usize)> = Vec::new();
    let mut faces = Vec::new();
    for (index, face) in BOX.iter().enumerate() {
        let mut uses = Vec::new();
        for k in 0..4 {
            let (a, b) = (face[k], face[(k + 1) % 4]);
            let known = edges.iter().position(|&edge| edge == (b, a));
            let (edge, backward) = match known {
                Some(edge) => (edge, 1),
                None => {
                    edges.push((a, b));
                    (edges.len() - 1, 0)
                }
            };
            let used = [
                number(0xA10F, first + 8 + edge as u32),
                number(0xA20F, backward),
            ];
            uses.extend(record(0xA00F, &used.concat()));
        }
        let id = number(0xDE05, first + 20 + index as u32);
        let loops = record(0xAE0D, &record(0x9411, &uses));
        faces.extend(record(0xAC0D, &[id, loops].concat()));
    }
    for (index, &(a, b)) in edges.iter().enumerate() {
        let parts = [
            number(0xDE05, first + 8 + index as u32),
            number(0xB90B, first + a as u32),
            number(0xBA0B, first + b as u32),
        ];
        out.extend(record(0xB80B, &parts.concat()));
    }
    out.extend(faces);
    out
}

/// A box definition placed three times, and another box at the model root.
fn model() -> Vec<u8> {
    let definition = [
        number(0xDE05, 1000),
        record(0x7E15, b"Box"),
        packed_box(100),
    ];
    let mut root = packed_box(200);
    for i in 0..3 {
        let x = 10.0 * f64::from(i);
        let matrix = [1., 0., 0., 0., 1., 0., 0., 0., 1., x, 0., 0., 1.];
        let placement = [
            number(0xDE05, 2000 + i),
            number(0x6719, 1000),
            record(0x6619, &doubles(&matrix)),
        ];
        root.extend(record(0x6419, &placement.concat()));
    }
    let records = [record(0x7C15, &definition.concat()), record(0xF601, &root)];
    record(0xF401, &records.concat())
}

/// Where each record starts in a model made by [`model`].
fn record_starts(model: &[u8], from: usize, to: usize, out: &mut Vec<usize>) {
    let mut at = from;
    while at < to {
        out.push(at);
        let tag = u16::from_be_bytes([model[at], model[at + 1]]);
        let length = u32::from_le_bytes(model[at + 2..at + 6].try_into().unwrap()) as usize;
        let end = at + 6 + length;
        let holds = [
            0xF401, 0xF601, 0x7C15, 0xC409, 0xB80B, 0xAC0D, 0xAE0D, 0x9411, 0x6419,
        ];
        if holds.contains(&tag) {
            record_starts(model, at + 6, end, out);
        }
        at = end;
    }
}

/// A SketchUp header and a ZIP container with the model, stored as is, with its checksum.
fn pack(model: &[u8]) -> Vec<u8> {
    let name = b"model.dat";
    let short = |out: &mut Vec<u8>, value: usize| out.extend((value as u16).to_le_bytes());
    let long = |out: &mut Vec<u8>, value: usize| out.extend((value as u32).to_le_bytes());
    let mut zip = b"PK\x03\x04".to_vec();
    zip.extend([0u8; 22]);
    short(&mut zip, name.len());
    short(&mut zip, 0);
    zip.extend(name);
    zip.extend(model);

    let mut directory = b"PK\x01\x02".to_vec();
    // Versions, flags, method, time, and date.
    for value in [20, 20, 0, 0, 0, 0] {
        short(&mut directory, value);
    }
    long(&mut directory, openskp::zip::crc32(model) as usize);
    long(&mut directory, model.len());
    long(&mut directory, model.len());
    short(&mut directory, name.len());
    // Extra field, comment, disk, attributes, and where the entry is.
    directory.extend([0u8; 16]);
    directory.extend(name);

    let at = zip.len();
    zip.extend(&directory);
    zip.extend(b"PK\x05\x06");
    for value in [0, 0, 1, 1] {
        short(&mut zip, value);
    }
    long(&mut zip, directory.len());
    long(&mut zip, at);
    short(&mut zip, 0);
    [&[0xff, 0xfe, 0xff, 0x0e][..], &zip].concat()
}

// ── damage ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq)]
enum Damage {
    CutOff,
    ChangedByte,
    Zeroed,
    Repeated,
    HugeNumber,
}

const DAMAGE: [Damage; 5] = [
    Damage::CutOff,
    Damage::ChangedByte,
    Damage::Zeroed,
    Damage::Repeated,
    Damage::HugeNumber,
];

struct Case {
    damage: Damage,
    what: String,
    bytes: Vec<u8>,
}

fn cases(whole: &[u8], seed: u64) -> Vec<Case> {
    let mut random = Random(seed);
    let length = whole.len();
    let mut out = Vec::new();
    let mut add = |damage, what: String, bytes: Vec<u8>| {
        out.push(Case {
            damage,
            what,
            bytes,
        })
    };

    let ends = (0..32).chain(length.saturating_sub(64)..length);
    for to in (0..length).step_by(length / 300 + 1).chain(ends) {
        let what = format!("cut off after {to} of {length} bytes");
        add(Damage::CutOff, what, whole[..to].to_vec());
    }
    for _ in 0..500 {
        let at = random.below(length);
        let mut bytes = whole.to_vec();
        // Small changes move counts by a little, which is what hides things.
        bytes[at] = match random.below(3) {
            0 => bytes[at].wrapping_sub(1),
            1 => bytes[at] ^ (1 << random.below(8)),
            _ => bytes[at] ^ (1 + random.below(255)) as u8,
        };
        let what = format!("byte {at} changed from {} to {}", whole[at], bytes[at]);
        add(Damage::ChangedByte, what, bytes);
    }
    for i in 0..250 {
        let at = random.below(length);
        // Every tenth one zeroes all that is left.
        let end = if i % 10 == 0 {
            length
        } else {
            length.min(at + 1 + random.below(64))
        };
        let mut bytes = whole.to_vec();
        bytes[at..end].fill(0);
        add(Damage::Zeroed, format!("bytes {at}..{end} zeroed"), bytes);
    }
    for i in 0..250 {
        let at = random.below(length);
        let end = length.min(at + 1 + random.below(64));
        // Once more in place of what follows, or once more in between.
        let rest = if i % 2 == 0 {
            length.min(end + (end - at))
        } else {
            end
        };
        let bytes = [&whole[..end], &whole[at..end], &whole[rest..]].concat();
        let what = format!("bytes {at}..{end} repeated up to {rest}");
        add(Damage::Repeated, what, bytes);
    }
    for _ in 0..120 {
        let at = random.below(length - 4);
        for value in [u32::MAX, i32::MAX as u32, 1_000_000, 100_000, 10_000] {
            let mut bytes = whole.to_vec();
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            let what = format!("bytes {at}..{} set to {value}", at + 4);
            add(Damage::HugeNumber, what, bytes);
        }
    }
    out
}

// ── reading ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq)]
struct Counts {
    parts: usize,
    faces: usize,
    placements: usize,
}

impl Counts {
    fn of(document: &Document) -> Counts {
        let bodies = document.parts.iter().flat_map(|part| &part.bodies);
        Counts {
            parts: document.parts.len(),
            faces: bodies.map(|body| body.all_faces().count()).sum(),
            placements: document.instances.len(),
        }
    }

    fn has_less_than(&self, other: &Counts) -> bool {
        self.parts < other.parts || self.faces < other.faces || self.placements < other.placements
    }
}

/// Reads each case on another thread, so that one that hangs fails here instead. Returns the
/// cases that were read with less than the whole file has.
fn sweep(
    label: &str,
    whole: &[u8],
    seed: u64,
    wrap: fn(&[u8]) -> Vec<u8>,
) -> Vec<(Damage, String)> {
    let original = Counts::of(&read(&wrap(whole), &limits()).unwrap());
    let cases = cases(whole, seed);
    let total = cases.len();
    let names: Vec<_> = cases.iter().map(|c| (c.damage, c.what.clone())).collect();
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        for case in cases {
            let bytes = wrap(&case.bytes);
            let result = catch_unwind(AssertUnwindSafe(|| read(&bytes, &limits())));
            let counts = result.map(|result| result.map(|document| Counts::of(&document)));
            if send.send(counts).is_err() {
                return;
            }
        }
    });

    let (mut refused, mut losses) = (0, Vec::new());
    for (damage, what) in names {
        let result = receive
            .recv_timeout(CASE_TIME)
            .unwrap_or_else(|e| panic!("{label}, {what}: no answer ({e})"));
        match result.unwrap_or_else(|_| panic!("{label}, {what}: a panic got out")) {
            Err(_) => refused += 1,
            Ok(counts) if counts.has_less_than(&original) => {
                losses.push((damage, format!("{what}: {counts:?}")));
            }
            Ok(_) => {}
        }
    }

    println!(
        "{label}: {total} cases, {refused} refused, {} read with less than {original:?}",
        losses.len()
    );
    for damage in DAMAGE {
        let of_kind: Vec<_> = losses.iter().filter(|loss| loss.0 == damage).collect();
        if !of_kind.is_empty() {
            println!("  {damage:?}: {}", of_kind.len());
            for (_, what) in of_kind.iter().take(10) {
                println!("    {what}");
            }
        }
    }
    losses
}

fn cut_off(losses: &[(Damage, String)]) -> Vec<&(Damage, String)> {
    losses
        .iter()
        .filter(|loss| loss.0 == Damage::CutOff)
        .collect()
}

#[test]
fn damaged_files_end_in_an_error_or_a_document() {
    let start = Instant::now();

    let old = old_file(&[add_groups, add_blocks]);
    let losses = sweep("old file", &old, 1, <[u8]>::to_vec);
    assert!(cut_off(&losses).is_empty(), "{losses:#?}");

    let whole = Counts::of(&read(&pack(&model()), &limits()).unwrap());
    let expected = Counts {
        parts: 2,
        faces: 12,
        placements: 3,
    };
    assert_eq!(whole, expected);

    // Damage under a correct checksum, which the reader of records has to notice.
    let losses = sweep("packed model", &model(), 2, pack);
    assert!(cut_off(&losses).is_empty(), "{losses:#?}");

    // Damage to the container, which its own checks and checksum have to notice.
    let losses = sweep("packed file", &pack(&model()), 3, <[u8]>::to_vec);
    assert!(losses.is_empty(), "{losses:#?}");

    let largest = LARGEST.load(Ordering::Relaxed);
    assert!(largest < MOST_ALLOCATED, "{largest} bytes at once");
    let taken = start.elapsed();
    assert!(taken < TOTAL_TIME, "{taken:?}");
}

#[test]
fn a_length_that_runs_past_its_record_is_refused() {
    let model = model();
    let mut starts = Vec::new();
    record_starts(&model, 0, model.len(), &mut starts);
    let whole = Counts::of(&read(&pack(&model), &limits()).unwrap());
    for at in starts {
        for length in [u32::MAX, model.len() as u32] {
            let mut damaged = model.clone();
            damaged[at + 2..at + 6].copy_from_slice(&length.to_le_bytes());
            let result = read(&pack(&damaged), &limits());
            assert!(result.is_err(), "record at {at}, {whole:?}: {result:?}");
        }
    }
}

/// Every file that differs from `whole` in one small number, set to one less.
fn one_less(whole: &[u8]) -> impl Iterator<Item = Vec<u8>> + '_ {
    (0..whole.len() - 4).filter_map(move |at| {
        let value = u32::from_le_bytes(whole[at..at + 4].try_into().unwrap());
        (1..=8).contains(&value).then(|| {
            let mut bytes = whole.to_vec();
            bytes[at..at + 4].copy_from_slice(&(value - 1).to_le_bytes());
            bytes
        })
    })
}

#[test]
fn a_count_that_leaves_a_group_unplaced_is_refused() {
    let whole = old_file(&[add_groups]);
    assert_eq!(read(&whole, &limits()).unwrap().instances.len(), 2);
    let mut noticed = false;
    for bytes in one_less(&whole) {
        match read(&bytes, &limits()) {
            Ok(document) => assert_eq!(document.instances.len(), 2),
            Err(error) => noticed |= error == Error::Incomplete { unread: 1 },
        }
    }
    assert!(noticed);
}

/// A known gap, described at the top. If this starts to fail, the gap has closed.
#[test]
fn a_low_count_of_components_is_not_noticed() {
    let whole = old_file(&[add_blocks]);
    assert_eq!(read(&whole, &limits()).unwrap().instances.len(), 3);
    let lost = one_less(&whole)
        .filter_map(|bytes| read(&bytes, &limits()).ok())
        .any(|document| document.instances.len() == 2);
    assert!(lost);
}

/// A known gap, described at the top. If this starts to fail, the gap has closed.
#[test]
fn a_damaged_tag_in_a_packed_file_is_not_noticed() {
    let mut model = model();
    let mut starts = Vec::new();
    record_starts(&model, 0, model.len(), &mut starts);
    let placement = starts
        .into_iter()
        .find(|&at| model[at..at + 2] == [0x64, 0x19])
        .unwrap();
    model[placement] = 0;
    let document = read(&pack(&model), &limits()).unwrap();
    assert_eq!(document.instances.len(), 2);
}
