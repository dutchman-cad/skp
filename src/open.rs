//! Why a body is open.

use std::collections::BTreeSet;

use crate::Point;

/// What keeps the faces of a body from closing, as found in the file's own edges, before
/// neighboring faces in one plane are joined. Faces without a plane, and edges that are too
/// short, are looked for after that.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Open {
    /// The first reason that holds, in the order of [`OpenReason`].
    pub reason: OpenReason,
    /// Edges with three or more faces.
    pub many_faces: usize,
    /// Edges with one face: the rim of a hole, a gap, or a free surface.
    pub one_face: usize,
    /// Edges that a face walks more than once, with at most one other face on them.
    pub face_twice: usize,
    /// A place to look, in millimeters in the part's own coordinates: the middle of an edge that
    /// has [`Open::reason`], or a corner of the body when the reason is not about edges.
    pub at: Point,
}

/// The reasons, the most telling first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OpenReason {
    /// An edge has three or more faces, such as a wall inside a shell.
    ManyFaces,
    /// An edge has only one face.
    OneFace,
    /// A face walks an edge more than once, and at most one other face has it.
    FaceTwice,
    /// Every edge joins two faces, but the surface has only one side.
    OneSided,
    /// Every edge joins two faces, but the shell is flat, so it encloses nothing.
    NoVolume,
    /// A face is too thin to have a plane, and the shell does not close without it.
    ThinFace,
    /// The corners of a face don't lie in one plane, and it is too far from one to split, or how
    /// to split it is not certain.
    BentFace,
    /// An edge is too short for its ends to count as two corners, and the faces around it can't
    /// all drop one.
    ShortEdge,
}

impl Open {
    /// A reason about the body as a whole.
    pub(crate) fn whole(reason: OpenReason, at: Point) -> Open {
        Open {
            reason,
            many_faces: 0,
            one_face: 0,
            face_twice: 0,
            at,
        }
    }

    /// Counts an edge that doesn't join two faces. `walks` has the face of each walk along it, and
    /// `at` is its middle.
    pub(crate) fn edge(
        found: &mut Option<Open>,
        walks: impl ExactSizeIterator<Item = usize>,
        at: impl FnOnce() -> Point,
    ) {
        let times = walks.len();
        let faces = walks.collect::<BTreeSet<_>>().len();
        // Any reason about an edge comes before the one it starts with.
        let open = found.get_or_insert(Open::whole(OpenReason::NoVolume, [0.0; 3]));
        let (reason, count) = match (times, faces) {
            (1, _) => (OpenReason::OneFace, &mut open.one_face),
            (_, 1 | 2) => (OpenReason::FaceTwice, &mut open.face_twice),
            _ => (OpenReason::ManyFaces, &mut open.many_faces),
        };
        *count += 1;
        if reason < open.reason {
            open.reason = reason;
            open.at = at();
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::map::tests::{box_faces, corners, mapped, shape};
    use crate::{Document, Instance, Limits, Part};

    /// What is wrong with the only body of a shape, its corners given in inches.
    fn found(points: &[Point], faces: &[Vec<Vec<usize>>]) -> Option<Open> {
        let bodies = mapped(&shape(points, faces));
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0].closed, bodies[0].open.is_none());
        bodies[0].open
    }

    fn unit() -> Vec<Point> {
        corners([0.0; 3], [1.0; 3])
    }

    fn near(a: Point, b: Point) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    fn check(open: Option<Open>, reason: OpenReason, counts: [usize; 3], at: Point) {
        let open = open.unwrap();
        assert_eq!(open.reason, reason);
        assert_eq!([open.many_faces, open.one_face, open.face_twice], counts);
        assert!(near(open.at, at), "{:?} is not {at:?}", open.at);
    }

    #[test]
    fn a_closed_body_has_no_reason() {
        assert_eq!(found(&unit(), &box_faces(0)), None);
    }

    #[test]
    fn a_missing_face_leaves_edges_with_one_face() {
        let mut faces = box_faces(0);
        faces.pop();
        let open = found(&unit(), &faces);
        check(open, OpenReason::OneFace, [0, 4, 0], [25.4, 12.7, 0.0]);
    }

    #[test]
    fn a_wall_is_counted_with_each_reason_it_brings() {
        // Two edges of the wall are edges of the box, and two cross its sides.
        let mut faces = box_faces(0);
        faces.push(vec![vec![0, 1, 7, 6]]);
        let open = found(&unit(), &faces);
        check(open, OpenReason::ManyFaces, [2, 2, 0], [12.7, 0.0, 0.0]);
    }

    #[test]
    fn a_face_that_goes_out_and_back_walks_its_edges_twice() {
        let faces = [vec![vec![0, 1, 3, 1]]];
        let open = found(&unit(), &faces);
        check(open, OpenReason::FaceTwice, [0, 0, 2], [12.7, 0.0, 0.0]);
    }

    #[test]
    fn two_faces_are_not_called_three() {
        // The first face walks two edges out and back, and the second has one of them.
        let faces = [vec![vec![0, 1, 3, 1]], vec![vec![0, 1, 5]]];
        let open = found(&unit(), &faces);
        check(open, OpenReason::OneFace, [0, 2, 2], [25.4, 0.0, 12.7]);
    }

    #[test]
    fn a_place_between_far_corners_is_finite() {
        let far = f64::MAX / 30.0;
        let points = [[far, 0.0, 0.0], [far, 1.0, 0.0], [far, 0.0, 1.0]];
        let bodies = mapped(&shape(&points, &[vec![vec![0, 1, 2]]]));
        let open = bodies[0].open.unwrap();
        assert!(open.at.iter().all(|at| at.is_finite()));
    }

    #[test]
    fn a_one_sided_surface_is_named() {
        // Ten triangles over six corners that make a projective plane: every edge joins two.
        let points = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 0.3],
            [0.2, 0.9, 1.1],
        ];
        let faces = [
            [0, 1, 3],
            [0, 1, 5],
            [0, 2, 3],
            [0, 2, 4],
            [0, 4, 5],
            [1, 2, 4],
            [1, 2, 5],
            [1, 3, 4],
            [2, 3, 5],
            [3, 4, 5],
        ]
        .map(|face| vec![face.to_vec()]);
        let open = found(&points, &faces);
        check(open, OpenReason::OneSided, [0, 0, 0], [0.0; 3]);
    }

    #[test]
    fn a_flat_shell_has_no_volume() {
        let faces = [vec![vec![0, 1, 3, 2]], vec![vec![0, 2, 3, 1]]];
        let open = found(&unit(), &faces);
        check(open, OpenReason::NoVolume, [0, 0, 0], [0.0; 3]);
    }

    #[test]
    fn a_scaled_copy_moves_the_place_with_it() {
        let mut faces = box_faces(0);
        faces.pop();
        let transform = [
            2.0, 0.0, 0.0, 0.0, //
            0.0, 3.0, 0.0, 0.0, //
            0.0, 0.0, 4.0, 0.0, //
            10.0, 20.0, 30.0, 1.0,
        ];
        let doc = Document {
            parts: vec![Part {
                bodies: mapped(&shape(&unit(), &faces)),
                ..Part::default()
            }],
            instances: vec![Instance {
                part: 0,
                parent: None,
                name: None,
                transform,
                layer: None,
                hidden: false,
                color: None,
                material: None,
                attributes: Vec::new(),
            }],
            ..Document::default()
        };
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        let open = rigid.parts[rigid.instances[0].part].bodies[0].open;
        check(open, OpenReason::OneFace, [0, 4, 0], [50.8, 38.1, 0.0]);
    }
}
