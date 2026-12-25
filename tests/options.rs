//! Checks the code of `examples/options.rs`, which `docs/options.md` explains, on shapes with sizes
//! that can be worked out by hand.

use dutchman_skp::{
    read_with, AttributeSet, Body, Cone, Cylinder, Document, Face, Instance, Limits, Options,
    Outline, OutlineArc, Point, Scene, Slab, Slabs, Turned, Value, Wire, WireArc,
};
use std::f64::consts::{PI, TAU};

#[path = "common/bar.rs"]
mod bar;
#[path = "../examples/options.rs"]
#[allow(dead_code)] // Its `main` is for the example.
mod options;

const UP: Point = [0.0, 0.0, 1.0];
const X: Point = [1.0, 0.0, 0.0];

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// Points on a circle about the z axis, from an angle on, each `step` further.
fn around(radius: f64, z: f64, from: f64, step: f64, count: usize) -> Vec<Point> {
    let point = |i: usize| {
        let (sin, cos) = (from + step * i as f64).sin_cos();
        [radius * cos, radius * sin, z]
    };
    (0..count).map(point).collect()
}

fn face(outer: &[Point]) -> Face {
    Face {
        outer: outer.to_vec(),
        ..Face::default()
    }
}

/// The sides between two rims that go all the way around, looking away from the axis.
fn sides(low: &[Point], high: &[Point]) -> Vec<Face> {
    let count = low.len();
    let side = |i: usize| {
        let next = (i + 1) % count;
        face(&[low[i], low[next], high[next], high[i]])
    };
    (0..count).map(side).collect()
}

fn reversed(points: &[Point]) -> Vec<Point> {
    points.iter().rev().copied().collect()
}

/// A full cylinder about the z axis, whose faces start at `first`.
fn cylinder(low: &[Point], high: &[Point], radius: f64, first: usize) -> Cylinder {
    Cylinder {
        radius,
        axis: UP,
        centers: [[0.0, 0.0, low[0][2]], [0.0, 0.0, high[0][2]]],
        start: X,
        sweep: TAU,
        outward: true,
        faces: (first..first + low.len()).collect(),
        rims: [low.to_vec(), high.to_vec()],
        shared: [false; 2],
    }
}

/// A rod with 12 sides, of radius 3 and height 5, and a cone on it that ends at height 7 with the
/// radius 1. They share a rim.
fn tapered_rod() -> Body {
    let step = TAU / 12.0;
    let rims = [(3.0, 0.0), (3.0, 5.0), (1.0, 7.0)];
    let [low, middle, high] = rims.map(|(radius, z)| around(radius, z, 0.0, step, 12));
    let mut faces = sides(&low, &middle);
    faces.extend(sides(&middle, &high));
    faces.extend([face(&reversed(&low)), face(&high)]);
    let rod = Cylinder {
        shared: [false, true],
        ..cylinder(&low, &middle, 3.0, 0)
    };
    let cone = Cone {
        radii: [3.0, 1.0],
        axis: UP,
        centers: [[0.0, 0.0, 5.0], [0.0, 0.0, 7.0]],
        start: X,
        sweep: TAU,
        outward: true,
        faces: (12..24).collect(),
        rims: [middle, high],
        shared: [true, false],
    };
    Body {
        faces,
        cylinders: vec![rod],
        cones: vec![cone],
        closed: true,
        ..Body::default()
    }
}

#[test]
fn round_surfaces_on_both_sides_of_a_rim_are_used_together() {
    let body = tapered_rod();
    let rounds = options::rounds(&body);
    assert_eq!((rounds.cylinders.len(), rounds.cones.len()), (1, 1));
    let flat = options::flat_faces(&body, &rounds).unwrap();
    // Only the two ends are left, and both are whole circles now.
    assert_eq!(flat.len(), 2);
    for (paths, (radius, side)) in flat.iter().zip([(3.0, -1.0), (1.0, 1.0)]) {
        let [path] = paths.as_slice() else {
            panic!("{} paths", paths.len());
        };
        assert_eq!(path.pieces.len(), 12);
        assert!(path.pieces.iter().all(|piece| piece.arc.is_some()));
        assert!(close(options::path_length(path), TAU * radius));
        let area = options::path_area(path, UP);
        assert!(close(area, side * PI * radius * radius), "{area}");
    }
}

#[test]
fn a_surface_beside_a_faceted_one_stays_faceted_too() {
    let mut body = tapered_rod();
    body.cones.clear();
    let rounds = options::rounds(&body);
    assert!(rounds.cylinders.is_empty());
    let flat = options::flat_faces(&body, &rounds).unwrap();
    assert_eq!(flat.len(), body.faces.len());
    let mut pieces = flat.iter().flatten().flat_map(|path| &path.pieces);
    assert!(pieces.all(|piece| piece.arc.is_none()));

    // And so does the next one along: here the cone shares its other rim with one that is missing.
    let mut body = tapered_rod();
    body.cones[0].shared = [true, true];
    let rounds = options::rounds(&body);
    assert!(rounds.cylinders.is_empty() && rounds.cones.is_empty());
}

#[test]
fn a_cone_and_a_cylinder_that_go_with_a_ring_leave_flat_ends_too() {
    let mut body = tapered_rod();
    let mut cone = body.cones.remove(0);
    let mut rod = body.cylinders.remove(0);
    (cone.shared, rod.shared) = ([false; 2], [false; 2]);
    // Only what is beside it matters here, so the part of a ring has no rims of its own.
    body.turned = vec![Turned {
        center: [0.0; 3],
        axis: UP,
        ring_radius: 5.0,
        profile_radius: 1.0,
        start: X,
        sweep: TAU,
        profile_start: 0.0,
        profile_sweep: 1.0,
        outward: true,
        profile_from_file: true,
        faces: Vec::new(),
        rims: Vec::new(),
        set: 0,
        beside: vec![rod],
        beside_cones: vec![cone],
    }];
    let flat = options::flat_faces(&body, &options::rounds(&body)).unwrap();
    assert_eq!(flat.len(), 2);
    let mut pieces = flat.iter().flatten().flat_map(|path| &path.pieces);
    assert!(pieces.all(|piece| piece.arc.is_some()));
}

#[test]
fn a_hole_in_a_flat_face_gets_its_arcs_and_the_outline_does_not() {
    let step = TAU / 24.0;
    let [low, high] = [0.0, 4.0].map(|z| around(2.0, z, 0.0, step, 24));
    let mut top = face(&[
        [-5.0, -5.0, 4.0],
        [5.0, -5.0, 4.0],
        [5.0, 5.0, 4.0],
        [-5.0, 5.0, 4.0],
    ]);
    top.holes = vec![reversed(&high)];
    let mut hole = cylinder(&low, &high, 2.0, 1);
    hole.outward = false;
    let mut faces = vec![top];
    faces.extend(sides(&high, &low));
    let body = Body {
        faces,
        cylinders: vec![hole],
        ..Body::default()
    };
    let flat = options::flat_faces(&body, &options::rounds(&body)).unwrap();
    let [paths] = flat.as_slice() else {
        panic!("{} faces", flat.len());
    };
    assert!(paths[0].pieces.iter().all(|piece| piece.arc.is_none()));
    let area: f64 = paths.iter().map(|path| options::path_area(path, UP)).sum();
    assert!(close(area, 100.0 - 4.0 * PI), "{area}");
}

#[test]
fn the_straight_side_of_half_a_cylinder_stays_straight() {
    let step = PI / 12.0;
    let [low, high] = [0.0, 4.0].map(|z| around(2.0, z, 0.0, step, 13));
    let mut faces: Vec<Face> = (0..12)
        .map(|i| face(&[low[i], low[i + 1], high[i + 1], high[i]]))
        .collect();
    faces.push(face(&high));
    let half = Cylinder {
        sweep: PI,
        faces: (0..12).collect(),
        ..cylinder(&low, &high, 2.0, 0)
    };
    let body = Body {
        faces,
        cylinders: vec![half],
        ..Body::default()
    };
    let flat = options::flat_faces(&body, &options::rounds(&body)).unwrap();
    let path = &flat[0][0];
    let straight = path.pieces.iter().filter(|piece| piece.arc.is_none());
    assert_eq!(straight.count(), 1);
    assert!(close(options::path_area(path, UP), TAU));
}

/// An eighth of a ball of radius 6, with rims at four heights and the pole, and its flat sides.
#[test]
fn the_flat_sides_of_part_of_a_ball_get_arcs_both_ways() {
    let step = PI / 2.0 / 4.0;
    let rims: Vec<Vec<Point>> = (0..5)
        .map(|i| {
            let (sin, cos) = (step * i as f64).sin_cos();
            let count = if i == 4 { 1 } else { 5 };
            around(6.0 * cos, 6.0 * sin, 0.0, step, count)
        })
        .collect();
    let ball = Turned {
        center: [0.0; 3],
        axis: UP,
        ring_radius: 0.0,
        profile_radius: 6.0,
        start: X,
        sweep: PI / 2.0,
        profile_start: 0.0,
        profile_sweep: PI / 2.0,
        outward: true,
        profile_from_file: true,
        faces: Vec::new(),
        rims: rims.clone(),
        set: 0,
        beside: Vec::new(),
        beside_cones: Vec::new(),
    };
    let center = [0.0; 3];
    let mut bottom = reversed(&rims[0]);
    bottom.push(center);
    let mut front: Vec<Point> = rims.iter().map(|rim| rim[0]).collect();
    front.push(center);
    let mut back: Vec<Point> = rims.iter().rev().map(|rim| rim[rim.len() - 1]).collect();
    back.push(center);
    let body = Body {
        faces: [bottom, front, back]
            .iter()
            .map(|ring| face(ring))
            .collect(),
        turned: vec![ball],
        ..Body::default()
    };
    let flat = options::flat_faces(&body, &options::rounds(&body)).unwrap();
    // Which way each side looks: down, and toward the two half planes that bound the part.
    let out = [[0.0, 0.0, -1.0], [0.0, -1.0, 0.0], [-1.0, 0.0, 0.0]];
    for (paths, out) in flat.iter().zip(out) {
        let round = paths[0].pieces.iter().filter(|piece| piece.arc.is_some());
        assert_eq!(round.count(), 4);
        let area = options::path_area(&paths[0], out);
        assert!(close(area, 9.0 * PI), "{area}");
    }
}

#[test]
fn a_file_with_a_bent_bar_leaves_its_two_round_ends() {
    let limits = Limits::default();
    let ask = Options {
        cylinders: true,
        ..Options::default()
    };
    let doc = read_with(&bar::bent_bar(), &limits, &ask).unwrap();
    let mut bodies = doc.parts.iter().flat_map(|part| &part.bodies);
    let body = bodies.find(|body| !body.turned.is_empty()).unwrap();
    let flat = options::flat_faces(body, &options::rounds(body)).unwrap();
    let radius = bar::BAR[1] * 25.4;
    assert_eq!(flat.len(), 2);
    for path in flat.iter().flatten() {
        assert!(path.pieces.iter().all(|piece| piece.arc.is_some()));
        assert!((options::path_length(path) - TAU * radius).abs() < 1e-4);
    }
}

/// A level of a slot: two straight sides of 10 and two half circles of radius 2, with a round hole
/// of radius 1. The ring starts in the middle of an arc.
fn slot() -> Slabs {
    let step = PI / 12.0;
    let shifted = |points: Vec<Point>, x: f64| -> Vec<Point> {
        points.iter().map(|p| [p[0] + x, p[1], p[2]]).collect()
    };
    let mut outer = shifted(around(2.0, 1.0, -PI / 2.0, step, 13), 10.0);
    outer.extend(around(2.0, 1.0, PI / 2.0, step, 13));
    outer.rotate_left(5);
    let arc = |ring, first, count, x, radius, sweep| OutlineArc {
        ring,
        first,
        count,
        center: [x, 0.0, 1.0],
        radius,
        sweep,
    };
    Slabs {
        axis: UP,
        levels: vec![Slab {
            from: 1.0,
            to: 4.0,
            outlines: vec![Outline {
                outer,
                holes: vec![reversed(&around(1.0, 1.0, 0.0, 2.0 * step, 12))],
                arcs: vec![
                    arc(0, 21, 13, 10.0, 2.0, PI),
                    arc(0, 8, 13, 0.0, 2.0, PI),
                    arc(1, 0, 12, 0.0, 1.0, -TAU),
                ],
            }],
        }],
    }
}

#[test]
fn an_outline_has_one_piece_for_each_arc() {
    let slabs = slot();
    let paths = options::outline_paths(&slabs.levels[0].outlines[0], UP).unwrap();
    let [outer, hole] = paths.as_slice() else {
        panic!("{} paths", paths.len());
    };
    let round = |path: &options::Path| {
        let pieces = path.pieces.iter();
        pieces.map(|p| p.arc.is_some()).collect::<Vec<_>>()
    };
    assert_eq!(round(outer), [true, false, true, false]);
    assert_eq!(round(hole), [true]);
    for path in &paths {
        assert_eq!(path.pieces.last().unwrap().to, path.start);
    }
    assert!(close(options::path_length(outer), 20.0 + 4.0 * PI));
    let volume = options::slabs_volume(&slabs).unwrap();
    assert!(close(volume, 3.0 * (40.0 + 3.0 * PI)), "{volume}");
}

#[test]
fn an_outline_without_arcs_is_all_straight() {
    let square = [[0.0; 3], [4.0, 0.0, 0.0], [4.0, 4.0, 0.0], [0.0, 4.0, 0.0]];
    let outline = Outline {
        outer: square.to_vec(),
        holes: Vec::new(),
        arcs: Vec::new(),
    };
    let paths = options::outline_paths(&outline, UP).unwrap();
    assert_eq!((paths.len(), paths[0].pieces.len()), (1, 4));
    assert_eq!(options::path_length(&paths[0]), 16.0);
    assert_eq!(options::path_area(&paths[0], UP), 16.0);
    assert_eq!(options::path_area(&paths[0], [0.0, 0.0, -1.0]), -16.0);
}

#[test]
fn a_drawn_line_follows_its_arcs() {
    // A straight side of 5 into a quarter turn of radius 3.
    let mut points = vec![[3.0, -5.0, 0.0]];
    points.extend(around(3.0, 0.0, 0.0, PI / 12.0, 7));
    let quarter = WireArc {
        center: [0.0; 3],
        radius: 3.0,
        axis: UP,
        start: X,
        sweep: PI / 2.0,
        segments: 1..7,
    };
    let mut wire = Wire {
        points,
        arcs: vec![quarter],
        ..Wire::default()
    };
    let path = options::wire_path(&wire).unwrap();
    assert_eq!(path.start, wire.points[0]);
    assert_eq!(path.pieces.len(), 2);
    assert_eq!(path.pieces[1].to, wire.points[7]);
    assert!(close(options::path_length(&path), 5.0 + 1.5 * PI));

    // Closed, it starts with the arc, and one more side leads back.
    wire.closed = true;
    let path = options::wire_path(&wire).unwrap();
    assert_eq!((path.start, path.pieces.len()), (wire.points[1], 3));
    // From the end of the turn, at 0 and 3, back to 3 and -5.
    let back = 73.0_f64.sqrt();
    assert!(close(options::path_length(&path), 5.0 + 1.5 * PI + back));

    let circle = Wire {
        points: around(3.0, 0.0, 0.0, TAU / 24.0, 24),
        closed: true,
        arcs: vec![WireArc {
            center: [0.0; 3],
            radius: 3.0,
            axis: UP,
            start: X,
            sweep: TAU,
            segments: 0..24,
        }],
        ..Wire::default()
    };
    let path = options::wire_path(&circle).unwrap();
    assert_eq!((path.pieces.len(), path.pieces[0].to), (1, path.start));
    assert!(close(options::path_length(&path), 3.0 * TAU));
}

#[test]
fn a_scene_hides_by_tag_by_itself_and_by_what_is_around() {
    let instance = |parent, layer: Option<&str>| Instance {
        part: 0,
        parent,
        name: None,
        transform: [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ],
        layer: layer.map(String::from),
        // What a scene that saves this says counts, and not how the file was left.
        hidden: true,
        color: None,
        material: None,
        attributes: Vec::new(),
    };
    let doc = Document {
        instances: vec![
            instance(None, Some("Walls")),
            instance(Some(0), Some("Doors")),
            instance(None, None),
            instance(None, Some("Doors")),
        ],
        ..Document::default()
    };
    let scene = |tags: &[&str], own: &[usize]| Scene {
        hidden_tags: Some(tags.iter().copied().map(String::from).collect()),
        hidden_instances: Some(own.to_vec()),
        ..Scene::default()
    };
    let none: &[&str] = &[];
    for (tags, own, hidden) in [
        (none, vec![], [false; 4]),
        (&["Walls"], vec![], [true, true, false, false]),
        (none, vec![1, 3], [false, true, false, true]),
        (&["Layer0"], vec![], [false, false, true, false]),
    ] {
        let out = options::out_of_sight(&doc, &scene(tags, &own));
        assert_eq!(out, Some(hidden.to_vec()));
    }
    let nothing = options::out_of_sight(&doc, &Scene::default());
    assert_eq!(nothing, None);
}

#[test]
fn an_attribute_is_found_by_its_set_and_name() {
    let set = |name: &str, value| AttributeSet {
        name: name.into(),
        values: vec![("Length".into(), value)],
    };
    let sets = [set("One", Value::Whole(1)), set("Two", Value::Length(25.4))];
    let find = |set, name| options::find(&sets, set, name);
    assert_eq!(find("Two", "Length"), Some(&Value::Length(25.4)));
    assert_eq!(find("Two", "Width"), None);
    assert_eq!(find("Three", "Length"), None);
}
