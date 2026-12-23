//! Runs every `.skp` in `tests/fixtures/` and checks it against the `.expected.json` beside it:
//! parts, instances, faces, bounding box, closed or open per body, and whatever else that file
//! asks for. See tests/fixtures/README.md.

use serde::Deserialize;
use std::path::Path;

type Bbox = [[f64; 3]; 2];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    /// Component definitions, each counted once.
    parts: usize,
    /// Placed instances, nested ones included.
    instances: usize,
    /// Faces over every body of every part, counted once per part (not per instance).
    faces: usize,
    /// Bounding box of every placed face, in millimeters: [[min x, y, z], [max x, y, z]].
    bbox: [[f64; 3]; 2],
    /// Closed (true) or open (false), per body, in the order the reader returns them.
    closed: Vec<bool>,
    /// Allowed bounding-box difference in millimeters.
    #[serde(default = "tolerance")]
    tolerance_mm: f64,
    /// Faces whose tag could not be named.
    #[serde(default)]
    unnamed_tags: usize,
    // The rest are checked only when given. Lists per body follow the order of `closed`.
    /// Cavities per body.
    cavities: Option<Vec<usize>>,
    /// Box around each body's outer shell, in the part's own millimeters.
    body_bboxes: Option<Vec<Bbox>>,
    /// Box around each cavity, body by body.
    cavity_bboxes: Option<Vec<Bbox>>,
    /// Box around each hole in a face, face by face.
    hole_bboxes: Option<Vec<Bbox>>,
    body_hidden: Option<Vec<bool>>,
    body_tags: Option<Vec<Option<String>>>,
    /// The instance each instance is nested in.
    parents: Option<Vec<Option<usize>>>,
    /// Per instance, relative to its parent: where the x, y, and z axes point, and the origin.
    transforms: Option<Vec<[[f64; 3]; 4]>>,
    instance_hidden: Option<Vec<bool>>,
    instance_tags: Option<Vec<Option<String>>>,
    instance_colors: Option<Vec<Option<[u8; 4]>>>,
    /// Every painted face, in any order.
    face_colors: Option<Vec<FaceColor>>,
    /// Parts once every placement is a rotation and a move.
    rigid_parts: Option<usize>,
    /// Volume of every placed closed body together, cavities and holes taken off, in cubic
    /// millimeters.
    volume: Option<f64>,
    /// The unit the file shows lengths in, such as `Millimeter`.
    unit: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FaceColor {
    rgba: [u8; 4],
    bbox: Bbox,
}

fn tolerance() -> f64 {
    0.01
}

fn placed_points(doc: &dutchman_skp::Document) -> Vec<[f64; 3]> {
    fn apply(m: &[f64; 16], p: [f64; 3]) -> [f64; 3] {
        [
            m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
            m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
            m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
        ]
    }
    let face_points = |part: usize| {
        doc.parts[part]
            .bodies
            .iter()
            .flat_map(|b| b.all_faces())
            .flat_map(|f| f.outer.iter().chain(f.holes.iter().flatten()))
            .copied()
            .collect::<Vec<_>>()
    };
    let mut out = doc.root.map(face_points).unwrap_or_default();
    for (i, inst) in doc.instances.iter().enumerate() {
        let mut chain = vec![inst.transform];
        let mut at = inst.parent;
        while let Some(p) = at {
            chain.push(doc.instances[p].transform);
            at = doc.instances[p].parent;
            assert!(
                chain.len() <= doc.instances.len() + 1,
                "instance {i} nests in a cycle"
            );
        }
        for p in face_points(inst.part) {
            out.push(chain.iter().fold(p, |q, m| apply(m, q)));
        }
    }
    out
}

/// The volume inside these faces, which is negative when they look inward.
fn volume<'a>(faces: impl IntoIterator<Item = &'a dutchman_skp::Face>) -> f64 {
    let mut six = 0.0;
    for face in faces {
        for around in std::iter::once(&face.outer).chain(&face.holes) {
            let [a, b, c] = around[0];
            for pair in around.windows(2) {
                let ([d, e, f], [g, h, i]) = (pair[0], pair[1]);
                six += a * (e * i - f * h) + b * (f * g - d * i) + c * (d * h - e * g);
            }
        }
    }
    six / 6.0
}

/// How many times larger a placement makes a volume, whatever way around.
fn growth(m: &[f64; 16]) -> f64 {
    let turned = m[0] * (m[5] * m[10] - m[6] * m[9]) - m[1] * (m[4] * m[10] - m[6] * m[8])
        + m[2] * (m[4] * m[9] - m[5] * m[8]);
    turned.abs()
}

/// The volume of every placed closed body. Each has to look outward, as a part of its own.
fn placed_volume(doc: &dutchman_skp::Document, name: &str) -> f64 {
    let of_part = |part: usize| -> f64 {
        let closed = doc.parts[part].bodies.iter().filter(|b| b.closed);
        closed
            .map(|body| {
                let size = volume(body.all_faces());
                assert!(size > 0.0, "{name}: part {part} is inside out: {size}");
                size
            })
            .sum()
    };
    let mut total = doc.root.map(of_part).unwrap_or_default();
    for instance in &doc.instances {
        let mut size = of_part(instance.part) * growth(&instance.transform);
        let mut at = instance.parent;
        while let Some(parent) = at {
            size *= growth(&doc.instances[parent].transform);
            at = doc.instances[parent].parent;
        }
        total += size;
    }
    total
}

fn bbox<'a>(points: impl IntoIterator<Item = &'a [f64; 3]>) -> Bbox {
    let mut out = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    for p in points {
        for axis in 0..3 {
            out[0][axis] = out[0][axis].min(p[axis]);
            out[1][axis] = out[1][axis].max(p[axis]);
        }
    }
    out
}

fn near(a: &Bbox, b: &Bbox, tolerance: f64) -> bool {
    let mut pairs = a.as_flattened().iter().zip(b.as_flattened());
    pairs.all(|(a, b)| (a - b).abs() <= tolerance)
}

fn check_boxes(got: &[Bbox], wanted: &[Bbox], tolerance: f64, what: &str) {
    assert!(
        got.len() == wanted.len() && got.iter().zip(wanted).all(|(a, b)| near(a, b, tolerance)),
        "{what}: {got:?}, expected {wanted:?}"
    );
}

/// The fields that only some expected files give.
fn check_details(doc: &dutchman_skp::Document, expected: &Expected, name: &str) {
    let tolerance = expected.tolerance_mm;
    let bodies: Vec<_> = doc.parts.iter().flat_map(|p| p.bodies.iter()).collect();
    assert_eq!(
        doc.unnamed_tags, expected.unnamed_tags,
        "{name}: unnamed tags"
    );
    if let Some(wanted) = &expected.unit {
        let got = doc.unit.map(|unit| format!("{unit:?}"));
        assert_eq!(got.as_ref(), Some(wanted), "{name}: unit");
    }
    if let Some(wanted) = &expected.cavities {
        let got: Vec<_> = bodies.iter().map(|b| b.cavities.len()).collect();
        assert_eq!(&got, wanted, "{name}: cavities per body");
    }
    if let Some(wanted) = &expected.body_bboxes {
        let got: Vec<_> = bodies
            .iter()
            .map(|b| bbox(b.faces.iter().flat_map(|f| &f.outer)))
            .collect();
        check_boxes(&got, wanted, tolerance, &format!("{name}: body boxes"));
    }
    if let Some(wanted) = &expected.cavity_bboxes {
        let got: Vec<_> = bodies
            .iter()
            .flat_map(|b| &b.cavities)
            .map(|c| bbox(c.faces.iter().flat_map(|f| &f.outer)))
            .collect();
        check_boxes(&got, wanted, tolerance, &format!("{name}: cavity boxes"));
    }
    if let Some(wanted) = &expected.hole_bboxes {
        let got: Vec<_> = bodies
            .iter()
            .flat_map(|b| b.all_faces())
            .flat_map(|f| &f.holes)
            .map(bbox)
            .collect();
        check_boxes(&got, wanted, tolerance, &format!("{name}: hole boxes"));
    }
    if let Some(wanted) = &expected.body_hidden {
        let got: Vec<_> = bodies.iter().map(|b| b.hidden).collect();
        assert_eq!(&got, wanted, "{name}: hidden per body");
    }
    if let Some(wanted) = &expected.body_tags {
        let got: Vec<_> = bodies.iter().map(|b| b.layer.clone()).collect();
        assert_eq!(&got, wanted, "{name}: tag per body");
    }
    if let Some(wanted) = &expected.parents {
        let got: Vec<_> = doc.instances.iter().map(|i| i.parent).collect();
        assert_eq!(&got, wanted, "{name}: parents");
    }
    if let Some(wanted) = &expected.transforms {
        assert_eq!(doc.instances.len(), wanted.len(), "{name}: transforms");
        for (index, (instance, wanted)) in doc.instances.iter().zip(wanted).enumerate() {
            for (column, wanted) in wanted.iter().enumerate() {
                // The origin is a length. The axes are not, and are exact but for rounding.
                let allowed = if column == 3 { tolerance } else { 1e-9 };
                let got = &instance.transform[column * 4..column * 4 + 3];
                assert!(
                    got.iter()
                        .zip(wanted)
                        .all(|(a, b)| (a - b).abs() <= allowed),
                    "{name}: instance {index}, column {column} is {got:?}, expected {wanted:?}"
                );
            }
        }
    }
    if let Some(wanted) = &expected.instance_hidden {
        let got: Vec<_> = doc.instances.iter().map(|i| i.hidden).collect();
        assert_eq!(&got, wanted, "{name}: hidden per instance");
    }
    if let Some(wanted) = &expected.instance_tags {
        let got: Vec<_> = doc.instances.iter().map(|i| i.layer.clone()).collect();
        assert_eq!(&got, wanted, "{name}: tag per instance");
    }
    if let Some(wanted) = &expected.instance_colors {
        let got: Vec<_> = doc.instances.iter().map(|i| i.color).collect();
        assert_eq!(&got, wanted, "{name}: color per instance");
    }
    if let Some(wanted) = &expected.face_colors {
        let got: Vec<_> = bodies
            .iter()
            .flat_map(|b| b.all_faces())
            .filter_map(|f| Some((f.color?, bbox(&f.outer))))
            .collect();
        assert_eq!(got.len(), wanted.len(), "{name}: painted faces {got:?}");
        for face in wanted {
            assert!(
                got.iter()
                    .any(|(rgba, at)| *rgba == face.rgba && near(at, &face.bbox, tolerance)),
                "{name}: no face painted {:?} at {:?} in {got:?}",
                face.rgba,
                face.bbox
            );
        }
    }
}

#[test]
fn every_fixture_matches_its_expected_file() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("skp")))
        .collect();
    files.sort();
    if files.is_empty() {
        eprintln!("no .skp fixtures yet; see tests/fixtures/README.md");
    }
    for skp in files {
        let expected_path = skp.with_extension("expected.json");
        let expected: Expected = serde_json::from_slice(
            &std::fs::read(&expected_path)
                .unwrap_or_else(|e| panic!("{}: {e}", expected_path.display())),
        )
        .unwrap_or_else(|e| panic!("{}: {e}", expected_path.display()));
        let bytes = std::fs::read(&skp).unwrap();
        let doc = dutchman_skp::read(&bytes, &dutchman_skp::Limits::default())
            .unwrap_or_else(|e| panic!("{}: {e}", skp.display()));
        let name = skp.display();
        assert_eq!(doc.parts.len(), expected.parts, "{name}: parts");
        assert_eq!(doc.instances.len(), expected.instances, "{name}: instances");
        let faces: usize = doc
            .parts
            .iter()
            .flat_map(|p| p.bodies.iter())
            .map(|b| b.all_faces().count())
            .sum();
        assert_eq!(faces, expected.faces, "{name}: face count");
        let closed: Vec<bool> = doc
            .parts
            .iter()
            .flat_map(|p| p.bodies.iter())
            .map(|b| b.closed)
            .collect();
        assert_eq!(closed, expected.closed, "{name}: closed/open per body");
        check_details(&doc, &expected, &name.to_string());
        let rigid = doc
            .with_rigid_placements(&dutchman_skp::Limits::default())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        if let Some(parts) = expected.rigid_parts {
            assert_eq!(rigid.parts.len(), parts, "{name}: rigid parts");
        }
        for (doc, what) in [(&doc, "as read"), (&rigid, "with rigid placements")] {
            let points = placed_points(doc);
            assert!(!points.is_empty(), "{name}: no placed faces");
            let got = bbox(&points);
            assert!(
                near(&got, &expected.bbox, expected.tolerance_mm),
                "{name}: bounding box {what} is {got:?}, expected {:?}",
                expected.bbox
            );
            let got = placed_volume(doc, &format!("{name} {what}"));
            if let Some(wanted) = expected.volume {
                assert!(
                    (got - wanted).abs() <= wanted * 1e-6,
                    "{name}: volume {what} is {got}, expected {wanted}"
                );
            }
        }
    }
}
