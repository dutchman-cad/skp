//! Runs every `.skp` in `tests/fixtures/` and checks it against the `.expected.json` beside it:
//! parts, instances, faces, bounding box, and closed or open per body. See tests/fixtures/README.md.

use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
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
        let points = placed_points(&doc);
        assert!(!points.is_empty(), "{name}: no placed faces");
        for axis in 0..3 {
            let lo = points.iter().map(|p| p[axis]).fold(f64::INFINITY, f64::min);
            let hi = points
                .iter()
                .map(|p| p[axis])
                .fold(f64::NEG_INFINITY, f64::max);
            assert!(
                (lo - expected.bbox[0][axis]).abs() <= expected.tolerance_mm
                    && (hi - expected.bbox[1][axis]).abs() <= expected.tolerance_mm,
                "{name}: bounding box axis {axis} is {lo}..{hi}, expected {}..{}",
                expected.bbox[0][axis],
                expected.bbox[1][axis]
            );
        }
    }
}
