//! Bodies with walls inside, made at random from a seed: storeys on one another, with floors
//! between some of them, and upright walls from the middle to some corners. What each room holds is
//! known by the way it was made. Some have a wall that ends in a room, or a face that is there
//! twice.
//!
//! Every storey has the same outline, each at its own size. So where two of them meet, there is a
//! step around the smaller one. Lengths are in millimeters.

// Each test uses only a part of this.
#![allow(dead_code)]

use crate::random::{
    apply, area, rotation, star, Definition, Face, Look, Model, Point, Random, Ring, Shell, Wanted,
};

/// A space in a tower with walls all around it.
#[derive(Debug, Clone, Copy)]
pub struct Room {
    pub volume: f64,
    /// How many storeys it goes through, each of another size.
    pub storeys: usize,
}

/// What there is to find in one shell of the model.
#[derive(Debug, Clone)]
pub struct Tower {
    pub rooms: Vec<Room>,
    /// Faces between two rooms.
    pub shared: usize,
    /// Faces of walls that end in a room, each by itself.
    pub loose: usize,
    /// Faces that lie on another one.
    pub doubled: usize,
}

impl Tower {
    /// Whether the faces close without dividing anything.
    pub fn plain(&self) -> bool {
        self.rooms.len() == 1 && self.loose == 0 && self.doubled == 0
    }
}

/// A model with nothing but towers, and those of each part, by the place of their shell.
#[derive(Debug, Clone)]
pub struct Towers {
    pub model: Model,
    pub of: Vec<Vec<Tower>>,
}

/// Up to three parts with up to three towers each. Every part is placed, the first time in the
/// order they are in.
pub fn towers(seed: u64) -> Towers {
    let random = &mut Random::new(seed);
    let mut model = Model {
        materials: Vec::new(),
        folders: Vec::new(),
        tags: Vec::new(),
        parts: Vec::new(),
        root: Definition::default(),
    };
    let mut of = Vec::new();
    for index in 0..1 + random.below(3) {
        let (mut shells, mut towers) = (Vec::new(), Vec::new());
        for place in 0..1 + random.below(3) {
            let (shell, tower) = placed(random, 500.0 * place as f64);
            shells.push(shell);
            towers.push(tower);
        }
        let faces = shells.iter().enumerate();
        let mut order: Vec<_> = faces
            .flat_map(|(index, shell)| (0..shell.faces.len()).map(move |face| (index, face)))
            .collect();
        if random.once_in(2) {
            random.shuffle(&mut order);
        }
        model.parts.push(Definition {
            name: format!("Tower {index}"),
            shells,
            order,
            ..Definition::default()
        });
        of.push(towers);
    }
    let stretched = Wanted {
        trees: true,
        ..Wanted::default()
    };
    let count = model.parts.len();
    for index in 0..count + random.below(3) {
        let mut place = model.place(random, stretched);
        if index < count {
            place.part = index;
        }
        // One kind for all, as OpenSKP's writer for the later format puts groups last.
        place.group = false;
        model.root.places.push(place);
    }
    Towers { model, of }
}

/// A tower at its own size, turned, and moved this far along the first axis.
fn placed(random: &mut Random, along: f64) -> (Shell, Tower) {
    let (mut shell, mut tower) = Plan::random(random).build(random);
    let scale = random.between(0.5, 4.0);
    let turn = rotation(random);
    let to = [
        along,
        random.between(-50.0, 50.0),
        random.between(-50.0, 50.0),
    ];
    for corner in &mut shell.corners {
        let turned = apply(&turn, corner.map(|value| value * scale));
        *corner = std::array::from_fn(|axis| turned[axis] + to[axis]);
    }
    let grown = scale * scale * scale;
    shell.volume *= grown;
    for room in &mut tower.rooms {
        room.volume *= grown;
    }
    (shell, tower)
}

/// One storey: how large its outline is beside the ring, and how high it is.
struct Storey {
    size: f64,
    high: f64,
    /// There is a floor under it, with another storey below.
    floor: bool,
}

struct Plan {
    /// Around the origin, which is in sight of all of it.
    ring: Ring,
    storeys: Vec<Storey>,
    /// The corners that an upright wall leads to from the middle, in order. None or at least two,
    /// in every storey the same.
    walls: Vec<usize>,
}

impl Plan {
    fn random(random: &mut Random) -> Plan {
        let ring = star(random, [0.0; 2], (20.0, 30.0));
        let mut sizes = [1.0, 0.85, 0.7, 0.55, 0.4];
        random.shuffle(&mut sizes);
        let mut storeys: Vec<Storey> = Vec::new();
        for size in sizes.into_iter().take(1 + random.below(4)) {
            let below = storeys.last().map(|below| below.size);
            let floor = below.is_some() && random.once_in(2);
            // With a floor between them, two storeys can be of one size.
            let alike = below.filter(|_| floor && random.once_in(3));
            storeys.push(Storey {
                size: alike.unwrap_or(size),
                high: random.between(4.0, 10.0),
                floor,
            });
        }
        let mut walls = Vec::new();
        if random.once_in(2) {
            let mut corners: Vec<usize> = (0..ring.len()).collect();
            random.shuffle(&mut corners);
            let count = 2 + random.below(ring.len().min(4) - 1);
            walls = corners.split_off(ring.len() - count);
            walls.sort_unstable();
        }
        Plan {
            ring,
            storeys,
            walls,
        }
    }

    /// How many pieces the walls cut each floor into.
    fn sectors(&self) -> usize {
        self.walls.len().max(1)
    }

    /// The corners of the ring along one sector, those at its walls included.
    fn arc(&self, sector: usize) -> Vec<usize> {
        let count = self.ring.len();
        if self.walls.is_empty() {
            return (0..count).collect();
        }
        let from = self.walls[sector];
        let to = self.walls[(sector + 1) % self.walls.len()];
        let steps = (to + count - from) % count;
        (0..=steps).map(|step| (from + step) % count).collect()
    }

    /// The area of one sector at size 1.
    fn sector_area(&self, sector: usize) -> f64 {
        let mut around: Ring = self.arc(sector).iter().map(|&i| self.ring[i]).collect();
        if !self.walls.is_empty() {
            around.push([0.0; 2]);
        }
        area(&around)
    }

    /// The rooms, each a sector of the storeys from one floor to the next.
    fn rooms(&self) -> Vec<Room> {
        let mut out = Vec::new();
        for sector in 0..self.sectors() {
            let area = self.sector_area(sector);
            for storeys in self.storeys.chunk_by(|_, above| !above.floor) {
                let volumes = storeys.iter().map(|s| area * s.size * s.size * s.high);
                out.push(Room {
                    volume: volumes.sum(),
                    storeys: storeys.len(),
                });
            }
        }
        out
    }

    fn build(&self, random: &mut Random) -> (Shell, Tower) {
        let count = self.ring.len();
        let mut corners: Vec<Point> = Vec::new();
        // The first corner of the outline of each storey, at its bottom and at its top. Two storeys
        // of one size share theirs.
        let (mut bottoms, mut tops): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
        // The middle at each height.
        let mut middles = vec![0];
        corners.push([0.0; 3]);
        let mut height = 0.0;
        let outline = |corners: &mut Vec<Point>, size: f64, height: f64| {
            let first = corners.len();
            let ring = self.ring.iter();
            corners.extend(ring.map(|&[x, y]| [x * size, y * size, height]));
            first
        };
        for (index, storey) in self.storeys.iter().enumerate() {
            let same = index > 0 && self.storeys[index - 1].size == storey.size;
            bottoms.push(if same {
                tops[index - 1]
            } else {
                outline(&mut corners, storey.size, height)
            });
            height += storey.high;
            tops.push(outline(&mut corners, storey.size, height));
            middles.push(corners.len());
            corners.push([0.0, 0.0, height]);
        }

        // Loops that look out, or up, or along the ring.
        let mut faces: Vec<Vec<Vec<usize>>> = Vec::new();
        let mut shared = 0;
        // A sector of the outline that starts at `first`.
        let sector = |index: usize, first: usize, middle: usize| {
            let mut around: Vec<usize> = self.arc(index).iter().map(|&i| first + i).collect();
            if !self.walls.is_empty() {
                around.push(middle);
            }
            around
        };
        let last = self.storeys.len() - 1;
        for index in 0..self.sectors() {
            faces.push(vec![back(sector(index, bottoms[0], middles[0]))]);
            faces.push(vec![sector(index, tops[last], middles[last + 1])]);
        }
        for (index, storey) in self.storeys.iter().enumerate() {
            let (low, high) = (bottoms[index], tops[index]);
            for i in 0..count {
                let next = (i + 1) % count;
                faces.push(vec![vec![low + i, low + next, high + next, high + i]]);
            }
            let below = index.checked_sub(1);
            let below = below.map(|at| (self.storeys[at].size, tops[at]));
            let above = self.storeys.get(index + 1);
            let above = above.map(|above| (above.size, bottoms[index + 1]));
            // Where a smaller storey ends, a wall has a corner on its way out.
            let step = |beside: Option<(f64, usize)>, i: usize| {
                let smaller = beside.filter(|&(size, _)| size < storey.size);
                smaller.map(|(_, first)| first + i)
            };
            for &i in &self.walls {
                let mut wall = vec![middles[index]];
                wall.extend(step(below, i));
                wall.extend([low + i, high + i]);
                wall.extend(step(above, i));
                wall.push(middles[index + 1]);
                faces.push(vec![wall]);
                shared += 1;
            }
            let Some((size, top)) = below else {
                continue;
            };
            let small = if size < storey.size { top } else { low };
            for at in 0..self.sectors() {
                if storey.floor {
                    faces.push(vec![sector(at, small, middles[index])]);
                    shared += 1;
                }
                if size == storey.size {
                    continue;
                }
                let large = if size < storey.size { low } else { top };
                let outer: Vec<usize> = self.arc(at).iter().map(|&i| large + i).collect();
                let inner: Vec<usize> = self.arc(at).iter().map(|&i| small + i).collect();
                let step = if self.walls.is_empty() {
                    vec![outer, back(inner)]
                } else {
                    vec![[outer, back(inner)].concat()]
                };
                // It looks up around a smaller storey, and down under a larger one.
                faces.push(if size > storey.size {
                    step
                } else {
                    step.into_iter().map(back).collect()
                });
            }
        }

        let mut doubled = 0;
        if random.once_in(4) {
            let again = faces[random.below(faces.len())].clone();
            faces.push(again);
            doubled = 1;
        }
        let mut loose = 0;
        let free: Vec<usize> = (0..count).filter(|i| !self.walls.contains(i)).collect();
        if !free.is_empty() && random.once_in(3) {
            // From an upright edge toward the middle, and clear of all other faces.
            let (index, i) = (random.below(last + 1), random.pick(&free));
            let (low, high) = (bottoms[index] + i, tops[index] + i);
            let ([x, y, from], [_, _, to]) = (corners[low], corners[high]);
            let inward = random.between(0.3, 0.7);
            faces.push(vec![vec![low, high, corners.len()]]);
            corners.push([x * inward, y * inward, (from + to) / 2.0]);
            loose = 1;
        }

        let rooms = self.rooms();
        let tower = Tower {
            rooms,
            shared,
            loose,
            doubled,
        };
        let faces = faces.into_iter().enumerate().map(|(plane, loops)| Face {
            loops,
            // Not used here, as some of these faces lie in one plane.
            plane,
            look: Look::default(),
            flipped: random.once_in(3),
        });
        let shell = Shell {
            corners,
            faces: faces.collect(),
            closed: tower.plain(),
            volume: tower.rooms.iter().map(|room| room.volume).sum(),
            holder: None,
            pushed: false,
        };
        (shell, tower)
    }
}

/// A loop the other way around.
fn back(mut around: Vec<usize>) -> Vec<usize> {
    around.reverse();
    around
}
