//! Solids made at random from a seed, each written in pieces: a group or a component for a few of
//! its faces, as some programs do. The pieces are turned, moved, scaled, mirrored, and turned over,
//! and only where they are placed do they fit together again. Lengths are in millimeters.

// Each test uses only a part of this.
#![allow(dead_code)]

use crate::random::{
    apply, rotation, shells, Definition, Face, Linear, Model, Place, Point, Random, Shell, Wanted,
};

/// A solid to find once its pieces are joined.
#[derive(Debug, Clone)]
pub struct Whole {
    /// Without the scale of the placement that holds the pieces.
    pub volume: f64,
    /// It is a ring pulled straight up.
    pub pushed: bool,
    /// What the joined part is called: as the placement around the pieces, or else as its part.
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct Pieces {
    pub model: Model,
    /// In the order of the document.
    pub wholes: Vec<Whole>,
    /// How many pieces there are of all of them.
    pub count: usize,
}

/// Up to nine solids. Each is in a placement of its own, or all of them are loose in the model.
pub fn pieces(seed: u64) -> Pieces {
    let random = &mut Random::new(seed);
    let shapes = Wanted {
        cuts: true,
        ..Wanted::default()
    };
    let stretched = Wanted {
        trees: true,
        ..Wanted::default()
    };
    let solids = loop {
        let mut solids = shells(random, shapes);
        // Without its hollow, the outside of a hollow solid is one like the others.
        solids.retain(|shell| shell.closed && shell.holder.is_none());
        if !solids.is_empty() {
            break solids;
        }
    };
    let mut out = Pieces {
        model: Model {
            materials: Vec::new(),
            folders: Vec::new(),
            tags: Vec::new(),
            parts: Vec::new(),
            root: Definition::default(),
        },
        wholes: Vec::new(),
        count: 0,
    };
    // One kind for all, as OpenSKP's writer for the later format puts groups last.
    let group = random.once_in(2);
    let loose = random.once_in(3);
    for (index, solid) in solids.iter().enumerate() {
        let mut places = Vec::new();
        for faces in divided(random, &solid.faces) {
            let part = out.model.parts.len();
            let (shell, place) = piece(random, solid, faces, (part, group));
            out.model.parts.push(Definition {
                name: format!("Piece {part}"),
                order: (0..shell.faces.len()).map(|face| (0, face)).collect(),
                shells: vec![shell],
                ..Definition::default()
            });
            places.push(place);
        }
        out.count += places.len();
        let mut name = String::new();
        if loose {
            out.model.root.places.extend(places);
        } else {
            name = format!("Whole {index}");
            let part = out.model.parts.len();
            out.model.parts.push(Definition {
                name: name.clone(),
                places,
                ..Definition::default()
            });
            let mut around = out.model.place(random, stretched);
            (around.part, around.group) = (part, group);
            name = around.name.clone().unwrap_or(name);
            out.model.root.places.push(around);
        }
        out.wholes.push(Whole {
            volume: solid.volume,
            pushed: solid.pushed,
            name,
        });
    }
    out
}

/// The faces in two or more groups, none of them empty.
fn divided(random: &mut Random, faces: &[Face]) -> Vec<Vec<Face>> {
    let most = 2 + random.below(faces.len() - 1);
    let mut groups = vec![Vec::new(); most];
    for (index, face) in faces.iter().enumerate() {
        // The first two are apart, so that no group has all of them.
        let group = if index < 2 { index } else { random.below(most) };
        groups[group].push(face.clone());
    }
    groups.retain(|group| !group.is_empty());
    groups
}

/// Some faces of a solid as a shell of their own, and where to place it to have them back.
fn piece(
    random: &mut Random,
    solid: &Shell,
    mut faces: Vec<Face>,
    (part, group): (usize, bool),
) -> (Shell, Place) {
    let size = random.between(0.5, 2.0);
    let mirrored = random.once_in(4);
    let linear: Linear = rotation(random).map(|[a, b, c]| {
        let [a, b, c] = [a, b, c].map(|value| value * size);
        [a, b, if mirrored { -c } else { c }]
    });
    let to: Point = std::array::from_fn(|_| random.between(-1000.0, 1000.0));
    // The columns are as long as `size` and square to each other, so this undoes it.
    let undo: Linear = std::array::from_fn(|row| {
        std::array::from_fn(|column| linear[column][row] / (size * size))
    });
    let corners = solid.corners.iter().map(|&corner| {
        let moved = std::array::from_fn(|axis| corner[axis] - to[axis]);
        apply(&undo, moved)
    });
    if random.once_in(3) {
        faces.iter_mut().for_each(|face| face.flipped ^= true);
    }
    let shell = Shell {
        corners: corners.collect(),
        faces,
        closed: false,
        volume: 0.0,
        holder: None,
        pushed: false,
    };
    let place = Place {
        part,
        linear,
        to,
        name: None,
        group,
        tag: None,
        paint: None,
        hidden: false,
    };
    (shell, place)
}
