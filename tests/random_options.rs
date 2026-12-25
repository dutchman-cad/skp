//! What each of the options gives for models made at random: outlines to push, rooms, and solids
//! joined from pieces. All of it is compared with what the models were made of, in both formats. A
//! failure names the seed of its model.
//!
//! A usual run takes a few seconds, from the same seed each time. To run longer, or to repeat a
//! failure: `cargo test --test random_options -- --ignored --nocapture`, with
//!
//! - `RANDOM_MODELS_SEED=2` for the first seed, such as one that failed.
//! - `RANDOM_MODELS_SECONDS=60` for the time it takes. With 0, only the first seed runs.

#[path = "common/budget.rs"]
mod budget;
#[path = "common/checks.rs"]
mod checks;
mod common;
#[path = "common/pieces.rs"]
mod pieces;
// Some of it is only for the others that use it.
#[allow(dead_code)]
#[path = "../examples/common/placed.rs"]
mod placed;
#[path = "common/random.rs"]
mod random;
#[path = "common/rooms.rs"]
mod rooms;
#[path = "common/turn.rs"]
mod turn;
#[path = "common/written.rs"]
mod written;

use checks::{ensure, growth, parts, same, same_volume, volume, Named};
use dutchman_skp::{
    read_with, Body, Cells, Document, Limits, OpenReason, Options, Part, Point, Sewn, Slabs,
};
use placed::Matrix;
use random::{Model, Wanted};
use rooms::Tower;
use std::time::Duration;

/// How long each test runs, and the fewest models it makes.
const TIME: Duration = Duration::from_secs(3);
const LEAST: u64 = 20;

type Check = fn(u64) -> Result<(), String>;

fn check_seed(seed: u64, check: Check) {
    let _named = Named(seed);
    if let Err(why) = check(seed) {
        panic!("seed {seed}: {why}");
    }
}

/// Checks models from one seed after another, for a few seconds.
fn each_seed(check: Check) {
    for seed in budget::seeds(0, TIME, LEAST) {
        check_seed(seed, check);
    }
}

/// The model as a file, from each writer. Its definitions hold either components or groups, not
/// both, as OpenSKP's writer for the later format would change their order.
fn files(model: &Model) -> [(&'static str, Vec<u8>); 3] {
    [
        ("old", written::old(model)),
        ("packed", written::packed(model)),
        ("OpenSKP", written::packed_by_openskp(model)),
    ]
}

fn document(bytes: &[u8], options: &Options) -> Result<Document, String> {
    read_with(bytes, &Limits::default(), options).map_err(|why| why.to_string())
}

fn rigid(document: &Document) -> Result<Document, String> {
    let rigid = document.with_rigid_placements(&Limits::default());
    rigid.map_err(|why| format!("no rigid placements: {why}"))
}

/// Every body as often as it is placed, with its part and its place in the model.
fn bodies(document: &Document) -> Vec<(&Part, &Body, Matrix)> {
    let mut out = Vec::new();
    for (part, matrix) in placed::placed(document) {
        let part = &document.parts[part];
        out.extend(part.bodies.iter().map(|body| (part, body, matrix)));
    }
    out
}

/// No face of a file we wrote is thin, bent, or crossed.
fn check_faces(document: &Document) -> Result<(), String> {
    let faults = [
        ("thin faces", document.thin_faces),
        ("bent faces", document.bent_faces),
        ("invalid faces", document.invalid_faces),
        ("unchecked faces", document.unchecked_faces),
        (
            "bodies not looked at for outlines",
            document.unchecked_slabs,
        ),
        ("edges left out", document.left_out.edges),
    ];
    for (what, count) in faults {
        same(what, count, 0)?;
    }
    Ok(())
}

/// With rigid placements there are the same closed bodies, each as large as before.
fn check_rigid(document: &Document) -> Result<Document, String> {
    let rigid = rigid(document)?;
    let (before, after) = (bodies(document), bodies(&rigid));
    same("bodies with rigid placements", after.len(), before.len())?;
    let pairs = before.iter().zip(&after).enumerate();
    for (index, ((_, body, matrix), (_, copy, moved))) in pairs {
        let name = format!("body {index} with rigid placements");
        same(&name, copy.closed, body.closed)?;
        if body.closed {
            let wanted = volume(body.all_faces()) * growth(matrix);
            same_volume(&name, volume(copy.all_faces()) * growth(moved), wanted)?;
        }
    }
    Ok(rigid)
}

// ── outlines to push ────────────────────────────────────────────────────

fn dot([a, b, c]: Point, [x, y, z]: Point) -> f64 {
    a * x + b * y + c * z
}

/// The area inside a ring, below zero when it runs clockwise about the axis.
fn area(ring: &[Point], axis: Point) -> f64 {
    let base = ring[0];
    let from_base = |p: Point| -> Point { std::array::from_fn(|i| p[i] - base[i]) };
    let pairs = ring.windows(2).map(|pair| {
        let ([a, b, c], [x, y, z]) = (from_base(pair[0]), from_base(pair[1]));
        dot([b * z - c * y, c * x - a * z, a * y - b * x], axis)
    });
    pairs.sum::<f64>() / 2.0
}

/// The levels lie on one another, their corners are at the bottom of each, their outlines run
/// counterclockwise and their holes clockwise, and together they fill the body.
fn check_slabs(slabs: &Slabs, volume: f64) -> Result<(), String> {
    let axis = slabs.axis;
    let along = dot(axis, axis);
    ensure((along - 1.0).abs() <= 1e-9, || {
        format!("the axis {axis:?} is no unit vector")
    })?;
    for pair in slabs.levels.windows(2) {
        let (end, start) = (pair[0].to, pair[1].from);
        ensure((end - start).abs() <= 1e-9, || {
            format!("a level ends at {end}, and the next starts at {start}")
        })?;
    }
    let mut filled = 0.0;
    for level in &slabs.levels {
        let height = level.to - level.from;
        ensure(height > 0.0, || format!("a level is {height} high"))?;
        for outline in &level.outlines {
            let rings = std::iter::once((&outline.outer, 1.0));
            for (ring, sign) in rings.chain(outline.holes.iter().map(|hole| (hole, -1.0))) {
                let area = area(ring, axis);
                ensure(area * sign > 0.0, || {
                    format!("a ring has area {area}, and runs the wrong way")
                })?;
                filled += area * height;
                let off = ring.iter().map(|&p| (dot(p, axis) - level.from).abs());
                let off = off.fold(0.0, f64::max);
                ensure(off <= 1e-5, || {
                    format!("a corner is {off} away from the bottom of its level")
                })?;
            }
        }
    }
    same_volume("all levels", filled, volume)
}

/// Whether a placement scales by the same amount in all directions.
fn is_even(m: &Matrix) -> bool {
    let columns = [0, 4, 8].map(|at| [m[at], m[at + 1], m[at + 2]]);
    let size = dot(columns[0], columns[0]);
    let pairs = [(0, 0), (1, 1), (2, 2), (0, 1), (0, 2), (1, 2)];
    pairs.iter().all(|&(a, b)| {
        let wanted = if a == b { size } else { 0.0 };
        (dot(columns[a], columns[b]) - wanted).abs() <= size * 1e-9
    })
}

/// A body placed at another size has its outlines at that size. Where the scale is uneven it may
/// have none, but no wrong ones.
fn check_rigid_slabs(document: &Document) -> Result<(), String> {
    let rigid = check_rigid(document)?;
    let pairs = bodies(document).into_iter().zip(bodies(&rigid));
    for (index, ((_, body, matrix), (_, copy, _))) in pairs.enumerate() {
        let name = |what: &str| format!("{what} of body {index} with rigid placements");
        if let Some(slabs) = &copy.slabs {
            ensure(body.slabs.is_some(), || name("new outlines"))?;
            let filled = check_slabs(slabs, volume(copy.all_faces()));
            filled.map_err(|why| format!("{}: {why}", name("outlines")))?;
        } else if is_even(&matrix) {
            same(&name("lost outlines"), body.slabs.is_some(), false)?;
        }
    }
    Ok(())
}

const ALL: Wanted = Wanted {
    trees: true,
    looks: true,
    cuts: true,
    lines: false,
};

/// Each ring pulled straight up is one level with its outline and its holes. What gets smaller on
/// its way up, is open, or is hollow has no levels.
fn check_pushed(seed: u64) -> Result<(), String> {
    let model = &Model::random(seed, ALL);
    let options = Options {
        slabs: true,
        ..Options::default()
    };
    for (format, bytes) in [
        ("old", written::old(model)),
        ("packed", written::packed(model)),
    ] {
        let check = || -> Result<(), String> {
            let document = document(&bytes, &options)?;
            for (part, definition) in document.parts.iter().zip(parts(model)) {
                let shells = definition.shells_in_order().into_iter();
                let shells = shells.map(|index| &definition.shells[index]);
                let shells = shells.filter(|shell| shell.holder.is_none());
                for (index, (body, shell)) in part.bodies.iter().zip(shells).enumerate() {
                    let name = |what: &str| format!("{what} of body {index} of part {}", part.name);
                    let found = body.slabs.is_some();
                    same(&name("outlines"), found, shell.pushed)?;
                    let Some(slabs) = &body.slabs else {
                        continue;
                    };
                    let filled = check_slabs(slabs, shell.volume);
                    filled.map_err(|why| format!("{}: {why}", name("outlines")))?;
                    same(&name("levels"), slabs.levels.len(), 1)?;
                    let outlines = &slabs.levels[0].outlines;
                    same(&name("pieces"), outlines.len(), 1)?;
                    same(&name("arcs"), outlines[0].arcs.len(), 0)?;
                }
            }
            check_rigid_slabs(&document)
        };
        check().map_err(|why| format!("{format} file: {why}"))?;
    }
    Ok(())
}

/// A model with nothing to divide, join, or make round reads the same with every option, but for
/// the outlines.
fn check_untouched(seed: u64) -> Result<(), String> {
    let model = &Model::random(seed, ALL);
    let options = Options {
        cylinders: true,
        wires: true,
        slabs: true,
        sew: true,
        cells: true,
        ..Options::default()
    };
    for (format, bytes) in [
        ("old", written::old(model)),
        ("packed", written::packed(model)),
    ] {
        let named = |why| format!("{format} file: {why}");
        let plain = document(&bytes, &Options::default()).map_err(named)?;
        let mut asked = document(&bytes, &options).map_err(named)?;
        for body in asked.parts.iter_mut().flat_map(|part| &mut part.bodies) {
            body.slabs = None;
        }
        // The two are long, so only the seed is named.
        ensure(asked == plain, || {
            named("the options changed more than they say".into())
        })?;
    }
    Ok(())
}

// ── rooms ───────────────────────────────────────────────────────────────

/// Without the option, a tower that is not just a closed shell is one open body.
fn check_undivided(document: &Document, wanted: &[Vec<&Tower>]) -> Result<(), String> {
    check_faces(document)?;
    same("cells not asked for", document.cells, Cells::default())?;
    for (part, towers) in document.parts.iter().zip(wanted) {
        let name = |what: &str| format!("{what} of part {}", part.name);
        same(&name("towers"), part.bodies.len(), towers.len())?;
        for (body, tower) in part.bodies.iter().zip(towers) {
            let reason = body.open.map(|open| open.reason);
            let wanted = (!tower.plain()).then_some(OpenReason::ManyFaces);
            same(&name("open tower"), reason, wanted)?;
        }
    }
    Ok(())
}

/// Each room is a closed body with its own volume, which is made of its storeys, and each wall that
/// ends in a room is an open one.
fn check_divided(document: &Document, wanted: &[Vec<&Tower>]) -> Result<(), String> {
    check_faces(document)?;
    let mut cells = Cells::default();
    for tower in wanted.iter().flatten() {
        cells.divided_bodies += usize::from(tower.shared > 0);
        cells.shared_faces += tower.shared;
        cells.loose_faces += tower.loose;
        cells.doubled_faces += tower.doubled;
    }
    same("cells", document.cells, cells)?;
    for (part, towers) in document.parts.iter().zip(wanted) {
        let name = |what: &str| format!("{what} of part {}", part.name);
        let count: usize = towers.iter().map(|t| t.rooms.len() + t.loose).sum();
        same(&name("bodies"), part.bodies.len(), count)?;
        let mut left = part.bodies.as_slice();
        for tower in towers {
            // What a body is divided into stays together.
            let (own, others) = left.split_at(tower.rooms.len() + tower.loose);
            left = others;
            let (closed, open): (Vec<&Body>, Vec<&Body>) = own.iter().partition(|b| b.closed);
            same(&name("walls that end"), open.len(), tower.loose)?;
            let mut found: Vec<_> = closed
                .into_iter()
                .map(|body| (volume(&body.faces), body))
                .collect();
            found.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut rooms = tower.rooms.clone();
            rooms.sort_by(|a, b| a.volume.total_cmp(&b.volume));
            for (&(volume, body), room) in found.iter().zip(&rooms) {
                same_volume(&name("a room"), volume, room.volume)?;
                same(&name("cavities"), body.cavities.len(), 0)?;
                let slabs = body.slabs.as_ref();
                let slabs = slabs.ok_or_else(|| name("no outlines for a room"))?;
                check_slabs(slabs, room.volume)?;
                let (levels, storeys) = (slabs.levels.len(), room.storeys);
                ensure(levels <= storeys, || {
                    format!("{levels} levels {}, which has {storeys}", name("in a room"))
                })?;
            }
        }
    }
    check_rigid_slabs(document)
}

fn check_rooms(seed: u64) -> Result<(), String> {
    let made = rooms::towers(seed);
    let model = &made.model;
    // The bodies come in the order of their first faces.
    let wanted: Vec<Vec<&Tower>> = model
        .parts
        .iter()
        .zip(&made.of)
        .map(|(part, towers)| {
            let order = part.shells_in_order().into_iter();
            order.map(|index| &towers[index]).collect()
        })
        .collect();
    let options = Options {
        cells: true,
        slabs: true,
        ..Options::default()
    };
    for (format, bytes) in files(model) {
        let check = || -> Result<(), String> {
            let plain = document(&bytes, &Options::default())?;
            same("parts", plain.parts.len(), wanted.len())?;
            check_undivided(&plain, &wanted)?;
            let divided = document(&bytes, &options)?;
            same("parts", divided.parts.len(), wanted.len())?;
            check_divided(&divided, &wanted)
        };
        check().map_err(|why| format!("{format} file: {why}"))?;
    }
    Ok(())
}

// ── solids in pieces ────────────────────────────────────────────────────

/// Without the option every piece is an open body, and with it each solid is closed.
fn check_pieces(seed: u64) -> Result<(), String> {
    let made = pieces::pieces(seed);
    let options = Options {
        sew: true,
        slabs: true,
        ..Options::default()
    };
    let check = |bytes: &[u8]| -> Result<(), String> {
        let plain = document(bytes, &Options::default())?;
        check_faces(&plain)?;
        same("pieces not to join", plain.sewn, Sewn::default())?;
        let mut bodies_before = plain.parts.iter().flat_map(|part| &part.bodies);
        same(
            "closed pieces",
            bodies_before.any(|body| body.closed),
            false,
        )?;
        let pieces = plain.parts.iter().filter(|part| !part.bodies.is_empty());
        same("pieces", pieces.count(), made.count)?;

        let document = document(bytes, &options)?;
        check_faces(&document)?;
        let sewn = Sewn {
            pieces: made.count,
            bodies: made.wholes.len(),
            ..Sewn::default()
        };
        same("joined", document.sewn, sewn)?;
        let found = bodies(&document);
        same("solids", found.len(), made.wholes.len())?;
        for (index, ((part, body, _), whole)) in found.iter().zip(&made.wholes).enumerate() {
            let name = |what: &str| format!("{what} of solid {index}");
            same(&name("reason to be open"), body.open, None)?;
            same(&name("name"), &part.name, &whole.name)?;
            // Pieces that were scaled fit together at the size of what holds them.
            let own = volume(body.all_faces());
            same_volume(&name("own size"), own, whole.volume)?;
            if whole.pushed {
                let slabs = body.slabs.as_ref();
                let slabs = slabs.ok_or_else(|| name("no outlines"))?;
                check_slabs(slabs, whole.volume)?;
            }
        }
        check_rigid_slabs(&document)
    };
    for (format, bytes) in files(&made.model) {
        check(&bytes).map_err(|why| format!("{format} file: {why}"))?;
    }
    Ok(())
}

// ── tests ───────────────────────────────────────────────────────────────

#[test]
fn a_ring_pulled_up_is_one_level() {
    each_seed(check_pushed);
}

#[test]
fn options_with_nothing_to_do_change_nothing() {
    each_seed(check_untouched);
}

/// Storeys and upright walls, with walls that end in a room and faces that are there twice.
#[test]
fn rooms_come_apart_as_they_were_made() {
    each_seed(check_rooms);
}

/// Pieces turned, mirrored, scaled, and turned over, in one placement or loose in the model.
#[test]
fn solids_in_pieces_are_joined_as_they_were_made() {
    each_seed(check_pieces);
}

/// All of the above with every seed, for as long as asked for.
#[test]
#[ignore = "takes minutes; see the top of the file"]
fn many_models_give_what_the_options_say() {
    let first = budget::number_from("RANDOM_MODELS_SEED", 1_000_000);
    let time = budget::number_from("RANDOM_MODELS_SECONDS", 600);
    println!("from seed {first}, for {time} seconds");
    let mut models: u64 = 0;
    for seed in budget::seeds(first, Duration::from_secs(time), 1) {
        check_seed(seed, check_pushed);
        check_seed(seed, check_untouched);
        check_seed(seed, check_rooms);
        check_seed(seed, check_pieces);
        models += 1;
    }
    println!("{models} seeds");
}
