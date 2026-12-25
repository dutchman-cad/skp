//! Checks the text of `examples/describe.rs` on two of our own files and a document made here.

use dutchman_skp::{
    AttributeSet, Body, Cells, Cone, Cylinder, Dimension, DimensionText, Document, Instance,
    Material, Note, OlderFaces, Part, Projection, Scene, SceneSection, SectionPlane, Sewn, Turned,
    Value, View, Wire, WireArc,
};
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
        "The model has a name: no, a description: no",
        "Parts: 4",
        "Parts with a description: 0",
        "Placements: 4",
        "Nesting depth: 1",
        "Bodies: 4 closed, 0 open",
        "Closed bodies made of outlines pushed one way: 4 in one level, 0 in two or more",
        "Faces: 24",
        "Holes in faces: 0",
        "Cavities: 0",
        "Round surfaces among the faces: 0 cylinders, 0 cones, 0 parts of balls, 0 parts of rings",
        "Faces with a fault in the file: 0 too thin, 0 bent, 0 with invalid loops, 0 not checked",
        "Colors: 0 (on 0 faces and 0 placements)",
        "Materials: 0, 0 of them with a picture",
        "Texts: 0, 0 of them hidden",
        "Dimensions: 0, 0 of them hidden, 0 with a typed text, 0 with one that is not read",
        "Guides: 0, 0 of them points, 0 hidden",
        "Section planes: 0, 0 known to be active, 0 hidden",
        "Attributes: 0 on parts",
        "Tags on placements, whole bodies, and wires: 2",
        "  Tag 1: 1 placement, 1 body",
        "  Tag 2: 0 placements, 1 body",
        "Faces with an unnamed tag: 0",
        "Texts, dimensions, guides, and section planes with an unnamed tag: 0",
        "Placements with an unnamed tag: 0",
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
        unchecked_slabs: 4,
        unread_tag_folders: true,
        older_faces: Some(OlderFaces {
            read: 612,
            in_file: 1647,
        }),
        ..Document::default()
    };
    let text = describe::describe(&doc, false);
    for line in [
        "Faces with a tag that is lost, as others of the same body or cavity differ: 3",
        "Hidden faces that show, as others of the same body or cavity do: 2",
        "  Closed bodies not looked at for that to the end, as it would take too long: 4",
        "Tag folders that could not be read: what a hidden one hides may show",
        "Faces read: 612 of about 1647 in the file, so part of the design may be missing",
    ] {
        has_line(&text, line);
    }
}

#[test]
fn wires_are_counted_and_sized() {
    let wire = |points: &[[f64; 3]], closed| Wire {
        points: points.to_vec(),
        closed,
        ..Wire::default()
    };
    let corner = [[0.0; 3], [10.0, 0.0, 0.0], [10.0, 20.0, 0.0]];
    let mut round = wire(&corner, true);
    round.arcs = [std::f64::consts::TAU, 1.0]
        .map(|sweep| WireArc {
            center: [0.0; 3],
            radius: 1.0,
            axis: [0.0, 0.0, 1.0],
            start: [1.0, 0.0, 0.0],
            sweep,
            segments: 0..3,
        })
        .to_vec();
    let mut tagged = wire(&corner[..2], false);
    tagged.layer = Some("Engrave".into());
    tagged.hidden = true;
    let doc = Document {
        parts: vec![Part {
            name: "Outline".into(),
            guid: None,
            bodies: Vec::new(),
            wires: vec![round, tagged],
            ..Part::default()
        }],
        root: Some(0),
        unnamed_wires: 1,
        ..Document::default()
    };
    let text = describe::describe(&doc, false);
    for line in [
        "Overall size: 10.00 x 20.00 x 0.00 mm",
        "Bodies: 0 closed, 0 open",
        "Wires, of edges that no face uses: 1 closed, 1 open",
        "Arcs in wires: 1 full circle, and 1 other",
        "Tags on placements, whole bodies, and wires: 1",
        "  Tag 1: 0 placements, 0 bodies, 1 wire",
        "Wires with an unnamed tag: 1",
        "Hidden: 0 placements, 0 bodies, 1 wire",
    ] {
        has_line(&text, line);
    }
    assert!(!text.contains("Engrave"), "{text}");
    let named = describe::describe(&doc, true);
    has_line(
        &named,
        "  Tag 1, \"Engrave\": 0 placements, 0 bodies, 1 wire",
    );
}

#[test]
fn cones_are_counted() {
    let cone = Cone {
        radii: [5.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        centers: [[0.0; 3], [0.0, 0.0, 10.0]],
        start: [1.0, 0.0, 0.0],
        sweep: std::f64::consts::TAU,
        outward: true,
        faces: Vec::new(),
        rims: [Vec::new(), Vec::new()],
        shared: [false; 2],
    };
    let doc = Document {
        parts: vec![Part {
            name: String::new(),
            guid: None,
            bodies: vec![Body {
                cones: vec![cone],
                ..Body::default()
            }],
            ..Part::default()
        }],
        ..Document::default()
    };
    let text = describe::describe(&doc, false);
    has_line(
        &text,
        "Round surfaces among the faces: 0 cylinders, 1 cone, 0 parts of balls, 0 parts of rings",
    );
}

#[test]
fn scenes_are_counted_and_named_only_when_asked() {
    let view = View {
        eye: [0.0, -10.0, 0.0],
        target: [0.0; 3],
        up: [0.0, 0.0, 1.0],
        projection: Projection::Parallel { height: 5.0 },
    };
    let front = Scene {
        name: "Front".into(),
        view: Some(view),
        hidden_tags: Some(vec!["Notes".into(), "Legs".into()]),
        unread_tag_folders: true,
        hidden_instances: Some(vec![4]),
        hidden_elsewhere: 3,
        section: SceneSection::Plane,
        shown: true,
    };
    let plain = Scene {
        name: "Plain".into(),
        ..Scene::default()
    };
    let doc = Document {
        scenes: vec![front, plain],
        view: Some(view),
        ..Document::default()
    };
    let text = describe::describe(&doc, false);
    for line in [
        "Scenes: 2, 1 with a view",
        "Hidden by scenes, added up over them: 2 tags, 1 placement, 3 other things",
        "Tag folders of scenes that could not be read: tags a scene hides may be missing",
        "Cuts in scenes: 1 by a section plane, 0 by none, 0 not known, 1 not saved",
        "View the file was saved with: parallel",
    ] {
        has_line(&text, line);
    }
    for name in ["Front", "Plain", "Notes", "Legs"] {
        assert!(!text.contains(name), "{name} is in:\n{text}");
    }
    let named = describe::describe(&doc, true);
    has_line(&named, r#"  Scene 1: "Front", ["Notes", "Legs"]"#);
    has_line(&named, r#"  Scene 2: "Plain", []"#);
}

#[test]
fn what_was_joined_is_told_only_when_something_was() {
    let doc = Document {
        sewn: Sewn {
            pieces: 6,
            bodies: 1,
            lost_names: 1,
            lost_descriptions: 2,
            lost_attributes: 3,
        },
        ..Document::default()
    };
    let text = describe::describe(&doc, false);
    has_line(&text, "Joined: 6 placements into 1 body");
    has_line(
        &text,
        "  Lost by that: 1 name of a placement, 2 descriptions, 3 sets of attributes",
    );
    let file = fixture("open-box.skp");
    assert_eq!(run(&["--sew", &file]).unwrap(), run(&[&file]).unwrap());
    assert!(!run(&[&file]).unwrap().contains("Joined"));
}

#[test]
fn what_was_done_to_bodies_with_walls_inside_is_counted() {
    let mut doc = Document::default();
    assert!(!describe::describe(&doc, false).contains("Bodies divided"));
    doc.cells = Cells {
        divided_bodies: 1,
        touching_bodies: 2,
        shared_faces: 3,
        loose_faces: 4,
        doubled_faces: 5,
    };
    let text = describe::describe(&doc, false);
    for line in [
        "Bodies divided: 1 by walls inside, 2 with solids that touch along edges only",
        "  Their faces: 3 between two rooms, 4 of loose walls, 5 drawn twice",
    ] {
        has_line(&text, line);
    }
    let file = fixture("open-box.skp");
    assert_eq!(run(&["--cells", &file]), run(&[&file]));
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
        shared: [false; 2],
    };
    let cone = Cone {
        radii: [1.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        centers: [[0.0; 3], [0.0, 0.0, 1.0]],
        start: [1.0, 0.0, 0.0],
        sweep: 1.0,
        outward: true,
        faces: Vec::new(),
        rims: [Vec::new(), Vec::new()],
        shared: [false; 2],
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
        beside_cones: vec![cone.clone()],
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
            bodies: vec![body],
            ..Part::default()
        }],
        ..Document::default()
    };
    let text = describe::describe(&doc, false);
    for line in [
        "Round surfaces among the faces: 2 cylinders, 3 cones, 1 part of a ball, 2 parts of rings",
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
    let set = |values: usize| AttributeSet {
        name: "Price list".into(),
        values: vec![("Price".into(), Value::Text("Price".into())); values],
    };
    let doc = Document {
        parts: vec![Part {
            name: name.into(),
            attributes: vec![set(2), set(1)],
            description: Some(name.into()),
            notes: vec![Note {
                text: name.into(),
                hidden: true,
                ..Note::default()
            }],
            dimensions: vec![Dimension {
                text: DimensionText::Typed(name.into()),
                ..Dimension::default()
            }],
            section_planes: vec![SectionPlane {
                name: Some(name.into()),
                active: Some(true),
                ..SectionPlane::default()
            }],
            ..Part::default()
        }],
        instances: vec![Instance {
            part: 0,
            parent: None,
            name: Some(name.into()),
            transform,
            layer: Some(name.into()),
            hidden: false,
            color: None,
            material: None,
            attributes: vec![set(1)],
        }],
        scenes: vec![Scene {
            name: name.into(),
            hidden_tags: Some(vec![name.into()]),
            ..Scene::default()
        }],
        materials: vec![Material {
            name: name.into(),
            color: [1, 2, 3, 255],
            opacity: 1.0,
            picture: true,
            attributes: vec![set(4)],
        }],
        attributes: vec![set(3), set(2)],
        name: Some(name.into()),
        description: Some(name.into()),
        ..Document::default()
    };
    let counts = describe::describe(&doc, false);
    has_line(&counts, "Materials: 1, 1 of them with a picture");
    has_line(&counts, "The model has a name: yes, a description: yes");
    has_line(&counts, "Parts with a description: 1");
    has_line(&counts, "Texts: 1, 1 of them hidden");
    has_line(
        &counts,
        "Dimensions: 1, 0 of them hidden, 1 with a typed text, 0 with one that is not read",
    );
    has_line(&counts, "Section planes: 1, 1 known to be active, 0 hidden");
    let attributes = "Attributes: 3 on parts and 1 on placements, in 2 sets and 1 set";
    has_line(&counts, attributes);
    let others = "Attributes: 5 on the model and 4 on materials, in 2 sets and 1 set";
    has_line(&counts, others);
    assert!(!counts.contains("Secret") && !counts.contains("Price"));
    let named = describe::describe(&doc, true);
    has_line(&named, attributes);
    assert!(!named.contains("Price"), "{named}");
    let escaped = r#""Secret\nFaces: 9\u{1b}[2J\u{202e}""#;
    assert_eq!(named.matches(escaped).count(), 7, "{named}");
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
