//! A cavity keeps its tag in a document that the caller puts together or changes.

use dutchman_skp::{Body, Cavity, Document, Face, Instance, Limits, Part};

fn face(outer: [[f64; 3]; 3]) -> Face {
    Face {
        outer: outer.to_vec(),
        holes: Vec::new(),
        color: None,
    }
}

#[test]
fn a_cavity_keeps_its_own_tag_after_another_is_removed() {
    // A sliver that flattening along y leaves without a plane, and faces that it leaves be.
    let sliver = face([[0.0; 3], [100.0, 0.0, 0.0], [50.0, 1e-6, 0.0]]);
    let upright = face([[0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
    let cavity = |layer: &str, hidden| Cavity {
        faces: vec![upright.clone()],
        layer: Some(layer.into()),
        hidden,
    };
    let mut body = Body {
        faces: vec![sliver],
        cavities: vec![cavity("Tagged", false), cavity("Hidden", true)],
        closed: true,
        layer: Some("Outer".into()),
        ..Body::default()
    };
    body.cavities.remove(0);
    let flat = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1e-5, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    let document = Document {
        parts: vec![Part {
            name: String::new(),
            guid: None,
            bodies: vec![body],
            wires: Vec::new(),
        }],
        instances: vec![Instance {
            part: 0,
            parent: None,
            name: None,
            transform: flat,
            layer: None,
            hidden: false,
            color: None,
        }],
        ..Document::default()
    };
    let rigid = document.with_rigid_placements(&Limits::default()).unwrap();
    let bodies = &rigid.parts[rigid.instances[0].part].bodies;
    let looks: Vec<_> = bodies
        .iter()
        .map(|body| (body.closed, body.layer.as_deref(), body.hidden))
        .collect();
    assert_eq!(
        looks,
        [(false, Some("Outer"), false), (true, Some("Hidden"), true)]
    );
}
