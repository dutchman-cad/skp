//! Checks the code of `examples/using.rs`, which `docs/using.md` explains, on shapes with sizes that
//! can be worked out by hand.

use dutchman_skp::{Body, Cavity, Document, Face, Instance, Point, Unit};

#[path = "../examples/using.rs"]
#[allow(dead_code)] // Its `main` is for the example.
mod using;

type Flat = [f64; 2];

/// A face at the height 0, with holes.
fn flat(outer: &[Flat], holes: &[&[Flat]]) -> Face {
    let ring = |points: &[Flat]| points.iter().map(|&[x, y]| [x, y, 0.0]).collect();
    Face {
        outer: ring(outer),
        holes: holes.iter().map(|hole| ring(hole)).collect(),
        ..Face::default()
    }
}

/// Twice the area of a triangle, along z.
fn double([a, b, c]: &[Point; 3]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Cuts a face, and checks that the triangles all run its way, add up to `area`, and use its
/// corners only. Returns how many there are.
fn cut(face: &Face, area: f64) -> usize {
    let triangles = using::triangulate(face).unwrap();
    let corners: Vec<Point> = std::iter::once(&face.outer)
        .chain(&face.holes)
        .flatten()
        .copied()
        .collect();
    assert!(triangles.iter().flatten().all(|p| corners.contains(p)));
    let signs = triangles.iter().map(|t| double(t) * area.signum());
    assert!(signs.clone().all(|double| double > 0.0));
    let sum = signs.sum::<f64>() / 2.0;
    assert!((sum - area.abs()).abs() < 1e-9, "{sum}");
    triangles.len()
}

const SQUARE: [Flat; 4] = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];

#[test]
fn faces_are_cut_on_their_own_corners() {
    assert_eq!(cut(&flat(&SQUARE, &[]), 100.0), 2);

    // The same from below.
    let mut below = SQUARE;
    below.reverse();
    assert_eq!(cut(&flat(&below, &[]), -100.0), 2);

    // An L, whose inner corner no triangle may cover.
    let l = [
        [0.0, 0.0],
        [10.0, 0.0],
        [10.0, 2.0],
        [2.0, 2.0],
        [2.0, 10.0],
        [0.0, 10.0],
    ];
    assert_eq!(cut(&flat(&l, &[]), 36.0), 4);

    // A corner in the middle of a side has to be used, so that the neighbor there still fits.
    let more = [
        [0.0, 0.0],
        [5.0, 0.0],
        [10.0, 0.0],
        [10.0, 10.0],
        [0.0, 10.0],
    ];
    assert_eq!(cut(&flat(&more, &[]), 100.0), 3);
}

#[test]
fn holes_stay_open() {
    let one: &[Flat] = &[[1.0, 1.0], [1.0, 3.0], [3.0, 3.0], [3.0, 1.0]];
    let two: &[Flat] = &[[6.0, 6.0], [6.0, 8.0], [8.0, 8.0], [8.0, 6.0]];
    // Each hole adds its corners, and two triangles for the way there and back.
    assert_eq!(cut(&flat(&SQUARE, &[one]), 96.0), 8);
    assert_eq!(cut(&flat(&SQUARE, &[one, two]), 92.0), 14);
    assert_eq!(cut(&flat(&SQUARE, &[two, one]), 92.0), 14);
}

#[test]
fn an_upright_face_keeps_its_direction() {
    let face = Face {
        outer: vec![
            [3.0, 0.0, 0.0],
            [3.0, 4.0, 0.0],
            [3.0, 4.0, 5.0],
            [3.0, 0.0, 5.0],
        ],
        ..Face::default()
    };
    let triangles = using::triangulate(&face).unwrap();
    // Seen along x, y runs to the right and z up.
    let areas = triangles.iter().map(|triangle| {
        let seen = triangle.map(|[_, y, z]| [y, z, 0.0]);
        double(&seen) / 2.0
    });
    assert_eq!(areas.collect::<Vec<_>>(), [10.0, 10.0]);
}

#[test]
fn a_face_without_area_or_that_crosses_itself_is_not_cut() {
    assert!(using::triangulate(&flat(&SQUARE[..2], &[])).is_none());
    let line = [[0.0, 0.0], [5.0, 0.0], [10.0, 0.0]];
    assert!(using::triangulate(&flat(&line, &[])).is_none());
    // Its two halves run opposite ways, and one is larger, so there is an area to start from.
    let crossed = [[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 5.0]];
    assert!(using::triangulate(&flat(&crossed, &[])).is_none());
}

fn instance(parent: Option<usize>, transform: [f64; 16]) -> Instance {
    Instance {
        part: 0,
        parent,
        name: None,
        transform,
        layer: None,
        hidden: false,
        color: None,
        material: None,
        attributes: Vec::new(),
    }
}

#[test]
fn placements_hand_down_their_place_paint_and_hidden_mark() {
    // A move by 10 along x, and in it twice the size and a move by 1 along y.
    let moved = [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 10., 0., 0., 1.,
    ];
    let larger = [
        2., 0., 0., 0., 0., 2., 0., 0., 0., 0., 2., 0., 0., 1., 0., 1.,
    ];
    // Mirrored along x.
    let mirrored = [
        -1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    let red = Some([255, 0, 0, 255]);
    let blue = Some([0, 0, 255, 255]);
    let mut outer = instance(None, moved);
    (outer.hidden, outer.color) = (true, red);
    let mut painted = instance(Some(0), mirrored);
    painted.color = blue;
    let doc = Document {
        instances: vec![
            outer,
            instance(Some(0), larger),
            painted,
            instance(None, mirrored),
        ],
        ..Document::default()
    };
    let places = using::places(&doc);
    let point = [1.0, 2.0, 3.0];
    let at: Vec<Point> = places
        .iter()
        .map(|place| using::apply(&place.matrix, point))
        .collect();
    let wanted = [
        [11.0, 2.0, 3.0],
        [12.0, 5.0, 6.0],
        [9.0, 2.0, 3.0],
        [-1.0, 2.0, 3.0],
    ];
    assert_eq!(at, wanted);
    let hidden: Vec<bool> = places.iter().map(|place| place.hidden).collect();
    assert_eq!(hidden, [true, true, true, false]);
    let colors: Vec<_> = places.iter().map(|place| place.color).collect();
    assert_eq!(colors, [red, red, blue, None]);
    let turned = places.iter().map(|place| using::mirrors(&place.matrix));
    assert_eq!(turned.collect::<Vec<_>>(), [false, false, true, true]);
}

/// A cube with its low corner at `low`, whose faces look outward.
fn cube(low: f64, size: f64) -> Vec<Face> {
    let sides: [[usize; 4]; 6] = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    // The bits of a number say at which end of x, y, and z its corner is.
    let corner = |i: usize| [0, 1, 2].map(|axis| low + size * ((i >> axis) & 1) as f64);
    let face = |side: [usize; 4]| Face {
        outer: side.map(corner).to_vec(),
        ..Face::default()
    };
    sides.map(face).to_vec()
}

/// A cube of 10 with a hollow of 2.
fn hollow_cube() -> Body {
    let mut hollow = cube(4.0, 2.0);
    hollow.iter_mut().for_each(|face| face.outer.reverse());
    Body {
        faces: cube(0.0, 10.0),
        cavities: vec![Cavity {
            faces: hollow,
            ..Cavity::default()
        }],
        closed: true,
        ..Body::default()
    }
}

#[test]
fn a_hollow_is_taken_off_the_volume() {
    let mut body = hollow_cube();
    assert!((using::body_volume(&body) - 992.0).abs() < 1e-9);
    body.cavities.clear();
    assert!((using::body_volume(&body) - 1000.0).abs() < 1e-9);
    assert_eq!(using::body_volume(&Body::default()), 0.0);
}

#[test]
fn only_shells_that_show_give_triangles() {
    let mut body = hollow_cube();
    let count = |body: &Body| {
        let (triangles, failed) = using::part_triangles(std::slice::from_ref(body));
        (triangles.len(), failed)
    };
    assert_eq!(count(&body), (24, 0));
    body.cavities[0].hidden = true;
    assert_eq!(count(&body), (12, 0));
    body.hidden = true;
    assert_eq!(count(&body), (0, 0));
}

#[test]
fn lengths_are_shown_in_the_unit_of_the_file() {
    assert_eq!(using::shown(50.8, Some(Unit::Inch)), (2.0, "in"));
    assert_eq!(using::shown(1500.0, Some(Unit::Meter)), (1.5, "m"));
    assert_eq!(using::shown(7.0, Some(Unit::Millimeter)), (7.0, "mm"));
    assert_eq!(using::shown(7.0, None), (7.0, "mm"));
}
