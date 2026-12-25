//! Shapes turned about an axis, made at random, with the cylinders and cones that are read from
//! them, and the arcs of the outlines to push, compared with those they were made of. A failure
//! names the seed of its shape.
//!
//! A usual run takes a few seconds, from the same seed each time. To run longer, or to repeat a
//! failure: `cargo test --test random_rounds -- --ignored --nocapture`, with
//!
//! - `RANDOM_MODELS_SEED=2` for the first seed, such as one that failed.
//! - `RANDOM_MODELS_SECONDS=60` for the time it takes. With 0, only the first seed runs.

#[path = "common/budget.rs"]
mod budget;
#[path = "common/checks.rs"]
mod checks;
// Some of it is only for the others that use it.
#[allow(dead_code)]
#[path = "../examples/common/placed.rs"]
mod placed;
#[path = "common/random.rs"]
mod random;
#[path = "common/rounds.rs"]
mod rounds;
#[path = "common/turn.rs"]
mod turn;

use checks::{ensure, growth, same, same_volume, volume, Named};
use dutchman_skp::{read_with, Body, Document, Limits, Options};
use rounds::{Lathe, Surface};
use std::f64::consts::TAU;
use std::time::Duration;

/// How long the test runs, and the fewest shapes it makes.
const TIME: Duration = Duration::from_secs(3);
const LEAST: u64 = 40;

fn document(bytes: &[u8], asked: bool) -> Result<Document, String> {
    let options = Options {
        cylinders: asked,
        slabs: asked,
        ..Options::default()
    };
    read_with(bytes, &Limits::default(), &options).map_err(|why| why.to_string())
}

/// What a file says of a round surface.
struct Found {
    surface: Surface,
    sweep: f64,
    faces: usize,
}

fn cylinders(body: &Body) -> Vec<Found> {
    let cylinders = body.cylinders.iter().map(|cylinder| Found {
        surface: Surface {
            radii: [cylinder.radius; 2],
            height: cylinder.height(),
            outward: cylinder.outward,
        },
        sweep: cylinder.sweep,
        faces: cylinder.faces.len(),
    });
    cylinders.collect()
}

fn cones(body: &Body) -> Vec<Found> {
    let cones = body.cones.iter().map(|cone| {
        let [a, b] = cone.radii;
        Found {
            surface: Surface {
                radii: [a.min(b), a.max(b)],
                height: cone.height(),
                outward: cone.outward,
            },
            sweep: cone.sweep,
            faces: cone.faces.len(),
        }
    });
    cones.collect()
}

/// Every surface that is wanted is there once, `size` times as large, and no other one is.
fn check_surfaces(
    what: &str,
    mut found: Vec<Found>,
    wanted: &[Surface],
    (sides, size): (u32, f64),
) -> Result<(), String> {
    same(what, found.len(), wanted.len())?;
    let near = |a: f64, b: f64| (a - b * size).abs() <= 1e-6 * size;
    for surface in wanted {
        let is_it = |found: &Found| {
            let (own, other) = (&found.surface, surface);
            own.outward == other.outward
                && near(own.height, other.height)
                && near(own.radii[0], other.radii[0])
                && near(own.radii[1], other.radii[1])
        };
        let at = found.iter().position(is_it);
        let at = at.ok_or_else(|| format!("{what}: none is {surface:?}, {size} times as large"))?;
        let one = found.swap_remove(at);
        same("sides of a round surface", one.faces, sides as usize)?;
        ensure((one.sweep - TAU).abs() <= 1e-6, || {
            format!("{what}: one goes only {} around", one.sweep)
        })?;
    }
    Ok(())
}

/// A shape without a taper has a level for each of its cylinders outside, with a full circle for
/// each ring. The circles make up the true volume.
fn check_outlines(lathe: &Lathe, body: &Body, size: f64) -> Result<(), String> {
    let Some((levels, rings)) = lathe.levels() else {
        return same("outlines of a taper", body.slabs.is_some(), false);
    };
    let slabs = body.slabs.as_ref();
    let slabs = slabs.ok_or_else(|| "no outlines".to_owned())?;
    same("levels", slabs.levels.len(), levels)?;
    let (straight, _) = lathe.surfaces();
    let is_round = !straight.is_empty();
    let mut volume = 0.0;
    for level in &slabs.levels {
        same("outlines of a level", level.outlines.len(), 1)?;
        let outline = &level.outlines[0];
        same("rings of a level", 1 + outline.holes.len(), rings)?;
        for ring in std::iter::once(&outline.outer).chain(&outline.holes) {
            same("corners of a ring", ring.len(), lathe.sides as usize)?;
        }
        let arcs = if is_round { rings } else { 0 };
        same("arcs of a level", outline.arcs.len(), arcs)?;
        for (index, arc) in outline.arcs.iter().enumerate() {
            same("ring of an arc", arc.ring, index)?;
            same("corners on an arc", arc.count, lathe.sides as usize)?;
            // The outer ring goes around the axis one way, and the hole the other way.
            let sweep = if index == 0 { TAU } else { -TAU };
            same("sweep of an arc", arc.sweep, sweep)?;
            volume += sweep / 2.0 * arc.radius * arc.radius * (level.to - level.from);
        }
    }
    if is_round {
        let (_, round) = lathe.volumes();
        same_volume("with true outlines", volume, round * size * size * size)?;
    }
    Ok(())
}

/// A body with all its round surfaces, `size` times as large as it was made.
fn check_body(lathe: &Lathe, body: &Body, size: f64) -> Result<(), String> {
    same("reason to be open", body.open, None)?;
    check_outlines(lathe, body, size)?;
    let grown = size * size * size;
    let (flat, round) = lathe.volumes();
    let own = volume(&body.faces);
    same_volume("with flat sides", own, flat * grown)?;
    let (straight, tapered) = lathe.surfaces();
    let around = (lathe.sides, size);
    check_surfaces("cylinders", cylinders(body), &straight, around)?;
    check_surfaces("cones", cones(body), &tapered, around)?;
    same("parts of balls and rings", body.turned.len(), 0)?;
    // Each rim that two surfaces share is shared for both.
    let shared = body.cylinders.iter().map(|cylinder| cylinder.shared);
    let shared = shared.chain(body.cones.iter().map(|cone| cone.shared));
    let shared = shared.flatten().filter(|&shared| shared).count();
    same("shared rims", shared, 2 * lathe.shared_rims())?;
    let cylinders = body.cylinders.iter().map(|found| found.volume_change());
    let cones = body.cones.iter().map(|found| found.volume_change());
    let change: f64 = cylinders.chain(cones).sum();
    same_volume("with true surfaces", own + change, round * grown)
}

fn check(lathe: &Lathe) -> Result<(), String> {
    let files = [("packed", Some(lathe.packed())), ("old", lathe.old())];
    for (format, bytes) in files {
        let Some(bytes) = bytes else {
            continue;
        };
        let check = || -> Result<(), String> {
            let plain = document(&bytes, false)?;
            let asked = document(&bytes, true)?;
            for document in [&plain, &asked] {
                same("parts", document.parts.len(), 1)?;
                same("bodies", document.parts[0].bodies.len(), 1)?;
                same("edges left out", document.left_out.edges, 0)?;
                same("bodies not looked at", document.unchecked_slabs, 0)?;
            }
            let (before, body) = (&plain.parts[0].bodies[0], &asked.parts[0].bodies[0]);
            let round = before.cylinders.len() + before.cones.len();
            same("round surfaces not asked for", round, 0)?;
            same("outlines not asked for", before.slabs.is_some(), false)?;
            ensure(before.faces == body.faces, || {
                "the option changed the faces".into()
            })?;
            check_body(lathe, body, 1.0)?;

            let rigid = asked.with_rigid_placements(&Limits::default());
            let rigid = rigid.map_err(|why| format!("no rigid placements: {why}"))?;
            let placed = placed::placed(&asked);
            same("placements", placed.len(), 1)?;
            let size = growth(&placed[0].1).cbrt();
            // A scale this near to 1 is taken for none, and the part stays as it is.
            let size = if (size - 1.0).abs() < 1e-6 { 1.0 } else { size };
            same("parts with rigid placements", rigid.parts.len(), 1)?;
            let checked = check_body(lathe, &rigid.parts[0].bodies[0], size);
            checked.map_err(|why| format!("with rigid placements: {why}"))
        };
        check().map_err(|why| format!("{format} file: {why}"))?;
    }
    Ok(())
}

fn check_seed(seed: u64) {
    let _named = Named(seed);
    let lathe = Lathe::random(seed);
    if let Err(why) = check(&lathe) {
        panic!("seed {seed}, {lathe:?}: {why}");
    }
}

/// It is scaled by a little less than 1, which counts as no scale.
#[test]
fn a_shape_scaled_by_next_to_nothing_stays_as_it_is() {
    check_seed(1_074_172);
}

/// Rods with steps, tapers, bores, and countersinks. With fewer than 12 sides they stay flat.
#[test]
fn turned_shapes_read_as_they_were_made() {
    for seed in budget::seeds(0, TIME, LEAST) {
        check_seed(seed);
    }
}

/// The same for as long as asked for.
#[test]
#[ignore = "takes minutes; see the top of the file"]
fn many_turned_shapes_read_as_they_were_made() {
    let first = budget::number_from("RANDOM_MODELS_SEED", 1_000_000);
    let time = budget::number_from("RANDOM_MODELS_SECONDS", 600);
    println!("from seed {first}, for {time} seconds");
    for seed in budget::seeds(first, Duration::from_secs(time), 1) {
        check_seed(seed);
    }
}
