//! Checks the text of `examples/describe.rs` on two of our own files and a document made here.

use dutchman_skp::{Body, Cylinder, Document, Instance, Part, Turned};
use std::ffi::OsString;
use std::path::Path;

#[path = "../examples/describe.rs"]
#[allow(dead_code)] // Its `main` is for the example.
mod describe;

fn run(args: &[&str]) -> Result<String, (u8, String)> {
    let args: Vec<OsString> = args.iter().map(Into::into).collect();
    describe::run(&args)
}

fn fixture(name: &str) -> String {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    folder.join(name).to_str().unwrap().to_owned()
}

fn has_line(text: &str, start: &str) {
    assert!(
        text.lines().any(|line| line.starts_with(start)),
        "no {start:?} in:\n{text}"
    );
}

#[test]
fn hidden_and_tagged_boxes_are_counted_and_not_named() {
    let file = fixture("hidden-and-tagged.skp");
    let text = run(&[&file]).unwrap();
    for line in [
        "Overall size: 96.00 x 72.00 x 30.00 mm",
        "Parts: 4",
        "Placements: 4",
        "Nesting depth: 1",
        "Bodies: 4 closed, 0 open",
        "Faces: 24",
        "Holes in faces: 0",
        "Cavities: 0",
        "Round surfaces: 0 cylinders, 0 parts of balls, 0 parts of rings",
        "Faces with a fault in the file: 0 too thin, 0 bent, 0 with invalid loops, 0 not checked",
        "Colors: 0 (on 0 faces and 0 placements)",
        "Tags on placements and whole bodies: 2",
        "  Tag 1: 1 placement, 1 body",
        "  Tag 2: 0 placements, 1 body",
        "Faces with an unnamed tag: 0",
        "Faces with a tag that is lost, as others of the same body or cavity differ: 0",
        "Hidden: 2 placements, 1 body",
        "Hidden faces that show, as others of the same body or cavity do: 0",
    ] {
        has_line(&text, line);
    }
    for name in ["Notes", "Frame", "hidden-and-tagged"] {
        assert!(!text.contains(name), "{name} is in:\n{text}");
    }

    let named = run(&["--names", &file]).unwrap();
    has_line(&named, "What dutchman-skp read. This text has names");
    has_line(&named, "  Tag 1, \"Notes\": 1 placement, 1 body");
    has_line(&named, "  Tag 2, \"Frame\": 0 placements, 1 body");
}

#[test]
fn the_size_follows_nested_turns() {
    let file = fixture("nested-turns.skp");
    let text = run(&[&file]).unwrap();
    has_line(&text, "Overall size: 10.00 x 2.00 x 4.00 mm");
    has_line(&text, "Parts: 3");
    has_line(&text, "Nesting depth: 3");
    has_line(&text, "Bodies: 1 closed, 0 open");
    assert!(!text.contains("Assembly"), "{text}");
    has_line(&run(&[&file, "--names"]).unwrap(), "  Part 1: \"Assembly\"");
}

#[test]
fn an_open_body_comes_with_its_reason() {
    let text = run(&[&fixture("open-box.skp")]).unwrap();
    has_line(&text, "Bodies: 0 closed, 1 open");
    has_line(&text, "  Open, an edge has only one face: 1");
}

#[test]
fn faces_that_lose_their_tag_or_show_are_counted() {
    let doc = Document {
        shown_hidden_faces: 2,
        untagged_faces: 3,
        unread_tag_folders: true,
        ..Document::default()
    };
    let text = describe::describe(&doc, false);
    for line in [
        "Faces with a tag that is lost, as others of the same body or cavity differ: 3",
        "Hidden faces that show, as others of the same body or cavity do: 2",
        "Tag folders that could not be read: what a hidden one hides may show",
    ] {
        has_line(&text, line);
    }
}

#[test]
fn round_surfaces_are_counted() {
    let cylinder = Cylinder {
        radius: 1.0,
        axis: [0.0, 0.0, 1.0],
        centers: [[0.0; 3], [0.0, 0.0, 1.0]],
        start: [1.0, 0.0, 0.0],
        sweep: 1.0,
        outward: true,
        faces: Vec::new(),
        rims: [Vec::new(), Vec::new()],
    };
    let turned = |ring_radius, profile_from_file, beside| Turned {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        ring_radius,
        profile_radius: 1.0,
        start: [1.0, 0.0, 0.0],
        sweep: 1.0,
        profile_start: 0.0,
        profile_sweep: 1.0,
        outward: true,
        profile_from_file,
        faces: Vec::new(),
        rims: Vec::new(),
        set: 0,
        beside,
    };
    let body = Body {
        cylinders: vec![cylinder.clone()],
        turned: vec![
            turned(0.0, true, Vec::new()),
            turned(5.0, true, vec![cylinder]),
            turned(6.0, false, Vec::new()),
        ],
        ..Body::default()
    };
    let doc = Document {
        parts: vec![Part {
            name: String::new(),
            guid: None,
            bodies: vec![body],
        }],
        ..Document::default()
    };
    let text = describe::describe(&doc, false);
    for line in [
        "Round surfaces: 2 cylinders, 1 part of a ball, 2 parts of rings",
        "  Parts of balls and rings whose profile is worked out from corners: 1",
    ] {
        has_line(&text, line);
    }
}

#[test]
fn a_name_can_not_add_a_line_or_a_control_character() {
    let name = "Secret\nFaces: 9\u{1b}[2J\u{202e}";
    let mut transform = [0.0; 16];
    for i in [0, 5, 10, 15] {
        transform[i] = 1.0;
    }
    let doc = Document {
        parts: vec![Part {
            name: name.into(),
            guid: None,
            bodies: Vec::new(),
        }],
        instances: vec![Instance {
            part: 0,
            parent: None,
            name: Some(name.into()),
            transform,
            layer: Some(name.into()),
            hidden: false,
            color: None,
        }],
        ..Document::default()
    };
    assert!(!describe::describe(&doc, false).contains("Secret"));
    let named = describe::describe(&doc, true);
    let escaped = r#""Secret\nFaces: 9\u{1b}[2J\u{202e}""#;
    assert_eq!(named.matches(escaped).count(), 3, "{named}");
    assert_eq!(named.matches("\nFaces: ").count(), 1, "{named}");
    assert!(!named.contains(['\u{1b}', '\u{202e}']));
}

#[test]
fn a_refusal_is_the_error_alone() {
    let other = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let (code, why) = run(&[other.to_str().unwrap()]).unwrap_err();
    assert_eq!(code, 1);
    assert!(why.starts_with("not a readable SketchUp file: "), "{why}");
    assert!(!why.contains('\n') && !why.contains("Cargo"), "{why}");
    assert_eq!(run(&[&fixture("no-such-file.skp")]).unwrap_err().0, 1);
    let wrong: [&[&str]; 3] = [&[], &["--name", "a.skp"], &["a.skp", "b.skp"]];
    for args in wrong {
        assert_eq!(run(args).unwrap_err().0, 2, "{args:?}");
    }
}

#[test]
fn a_name_quoted_in_an_error_is_left_out() {
    let why = "ZIP entry 'materials/Ann's\noak/material.xml' declares 5 bytes";
    assert_eq!(
        describe::refusal(why, false),
        "ZIP entry '(name left out)' declares 5 bytes"
    );
    assert_eq!(
        describe::refusal(why, true),
        r"ZIP entry 'materials/Ann's\noak/material.xml' declares 5 bytes"
    );
}
