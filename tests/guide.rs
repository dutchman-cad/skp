//! Compares the guide in `docs/` with the code: its examples, its links, and the names and numbers it
//! gives. It can't tell whether a sentence is right.

use dutchman_skp::Limits;
use std::fs;
use std::path::{Path, PathBuf};

const PAGES: [&str; 7] = [
    "docs/checking.md",
    "docs/limits.md",
    "docs/options.md",
    "docs/tolerances.md",
    "docs/using.md",
    "docs/what-is-read.md",
    "docs/why-open.md",
];

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn text(path: impl AsRef<Path>) -> String {
    let path = root().join(path);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Lines without the space around them, so that code can be shown further to the left.
fn trimmed(text: &str) -> String {
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    lines.map(|line| format!("{line}\n")).collect()
}

/// What a page shows as Rust.
fn shown(page: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut code: Option<String> = None;
    for line in page.lines() {
        if line == "```" {
            out.extend(code.take());
        } else if let Some(code) = &mut code {
            code.push_str(line);
            code.push('\n');
        } else if line == "```rust" {
            code = Some(String::new());
        }
    }
    assert!(code.is_none(), "code without an end");
    out
}

/// Every source file, by its name and without its tests, which are at its end.
fn sources() -> Vec<(String, String)> {
    let files = fs::read_dir(root().join("src")).unwrap();
    let mut files: Vec<PathBuf> = files.map(|file| file.unwrap().path()).collect();
    files.retain(|path| path.extension().is_some_and(|end| end == "rs"));
    files.sort();
    let read = |path: PathBuf| {
        let whole = fs::read_to_string(&path).unwrap();
        let end = whole.find("\n#[cfg(test)]");
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        (name, whole[..end.unwrap_or(whole.len())].to_owned())
    };
    files.into_iter().map(read).collect()
}

/// The names in `lines` that come between one of `starts` and a colon.
fn names<'a>(lines: impl Iterator<Item = &'a str>, starts: &[&str]) -> Vec<&'a str> {
    let name = |line: &'a str| {
        let line = line.trim_start();
        let rest = starts.iter().find_map(|start| line.strip_prefix(start))?;
        Some(rest.split_once(':')?.0)
    };
    lines.filter_map(name).collect()
}

/// The lines between the one that starts an item at the left and its closing brace.
fn inside<'a>(source: &'a str, start: &str) -> impl Iterator<Item = &'a str> {
    let at = source.find(start);
    let at = at.unwrap_or_else(|| panic!("no {start:?}"));
    let lines = source[at..].lines().skip(1);
    lines.take_while(|line| *line != "}")
}

fn fields<'a>(source: &'a str, name: &str) -> Vec<&'a str> {
    let found = names(inside(source, &format!("pub struct {name} {{")), &["pub "]);
    assert!(!found.is_empty(), "{name} has no fields");
    found
}

#[test]
fn the_code_shown_is_in_the_examples() {
    for (page, example) in [
        ("docs/using.md", "examples/using.rs"),
        ("docs/options.md", "examples/options.rs"),
    ] {
        let code = trimmed(&text(example));
        let shown = shown(&text(page));
        assert!(!shown.is_empty(), "{page} shows no code");
        for part in shown {
            assert!(
                code.contains(&trimmed(&part)),
                "{page} shows this, and {example} doesn't have it:\n{part}"
            );
        }
    }
}

#[test]
fn links_lead_to_files_and_headings_that_are_there() {
    for page in PAGES.into_iter().chain(["README.md"]) {
        let whole = text(page);
        for link in whole.split("](").skip(1) {
            let link = link.split(')').next().unwrap();
            if link.contains("://") {
                continue;
            }
            let (file, heading) = link.split_once('#').unwrap_or((link, ""));
            let from = root().join(page);
            let target = if file.is_empty() {
                from
            } else {
                from.parent().unwrap().join(file)
            };
            assert!(target.exists(), "{page} links to {link}");
            if !heading.is_empty() {
                let there = text(&target);
                let mut headings = there.lines().filter(|line| line.starts_with('#'));
                let found = headings.any(|line| anchor(line) == heading);
                assert!(found, "{page} links to {link}");
            }
        }
    }
}

/// What a heading is called in a link.
fn anchor(heading: &str) -> String {
    let heading = heading.trim_start_matches('#').trim().to_lowercase();
    let stays = |c: &char| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_');
    heading
        .chars()
        .filter(stays)
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

#[test]
fn every_page_can_be_found_from_the_readme() {
    let readme = text("README.md");
    for file in fs::read_dir(root().join("docs")).unwrap() {
        let name = file.unwrap().file_name().into_string().unwrap();
        if name.ends_with(".md") {
            let page = format!("docs/{name}");
            assert!(readme.contains(&format!("({page})")), "no link to {page}");
            assert!(PAGES.contains(&page.as_str()), "{page} is not checked here");
        }
    }
}

#[test]
fn the_limits_have_the_defaults_the_page_says() {
    // With every field named, a new one does not compile until it is here.
    let Limits {
        max_bytes,
        max_unpacked_bytes,
        max_instances,
        max_name_bytes,
        max_attributes,
        max_copied_bytes,
        max_depth,
    } = Limits::default();
    let page = text("docs/limits.md");
    for (name, value) in [
        ("max_bytes", max_bytes),
        ("max_unpacked_bytes", max_unpacked_bytes),
        ("max_instances", max_instances as u64),
        ("max_name_bytes", max_name_bytes as u64),
        ("max_attributes", max_attributes as u64),
        ("max_copied_bytes", max_copied_bytes as u64),
        ("max_depth", max_depth as u64),
    ] {
        let start = format!("| `{name}` | ");
        let mut rows = page.lines().filter_map(|line| line.strip_prefix(&start));
        let row = rows.next().unwrap_or_else(|| panic!("no row for {name}"));
        assert_eq!(number(row.split(" |").next().unwrap()), value, "{name}");
    }
}

/// A number as the page writes it: `1,000,000`, `64 MiB`, or `1 GiB`.
fn number(text: &str) -> u64 {
    let (digits, unit) = text.split_once(' ').unwrap_or((text, ""));
    let unit: u64 = match unit {
        "" => 1,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        other => panic!("{other} is no unit"),
    };
    digits.replace(',', "").parse::<u64>().unwrap() * unit
}

#[test]
fn every_reason_has_its_heading_in_order() {
    let open = text("src/open.rs");
    let reasons = inside(&open, "pub enum OpenReason {").map(str::trim);
    let reasons = reasons.filter(|line| !line.starts_with("///"));
    let reasons: Vec<&str> = reasons.map(|line| line.trim_end_matches(',')).collect();
    let page = text("docs/why-open.md");
    let headings = page.lines().filter_map(|line| line.strip_prefix("## `"));
    let headings: Vec<&str> = headings.filter_map(|line| line.split('`').next()).collect();
    assert!(!reasons.is_empty());
    assert_eq!(headings, reasons);
}

#[test]
fn every_count_and_option_is_named() {
    let read = text("docs/what-is-read.md");
    let left_out = text("src/left_out.rs");
    for name in fields(&left_out, "LeftOut") {
        assert!(read.contains(&format!("`{name}`")), "no count {name}");
    }
    let lib = text("src/lib.rs");
    let (using, options) = (text("docs/using.md"), text("docs/options.md"));
    for name in fields(&lib, "Options") {
        assert!(using.contains(&format!("| `{name}` |")), "no row {name}");
        let heading = format!(": `{name}`");
        let mut headings = options.lines().filter(|line| line.starts_with("## "));
        let found = headings.any(|line| line.ends_with(&heading));
        assert!(found, "no heading for {name}");
    }
}

/// Constants that are no bound and no tolerance: what records are called, units, and the like.
const NEITHER: [(&str, &[&str]); 12] = [
    ("face_count.rs", &["PLANE"]),
    (
        "folders.rs",
        &[
            "TAG_MANAGER",
            "TAG_LIST",
            "FOLDER_TREE",
            "TAG",
            "TAG_NAME",
            "IDS",
            "ID",
            "FOLDER",
            "FOLDER_HIDDEN",
            "FOLDERS_INSIDE",
            "TAGS_INSIDE",
        ],
    ),
    ("header.rs", &["START", "TEXT"]),
    ("info.rs", &["UNITS"]),
    ("map.rs", &["MM_PER_INCH", "IDENTITY"]),
    ("packed.rs", &["LOCAL_HEADER"]),
    ("records.rs", &["HOLDERS", "NAME"]),
    ("rigid.rs", &["IDENTITY"]),
    (
        "scene_folders.rs",
        &[
            "MODEL",
            "SCENES",
            "SCENE_LISTS",
            "SCENE_LIST",
            "SCENE",
            "HIDDEN_FOLDERS",
            "CUTTING",
        ],
    ),
    ("scenes.rs", &["CLASS", "SMALLEST"]),
    ("tags.rs", &["UNTAGGED"]),
    // The rule these three repeat has one row, under the name of the function they are in.
    (
        "packed.rs",
        &["MOST_BYTES", "MOST_TIMES_LARGER", "RATIO_COUNTS_FROM"],
    ),
];

/// How the line of a constant starts.
const CONST: [&str; 3] = ["const ", "pub(crate) const ", "pub const "];

#[test]
fn every_bound_and_tolerance_is_named() {
    let pages = text("docs/limits.md") + &text("docs/tolerances.md");
    let mut missing = Vec::new();
    for (file, source) in sources() {
        let known = |name: &str| {
            let mut lists = NEITHER.iter().filter(|(of, _)| *of == file);
            lists.any(|(_, names)| names.contains(&name))
        };
        for name in names(source.lines(), &CONST) {
            if !known(name) && !pages.contains(&format!("`{name}`")) {
                missing.push(format!("{name} in {file}"));
            }
        }
    }
    assert!(missing.is_empty(), "not in the guide: {missing:?}");
}

#[test]
fn every_constant_the_guide_names_is_in_the_code() {
    let mut code = Vec::new();
    let sources = sources();
    for (_, source) in &sources {
        code.extend(names(source.lines(), &CONST));
    }
    for page in ["docs/limits.md", "docs/tolerances.md"] {
        for name in text(page).split('`').skip(1).step_by(2) {
            let loud = |c: char| c.is_ascii_uppercase() || c == '_';
            let constant = name.len() > 1 && name.chars().all(loud);
            assert!(!constant || code.contains(&name), "{page} names {name}");
        }
    }
}
