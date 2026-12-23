//! A table of what the reader makes of a folder of `.skp` files, for checking public files that
//! can't be kept here. Run it with
//! `DUTCHMAN_SKP_FILES=<folder> cargo test --test table -- --ignored --nocapture`.
//! Without the variable it reads the sample files in cargo's checkout of OpenSKP, and the folder
//! `public-files` here if there is one. Never commit that folder.
//!
//! `listed_files` checks the public files of `tests/public-files`; see the README there.

use dutchman_skp::{Document, Limits};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

fn samples() -> PathBuf {
    let home = std::env::var_os("CARGO_HOME").map(PathBuf::from);
    let home = home.unwrap_or_else(|| Path::new(&std::env::var_os("HOME").unwrap()).join(".cargo"));
    let lock = include_str!("../Cargo.lock");
    let commit = lock.split("openskp?rev=").nth(1).unwrap();
    let checkouts = std::fs::read_dir(home.join("git/checkouts")).unwrap();
    checkouts
        .map(|entry| entry.unwrap().path().join(&commit[..7]))
        .map(|checkout| checkout.join("packages/rust/tests/fixtures"))
        .find(|fixtures| fixtures.is_dir())
        .expect("OpenSKP's sample files are not in cargo's checkouts")
}

fn collect(folder: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, files);
        } else if path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("skp"))
        {
            files.push(path);
        }
    }
}

/// Faces placed, closed and open bodies placed, and the size of the whole model.
fn measure(doc: &Document) -> (usize, usize, usize, [f64; 3]) {
    let identity = [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    let mut world: Vec<[f64; 16]> = Vec::new();
    for instance in &doc.instances {
        let above = instance.parent.map_or(identity, |parent| world[parent]);
        let own = instance.transform;
        world.push(std::array::from_fn(|i| {
            (0..4)
                .map(|k| above[i % 4 + 4 * k] * own[i / 4 * 4 + k])
                .sum()
        }));
    }
    let root = doc.root.map(|part| (part, identity));
    let placed = doc.instances.iter().map(|i| i.part).zip(world);
    let (mut faces, mut closed, mut open) = (0, 0, 0);
    let (mut low, mut high) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for (part, m) in root.into_iter().chain(placed) {
        for body in &doc.parts[part].bodies {
            faces += body.all_faces().count();
            *if body.closed { &mut closed } else { &mut open } += 1;
            for p in body.all_faces().flat_map(|face| &face.outer) {
                for axis in 0..3 {
                    let at =
                        m[axis] * p[0] + m[axis + 4] * p[1] + m[axis + 8] * p[2] + m[axis + 12];
                    low[axis] = low[axis].min(at);
                    high[axis] = high[axis].max(at);
                }
            }
        }
    }
    let size = std::array::from_fn(|axis| (high[axis] - low[axis]).max(0.0));
    (faces, closed, open, size)
}

#[test]
#[ignore = "reads files that are not in this repository"]
fn table() {
    if let Some(folder) = std::env::var_os("DUTCHMAN_SKP_FILES") {
        return print_table(Path::new(&folder));
    }
    print_table(&samples());
    let more = Path::new(env!("CARGO_MANIFEST_DIR")).join("public-files");
    if more.is_dir() {
        print_table(&more);
    }
}

fn print_table(folder: &Path) {
    let mut files = Vec::new();
    collect(folder, &mut files);
    files.sort();
    println!("| File | Parts | Placed | Faces | Closed | Open | Size (mm) | ms |");
    println!("|---|---|---|---|---|---|---|---|");
    // A few at a time: the biggest files take most of the time.
    let next = AtomicUsize::new(0);
    let rows: Mutex<Vec<Option<Row>>> = Mutex::new(files.iter().map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(path) = files.get(index) else { break };
                let row = row(folder, path);
                rows.lock().unwrap()[index] = Some(row);
            });
        }
    });
    let mut refused = 0;
    for row in rows.into_inner().unwrap().into_iter().flatten() {
        refused += usize::from(row.refused);
        println!("{}", row.text);
    }
    println!("{} files, {refused} refused", files.len());
}

struct Row {
    text: String,
    refused: bool,
}

fn row(folder: &Path, path: &Path) -> Row {
    let name = path.strip_prefix(folder).unwrap().display();
    let bytes = std::fs::read(path).unwrap();
    let start = Instant::now();
    let read = dutchman_skp::read(&bytes, &Limits::default());
    let rigid = read.and_then(|doc| Ok((doc.with_rigid_placements(&Limits::default())?, doc)));
    let ms = start.elapsed().as_millis();
    let (rigid, doc) = match rigid {
        Ok(both) => both,
        Err(why) => {
            return Row {
                text: format!("| {name} | refused: {why} | | | | | | {ms} |"),
                refused: true,
            }
        }
    };
    let (faces, closed, open, [x, y, z]) = measure(&doc);
    let same = measure(&rigid);
    // A scaled copy may have bent faces split into more.
    assert_eq!((closed, open), (same.1, same.2), "{name}");
    assert!(same.0 >= faces, "{name}: {faces} faces became {}", same.0);
    for (a, b) in [x, y, z].iter().zip(same.3) {
        assert!((a - b).abs() <= a * 1e-9 + 1e-6, "{name}: {a} became {b}");
    }
    let (parts, placed) = (doc.parts.len(), doc.instances.len());
    let size = format!("{x:.2} x {y:.2} x {z:.2}");
    Row {
        text: format!(
            "| {name} | {parts} | {placed} | {faces} | {closed} | {open} | {size} | {ms} |"
        ),
        refused: false,
    }
}

/// Checks a folder filled by `tests/public-files/fetch.py` against `tests/public-files/files.tsv`.
#[test]
#[ignore = "reads files that are not in this repository"]
fn listed_files() {
    let Some(folder) = std::env::var_os("DUTCHMAN_SKP_PUBLIC_FILES") else {
        println!("DUTCHMAN_SKP_PUBLIC_FILES is not set: nothing checked");
        return;
    };
    let limits = Limits::default();
    let mut wrong = Vec::new();
    let list = include_str!("public-files/files.tsv");
    for line in list.lines().skip(1) {
        let cells: Vec<&str> = line.split('\t').collect();
        let [name, .., expect, detail, _] = cells[..] else {
            panic!("short line: {line}");
        };
        let bytes = match std::fs::read(Path::new(&folder).join(name)) {
            Ok(bytes) => bytes,
            Err(why) => {
                wrong.push(format!("{name}: {why}"));
                continue;
            }
        };
        let read = dutchman_skp::read(&bytes, &limits).and_then(|doc| {
            doc.with_rigid_placements(&limits)?;
            Ok(doc)
        });
        match (expect, read) {
            ("opens", Ok(doc)) => {
                let size = measure(&doc).3;
                if !same_size(size, detail) {
                    wrong.push(format!("{name}: size {size:?}, listed {detail}"));
                }
            }
            ("refused", Err(why)) => {
                // The list doesn't repeat the parser's own words.
                let start = match detail {
                    "the parser can't read this file yet" => "not a readable SketchUp file",
                    other => other,
                };
                if !why.to_string().starts_with(start) {
                    wrong.push(format!("{name}: refused with \"{why}\", listed {detail}"));
                }
            }
            ("opens", Err(why)) => wrong.push(format!("{name}: refused: {why}")),
            ("refused", Ok(_)) => wrong.push(format!("{name}: opens, listed as refused")),
            _ => panic!("neither opens nor refused: {line}"),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Whether `size` is the listed one, three numbers with two decimals.
fn same_size(size: [f64; 3], listed: &str) -> bool {
    let listed: Vec<f64> = listed.split(" x ").filter_map(|n| n.parse().ok()).collect();
    listed.len() == 3
        && listed
            .iter()
            .zip(size)
            .all(|(want, got)| (want - got).abs() <= 0.006 + want.abs() * 1e-9)
}
