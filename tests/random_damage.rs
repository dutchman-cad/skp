//! Damages files made from the models of `random_models.rs`: single bytes, cut ends, blocks written
//! twice or in each other's place, and changed lengths. Whatever the damage, reading has to end
//! without a panic, in time, and within bounds of memory. The model of a packed file is also
//! damaged inside its container, which is then rebuilt with the right checksum.
//!
//! A document with less in it than went in has to say so: with things left out, bodies that are no
//! longer closed, or faces without a plane. `cargo test --test random_damage -- --nocapture` lists
//! those that don't. `tests/damaged.rs` says which gaps are known, so such a case fails here only
//! where there is no gap: for a cut end, and for damage to the container.
//!
//! The same is done with every option on, for models with something to do for each of them: lines,
//! walls inside bodies, solids in pieces, and the turned shapes of `random_rounds.rs`. The options
//! change what is counted, so there only the panics and the bounds are checked.
//!
//! A usual run takes a few seconds, from the same seed each time. To run longer, or to repeat a
//! failure: `cargo test --test random_damage -- --ignored --nocapture`, with
//!
//! - `RANDOM_DAMAGE_SEED=2` for the seed of the first model, such as one that failed.
//! - `RANDOM_DAMAGE_SECONDS=60` for the time it takes. With 0, only the first model is damaged.
//! - `RANDOM_DAMAGE_TRACE=1` to name each case before it runs, for a crash that ends the process.

#[path = "common/budget.rs"]
mod budget;
mod common;
#[path = "common/pieces.rs"]
mod pieces;
#[path = "common/random.rs"]
mod random;
#[path = "common/rooms.rs"]
mod rooms;
#[path = "common/rounds.rs"]
mod rounds;
#[path = "common/turn.rs"]
mod turn;
#[path = "common/written.rs"]
mod written;

use common::{pack, Entry, HEADER};
use dutchman_skp::{read_with, Document, Error, Limits, Options};
use openskp::zip::ZipArchive;
use random::{Model, Random, Wanted};
use rounds::Lathe;
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// How long a usual run takes, and the fewest models it damages: one of each kind there is.
const TIME: Duration = Duration::from_secs(5);
const LEAST: u64 = 4;

/// Cases for each target of a model. The kinds of damage take turns.
const STEPS: u64 = 40;

/// Far longer than any case takes, so that a busy machine does not fail it. It is there to name a
/// case that hangs.
const CASE_TIME: Duration = Duration::from_secs(30);

/// The most memory that reading one file may take at a time.
const MOST_MEMORY: usize = 512 << 20;

const EVERY_OPTION: Options = Options {
    cylinders: true,
    wires: true,
    slabs: true,
    sew: true,
    cells: true,
    attributes: true,
};

fn limits() -> Limits {
    Limits {
        max_bytes: 16 << 20,
        max_unpacked_bytes: 16 << 20,
        max_instances: 10_000,
        max_copied_bytes: 16 << 20,
        ..Limits::default()
    }
}

// ── memory ──────────────────────────────────────────────────────────────

/// Counts the bytes in use, and the most there were.
struct Counting;

static IN_USE: AtomicUsize = AtomicUsize::new(0);
static MOST_IN_USE: AtomicUsize = AtomicUsize::new(0);

fn take(size: usize) {
    let now = IN_USE.fetch_add(size, Ordering::Relaxed) + size;
    MOST_IN_USE.fetch_max(now, Ordering::Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        take(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(at, layout) }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // For a moment there can be both.
        take(size);
        IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.realloc(at, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

// ── what gets damaged ───────────────────────────────────────────────────

/// A record in the model of a packed file.
#[derive(Clone, Copy)]
struct Record {
    /// The record it is in, by its place in the list.
    holder: Option<usize>,
    start: usize,
    end: usize,
}

/// The tags of the records that `written.rs` fills with records.
const HOLDERS: [u16; 20] = [
    0xF401, 0xF801, 0x983A, 0x993A, 0x8C3C, 0xDC05, 0x9B3A, 0x803E, 0x833E, 0xC832, 0x7C15, 0xF601,
    0xC409, 0xB80B, 0xAC0D, 0xAE0D, 0x9411, 0xA00F, 0xD007, 0x6419,
];

fn four_bytes(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn add_records(
    model: &[u8],
    (from, to): (usize, usize),
    holder: Option<usize>,
    out: &mut Vec<Record>,
) {
    let mut start = from;
    while start < to {
        let tag = u16::from_be_bytes([model[start], model[start + 1]]);
        let end = start + 6 + four_bytes(model, start + 2) as usize;
        let index = out.len();
        out.push(Record { holder, start, end });
        if HOLDERS.contains(&tag) {
            add_records(model, (start + 6, end), Some(index), out);
        }
        start = end;
    }
}

/// A number in the file that is a length or a count, or looks like one: where it is, and how many
/// bytes it has.
type Length = (usize, usize);

/// Every number that is as small as counts are.
fn small_numbers(bytes: &[u8]) -> impl Iterator<Item = Length> + '_ {
    (0..bytes.len().saturating_sub(3))
        .filter(|&at| (1..=1000).contains(&four_bytes(bytes, at)))
        .map(|at| (at, 4))
}

/// The lengths of the texts in an old file, and every small number.
fn lengths_in_old(file: &[u8]) -> Vec<Length> {
    let texts = file.windows(3).enumerate();
    let texts = texts.filter(|(_, bytes)| *bytes == [0xff, 0xfe, 0xff]);
    let texts = texts.map(|(at, _)| (at + 3, 1));
    let inside = |&(at, width): &Length| at + width <= file.len();
    texts.chain(small_numbers(file)).filter(inside).collect()
}

/// The sizes, name lengths, counts, and places that a ZIP container states.
fn lengths_in_container(file: &[u8]) -> Vec<Length> {
    let mut out = Vec::new();
    for (at, bytes) in file.windows(4).enumerate() {
        let fields: &[Length] = match bytes {
            b"PK\x03\x04" => &[(26, 2)],
            b"PK\x01\x02" => &[(20, 4), (24, 4), (28, 2), (42, 4)],
            b"PK\x05\x06" => &[(8, 2), (10, 2), (12, 4), (16, 4)],
            _ => &[],
        };
        out.extend(fields.iter().map(|&(from, width)| (at + from, width)));
    }
    out.retain(|&(at, width)| at + width <= file.len());
    out
}

struct Target {
    name: &'static str,
    /// What gets damaged: a whole file, or the model of a packed one.
    whole: Vec<u8>,
    lengths: Vec<Length>,
    /// The records, if this is a model.
    records: Vec<Record>,
    /// What else is in the container to build around the damaged model.
    around: Option<Vec<Entry>>,
}

const OLD: &str = "old file";
const PACKED: &str = "packed file";
const PACKED_MODEL: &str = "model in a packed file";

fn targets(model: &Model) -> Vec<Target> {
    let old = written::old(model);
    let mut entries = written::entries(model);
    let packed = pack(&HEADER, &entries);
    let (_, inside) = entries.pop().unwrap();
    let mut records = Vec::new();
    add_records(&inside, (0, inside.len()), None, &mut records);
    vec![
        Target {
            name: OLD,
            lengths: lengths_in_old(&old),
            whole: old,
            records: Vec::new(),
            around: None,
        },
        Target {
            name: PACKED,
            lengths: lengths_in_container(&packed),
            whole: packed,
            records: Vec::new(),
            around: None,
        },
        Target {
            name: PACKED_MODEL,
            lengths: records.iter().map(|record| (record.start + 2, 4)).collect(),
            whole: inside,
            records,
            around: Some(entries),
        },
    ]
}

/// The files of a turned shape. OpenSKP writes these, so we don't know which of their records hold
/// others, and only their numbers and bytes are damaged.
fn round_targets(shape: &Lathe) -> Vec<Target> {
    let packed = shape.packed();
    let start = packed.windows(4).position(|w| w == b"PK\x03\x04").unwrap();
    let zip = ZipArchive::new(&packed[start..]).unwrap();
    let entries = (0..zip.len() as u32).map(|index| {
        (
            zip.stat(index).unwrap().filename,
            zip.extract(index).unwrap(),
        )
    });
    let (mut inside, around): (Vec<Entry>, Vec<Entry>) =
        entries.partition(|(name, _)| name == b"model.dat");
    let (_, inside) = inside.pop().unwrap();
    let mut out = vec![
        Target {
            name: PACKED,
            lengths: lengths_in_container(&packed),
            whole: packed,
            records: Vec::new(),
            around: None,
        },
        Target {
            name: PACKED_MODEL,
            lengths: small_numbers(&inside).collect(),
            whole: inside,
            records: Vec::new(),
            around: Some(around),
        },
    ];
    if let Some(old) = shape.old() {
        out.push(Target {
            name: OLD,
            lengths: lengths_in_old(&old),
            whole: old,
            records: Vec::new(),
            around: None,
        });
    }
    out
}

// ── damage ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Damage {
    ChangedByte,
    CutEnd,
    DoubledBlock,
    SwappedBlocks,
    ChangedLength,
}

const DAMAGE: [Damage; 5] = [
    Damage::ChangedByte,
    Damage::CutEnd,
    Damage::DoubledBlock,
    Damage::SwappedBlocks,
    Damage::ChangedLength,
];

impl Target {
    /// The bytes with one piece of damage, and what it is.
    fn damaged(&self, damage: Damage, random: &mut Random) -> (Vec<u8>, String) {
        match damage {
            Damage::ChangedByte => self.changed_byte(random),
            Damage::CutEnd => self.cut_end(random),
            Damage::DoubledBlock => self.doubled(random),
            Damage::SwappedBlocks => self.swapped(random),
            Damage::ChangedLength => self.changed_length(random),
        }
    }

    fn changed_byte(&self, random: &mut Random) -> (Vec<u8>, String) {
        let mut bytes = self.whole.clone();
        let at = random.below(bytes.len());
        let old = bytes[at];
        // Small changes move counts by a little, which is what hides things.
        bytes[at] = match random.below(3) {
            0 => old.wrapping_sub(1),
            1 => old ^ (1 << random.below(8)),
            _ => old ^ (1 + random.below(255)) as u8,
        };
        let what = format!("byte {at} changed from {old} to {}", bytes[at]);
        (bytes, what)
    }

    fn cut_end(&self, random: &mut Random) -> (Vec<u8>, String) {
        let length = self.whole.len();
        // Half of them lose only a little.
        let most = if random.once_in(2) {
            length.min(64)
        } else {
            length
        };
        let to = length - 1 - random.below(most);
        let what = format!("cut off after {to} of {length} bytes");
        (self.whole[..to].to_vec(), what)
    }

    fn doubled(&self, random: &mut Random) -> (Vec<u8>, String) {
        let whole = &self.whole;
        if !self.records.is_empty() && random.once_in(2) {
            // A whole record, and all that hold it are longer by as much.
            let Record { holder, start, end } = random.pick(&self.records);
            let mut bytes = [&whole[..end], &whole[start..]].concat();
            let mut above = holder;
            while let Some(record) = above.map(|index| self.records[index]) {
                let at = record.start + 2;
                let length = four_bytes(whole, at) + (end - start) as u32;
                bytes[at..at + 4].copy_from_slice(&length.to_le_bytes());
                above = record.holder;
            }
            return (bytes, format!("record {start}..{end} doubled"));
        }
        let start = random.below(whole.len());
        let longest = if random.once_in(8) { whole.len() } else { 64 };
        let end = whole.len().min(start + 1 + random.below(longest));
        if random.once_in(2) {
            let bytes = [&whole[..end], &whole[start..]].concat();
            (bytes, format!("bytes {start}..{end} doubled"))
        } else {
            let after = whole.len().min(end + (end - start));
            let bytes = [&whole[..end], &whole[start..end], &whole[after..]].concat();
            let what = format!("bytes {start}..{end} doubled over what follows");
            (bytes, what)
        }
    }

    fn swapped(&self, random: &mut Random) -> (Vec<u8>, String) {
        let mut cuts = [0; 4];
        let mut what = "bytes";
        if !self.records.is_empty() && random.once_in(2) {
            // Two records in the same one, so that all lengths stay right.
            let one = random.pick(&self.records);
            let beside = self.records.iter().copied();
            let beside: Vec<Record> = beside
                .filter(|other| other.holder == one.holder && other.start != one.start)
                .collect();
            if !beside.is_empty() {
                let other = random.pick(&beside);
                cuts = [one.start, one.end, other.start, other.end];
                what = "records";
            }
        }
        if what == "bytes" {
            let length = self.whole.len();
            let (from, size) = if random.once_in(2) {
                (0, length)
            } else {
                let from = random.below(length);
                (from, (length - from).min(256))
            };
            cuts = cuts.map(|_| from + random.below(size + 1));
        }
        cuts.sort_unstable();
        let [a, b, c, d] = cuts;
        let whole = &self.whole;
        let bytes = [
            &whole[..a],
            &whole[c..d],
            &whole[b..c],
            &whole[a..b],
            &whole[d..],
        ];
        let what = format!("{what} {a}..{b} swapped with {c}..{d}");
        (bytes.concat(), what)
    }

    fn changed_length(&self, random: &mut Random) -> (Vec<u8>, String) {
        let mut bytes = self.whole.clone();
        let (at, width) = random.pick(&self.lengths);
        let mut old = [0; 8];
        old[..width].copy_from_slice(&bytes[at..at + width]);
        let old = u64::from_le_bytes(old);
        let left = (bytes.len() - at - width) as u64;
        let more = 1 + random.below(64) as u64;
        let new = random.pick(&[
            old.wrapping_sub(1),
            old + 1,
            old + more,
            old / 2,
            old * 2,
            0,
            left,
            left + 1,
            u64::MAX / 2,
            u64::MAX,
        ]);
        let most = u64::MAX >> (64 - 8 * width);
        let new = new & most;
        let new = if new == old { (old + 1) & most } else { new };
        bytes[at..at + width].copy_from_slice(&new.to_le_bytes()[..width]);
        let what = format!("length at {at} changed from {old} to {new}");
        (bytes, what)
    }

    /// The file to read, with these bytes in place of the undamaged ones.
    fn file(&self, bytes: Vec<u8>) -> Vec<u8> {
        let Some(entries) = &self.around else {
            return bytes;
        };
        let mut entries = entries.clone();
        entries.push((b"model.dat".to_vec(), bytes));
        pack(&HEADER, &entries)
    }
}

// ── reading ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
struct Counts {
    parts: usize,
    faces: usize,
    placements: usize,
    /// What tells that something is missing: things left out, open bodies, and thin faces.
    told: [usize; 3],
}

impl Counts {
    fn of(document: &Document) -> Counts {
        let bodies = || document.parts.iter().flat_map(|part| &part.bodies);
        let left = &document.left_out;
        let left_out = [
            left.textures,
            left.pictures,
            left.edges,
            left.texts,
            left.dimensions,
            left.guides,
            left.section_planes,
            left.scenes,
            left.unplaced_components,
        ];
        Counts {
            parts: document.parts.len(),
            faces: bodies().map(|body| body.all_faces().count()).sum(),
            placements: document.instances.len(),
            told: [
                left_out.iter().sum(),
                bodies().filter(|body| !body.closed).count(),
                document.thin_faces,
            ],
        }
    }

    /// There is less than in the undamaged file, and nothing that tells.
    fn hides_a_loss(&self, whole: &Counts) -> bool {
        let less = self.parts < whole.parts
            || self.faces < whole.faces
            || self.placements < whole.placements;
        less && self
            .told
            .iter()
            .zip(whole.told)
            .all(|(&now, was)| now <= was)
    }
}

struct Answer {
    /// `None` after a panic that got out.
    result: Option<Result<Counts, Error>>,
    memory: usize,
}

/// Set by a panic in our own code, even when reading turns it into an error. OpenSKP is known to
/// panic on some damaged files, and those are only listed.
static OURS_PANICKED: AtomicBool = AtomicBool::new(false);

/// Panics name their source file, and only those of this crate begin with `src`.
fn watch_panics() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        if panic
            .location()
            .is_some_and(|at| Path::new(at.file()).starts_with("src"))
        {
            OURS_PANICKED.store(true, Ordering::Relaxed);
        }
        before(panic);
    }));
}

/// Reads on another thread, so that a file that hangs fails here instead.
struct Reader {
    files: Sender<Vec<u8>>,
    answers: Receiver<Answer>,
}

impl Reader {
    fn new(options: Options) -> Reader {
        let (files, to_read) = channel::<Vec<u8>>();
        let (answer, answers) = channel();
        std::thread::spawn(move || {
            for file in to_read {
                let before = IN_USE.load(Ordering::Relaxed);
                MOST_IN_USE.store(before, Ordering::Relaxed);
                let result = catch_unwind(AssertUnwindSafe(|| -> Result<Counts, Error> {
                    let document = read_with(&file, &limits(), &options)?;
                    // This may refuse the document, but not panic.
                    let _ = document.with_rigid_placements(&limits());
                    Ok(Counts::of(&document))
                }));
                let most = MOST_IN_USE.load(Ordering::Relaxed);
                let memory = most.saturating_sub(before);
                let result = result.ok();
                if answer.send(Answer { result, memory }).is_err() {
                    return;
                }
            }
        });
        Reader { files, answers }
    }

    /// What reading the file ends in, within the bounds.
    fn read(&self, file: Vec<u8>, name: &str) -> Result<Counts, Error> {
        self.files.send(file).unwrap();
        let answer = self.answers.recv_timeout(CASE_TIME);
        let answer = answer.unwrap_or_else(|why| panic!("{name}: no answer ({why})"));
        let memory = answer.memory;
        assert!(memory < MOST_MEMORY, "{name}: {memory} bytes in use");
        let ours = OURS_PANICKED.swap(false, Ordering::Relaxed);
        assert!(!ours, "{name}: a panic in the reader's own code");
        let result = answer.result;
        result.unwrap_or_else(|| panic!("{name}: a panic got out"))
    }
}

/// The files of a model with tags, colors, and parts in parts.
fn usual(seed: u64) -> Vec<Target> {
    let wanted = Wanted {
        trees: true,
        looks: true,
        // Each face stays as it is, so that every lost one shows in the count.
        cuts: false,
        lines: false,
    };
    targets(&Model::random(seed, wanted))
}

/// The files of a model with lines, one with walls inside its bodies, one with solids in pieces, or
/// a turned shape, in turns.
fn with_more_to_do(seed: u64) -> Vec<Target> {
    match seed % 4 {
        0 => {
            let wanted = Wanted {
                trees: true,
                looks: true,
                cuts: true,
                lines: true,
            };
            targets(&Model::random(seed, wanted))
        }
        1 => targets(&rooms::towers(seed).model),
        2 => targets(&pieces::pieces(seed).model),
        _ => round_targets(&Lathe::random(seed)),
    }
}

/// Damages the files of these seeds in every way, and reads them with these options. Without any,
/// it fails for a loss where there is no known gap, and lists the others.
fn sweep(seeds: impl IntoIterator<Item = u64>, make: fn(u64) -> Vec<Target>, options: Options) {
    let trace = std::env::var_os("RANDOM_DAMAGE_TRACE").is_some();
    let compared = options == Options::default();
    watch_panics();
    let reader = Reader::new(options);
    let (mut models, mut cases, mut refused) = (0, 0, 0);
    let mut stopped = Vec::new();
    let mut losses: BTreeMap<(&str, Damage), Vec<String>> = BTreeMap::new();
    for seed in seeds {
        models += 1;
        for (index, target) in make(seed).iter().enumerate() {
            let name = format!("seed {seed}, {}", target.name);
            let whole = reader.read(target.file(target.whole.clone()), &name);
            let whole = whole.unwrap_or_else(|why| panic!("{name}: {why}"));
            cases += STEPS;
            for step in 0..STEPS {
                let damage = DAMAGE[step as usize % DAMAGE.len()];
                let case = seed
                    .wrapping_mul(1000)
                    .wrapping_add(index as u64 * STEPS + step);
                let (bytes, what) = target.damaged(damage, &mut Random::new(case));
                let name = format!("{name}, step {step}: {what}");
                if trace {
                    // Not with `eprintln`, which the test harness keeps to itself.
                    writeln!(std::io::stderr(), "{name}").unwrap();
                }
                match reader.read(target.file(bytes), &name) {
                    Err(why) => {
                        refused += 1;
                        // A panic inside, which reading turned into an error.
                        if why.to_string().contains("the reader stopped") {
                            stopped.push(name);
                        }
                    }
                    Ok(counts) if compared && counts.hides_a_loss(&whole) => {
                        let loss = format!("{name}: {counts:?} of {whole:?}");
                        losses.entry((target.name, damage)).or_default().push(loss);
                    }
                    Ok(_) => {}
                }
            }
        }
    }

    println!("{models} models, {cases} cases, {refused} refused");
    println!("{} stopped the parser:", stopped.len());
    stopped.iter().for_each(|name| println!("  {name}"));
    for ((target, damage), of_kind) in &losses {
        let count = of_kind.len();
        println!("{target}, {damage:?}: {count} with less that do not say so:");
        of_kind.iter().for_each(|loss| println!("  {loss}"));
    }
    let gaps = |&(target, damage): &(&str, Damage)| target != PACKED && damage != Damage::CutEnd;
    losses.retain(|kind, _| !gaps(kind));
    assert!(losses.is_empty(), "less, without a word: {losses:#?}");
}

// ── tests ───────────────────────────────────────────────────────────────

/// Memory is counted for the whole process, so only one test runs at a time.
static ALONE: Mutex<()> = Mutex::new(());

#[test]
fn damaged_models_end_in_an_error_or_a_document() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    sweep(budget::seeds(0, TIME, LEAST), usual, Options::default());
}

#[test]
fn damaged_models_end_in_an_error_or_a_document_with_every_option() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    sweep(budget::seeds(0, TIME, LEAST), with_more_to_do, EVERY_OPTION);
}

/// The same for as long as asked for.
#[test]
#[ignore = "takes minutes; see the top of the file"]
fn many_damaged_models_end_in_an_error_or_a_document() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let first = budget::number_from("RANDOM_DAMAGE_SEED", 1_000_000);
    let time = budget::number_from("RANDOM_DAMAGE_SECONDS", 600);
    println!("from seed {first}, for {time} seconds");
    let time = Duration::from_secs(time);
    sweep(budget::seeds(first, time, 1), usual, Options::default());
}

/// And with every option, for as long again.
#[test]
#[ignore = "takes minutes; see the top of the file"]
fn many_damaged_models_end_in_an_error_or_a_document_with_every_option() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let first = budget::number_from("RANDOM_DAMAGE_SEED", 1_000_000);
    let time = budget::number_from("RANDOM_DAMAGE_SECONDS", 600);
    println!("every option, from seed {first}, for {time} seconds");
    let time = Duration::from_secs(time);
    sweep(budget::seeds(first, time, 1), with_more_to_do, EVERY_OPTION);
}
