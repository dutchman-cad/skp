//! Models made at random, written in both formats, read, and compared with what went in. A failure
//! names the seed of its model. `tests/random_damage.rs` damages such files.
//!
//! A usual run takes a few seconds, from the same seed each time. To run longer, or to repeat a
//! failure: `cargo test --test random_models -- --ignored --nocapture`, with
//!
//! - `RANDOM_MODELS_SEED=2` for the first seed, such as one that failed.
//! - `RANDOM_MODELS_SECONDS=60` for the time it takes. With 0, only the first seed runs.

#[path = "common/budget.rs"]
mod budget;
mod common;
#[path = "../examples/common/placed.rs"]
mod placed;
#[path = "common/random.rs"]
mod random;
#[path = "common/turn.rs"]
mod turn;
#[path = "common/written.rs"]
mod written;

use dutchman_skp::{read, read_with, Document, Limits, Options, Wire};
use placed::{Bounds, Matrix};
use random::{apply, Definition, Line, Model, Paint, Point, Shell, Wanted, IDENTITY};
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::time::Duration;

/// How long each test runs, and the fewest models it makes.
const TIME: Duration = Duration::from_secs(3);
const LEAST: u64 = 20;

fn ensure(holds: bool, what: impl FnOnce() -> String) -> Result<(), String> {
    if holds {
        Ok(())
    } else {
        Err(what())
    }
}

fn same<T: PartialEq + Debug>(what: &str, got: T, wanted: T) -> Result<(), String> {
    ensure(got == wanted, || {
        format!("{what}: {got:?}, expected {wanted:?}")
    })
}

/// Names the seed when a check panics, where there is no error to name it in.
struct Named(u64);

impl Drop for Named {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("seed {}", self.0);
        }
    }
}

type Check = fn(&Model) -> Result<(), String>;

fn check_seed(seed: u64, wanted: Wanted, check: Check) {
    let _named = Named(seed);
    if let Err(why) = check(&Model::random(seed, wanted)) {
        panic!("seed {seed}, {wanted:?}: {why}");
    }
}

/// Checks models from one seed after another, for a few seconds.
fn each_model(wanted: Wanted, check: Check) {
    for seed in budget::seeds(0, TIME, LEAST) {
        check_seed(seed, wanted, check);
    }
}

/// Reads the model from both formats, and checks each with `check`.
fn in_both(model: &Model, check: impl Fn(&Document) -> Result<(), String>) -> Result<(), String> {
    for (format, bytes) in [
        ("old", written::old(model)),
        ("packed", written::packed(model)),
    ] {
        let read = read(&bytes, &Limits::default());
        let checked = read.map_err(|why| why.to_string());
        let checked = checked.and_then(|document| check(&document));
        checked.map_err(|why| format!("{format} file: {why}"))?;
    }
    Ok(())
}

// ── parts and bodies ────────────────────────────────────────────────────

/// The definitions that become parts, in the order of the document.
fn parts(model: &Model) -> Vec<&Definition> {
    let root = model.root.holds_any().then_some(&model.root);
    let mut placed: Vec<usize> = Vec::new();
    for (_, place) in model.placed() {
        if !placed.contains(&place.part) {
            placed.push(place.part);
        }
    }
    let placed = placed.into_iter().map(|part| &model.parts[part]);
    root.into_iter().chain(placed).collect()
}

/// The volume inside these faces, which is negative when they look inward.
fn volume<'a>(faces: impl IntoIterator<Item = &'a dutchman_skp::Face>) -> f64 {
    let mut six = 0.0;
    let mut base = None;
    for face in faces {
        // Measured from a corner, as far from the origin rounding would show.
        let base = *base.get_or_insert(face.outer[0]);
        for around in std::iter::once(&face.outer).chain(&face.holes) {
            let near = |p: Point| [0, 1, 2].map(|axis| p[axis] - base[axis]);
            let [a, b, c] = near(around[0]);
            for pair in around.windows(2) {
                let ([d, e, f], [g, h, i]) = (near(pair[0]), near(pair[1]));
                six += a * (e * i - f * h) + b * (f * g - d * i) + c * (d * h - e * g);
            }
        }
    }
    six / 6.0
}

fn same_volume(what: &str, got: f64, wanted: f64) -> Result<(), String> {
    ensure((got - wanted).abs() <= wanted * 1e-6, || {
        format!("{what}: volume {got}, expected {wanted}")
    })
}

/// The bodies of one part: closed or open, the faces, the hollows, and what they enclose.
fn check_bodies(
    model: &Model,
    part: &dutchman_skp::Part,
    definition: &Definition,
) -> Result<(), String> {
    let shells = definition.shells_in_order();
    let bodies = shells
        .iter()
        .filter(|&&shell| definition.shells[shell].holder.is_none());
    same("bodies", part.bodies.len(), bodies.clone().count())?;
    for (body, &index) in part.bodies.iter().zip(bodies) {
        let shell = &definition.shells[index];
        let name = |what: &str| format!("{what} of shell {index}");
        same(&name("closed"), body.closed, shell.closed)?;
        same(&name("open"), body.open.is_none(), shell.closed)?;
        let faces = model.joined(shell).len();
        same(&name("faces"), body.faces.len(), faces)?;
        if shell.closed {
            same_volume(&name("outside"), volume(&body.faces), shell.volume)?;
        }
        let hollows = shells.iter().map(|&shell| &definition.shells[shell]);
        let hollows: Vec<&Shell> = hollows
            .filter(|shell| shell.holder == Some(index))
            .collect();
        same(&name("cavities"), body.cavities.len(), hollows.len())?;
        for (cavity, hollow) in body.cavities.iter().zip(hollows) {
            let faces = model.joined(hollow).len();
            same(&name("cavity faces"), cavity.faces.len(), faces)?;
            // Its faces look into it.
            same_volume(&name("cavity"), -volume(&cavity.faces), hollow.volume)?;
        }
    }
    Ok(())
}

/// Nothing is left out, bent, or otherwise wrong with a file we wrote.
fn check_nothing_wrong(document: &Document) -> Result<(), String> {
    let faults = [
        ("faces with an unnamed tag", document.unnamed_tags),
        (
            "placements with an unnamed tag",
            document.unnamed_placement_tags,
        ),
        (
            "faces not read",
            document
                .older_faces
                .map_or(0, |faces| faces.in_file.abs_diff(faces.read)),
        ),
        ("thin faces", document.thin_faces),
        ("bent faces", document.bent_faces),
        ("invalid faces", document.invalid_faces),
        ("unchecked faces", document.unchecked_faces),
        ("edges left out", document.left_out.edges),
        ("textures left out", document.left_out.textures),
        ("pictures left out", document.left_out.pictures),
    ];
    for (what, count) in faults {
        same(what, count, 0)?;
    }
    same("unread folders", document.unread_tag_folders, false)
}

fn check_parts(model: &Model, document: &Document) -> Result<(), String> {
    check_nothing_wrong(document)?;
    let wanted = parts(model);
    same("parts", document.parts.len(), wanted.len())?;
    let loose = model.root.holds_any();
    same("root", document.root, loose.then_some(0))?;
    for (index, (part, definition)) in document.parts.iter().zip(wanted).enumerate() {
        let name = if loose && index == 0 {
            "Model"
        } else {
            definition.name.as_str()
        };
        same("name of a part", part.name.as_str(), name)?;
        check_bodies(model, part, definition).map_err(|why| format!("part {name}: {why}"))?;
    }
    Ok(())
}

/// Every placement: its part, what it is nested in, its name, and its place there.
fn check_placements(model: &Model, document: &Document) -> Result<(), String> {
    let wanted = model.placed();
    same("placements", document.instances.len(), wanted.len())?;
    let loose = usize::from(model.root.holds_any());
    let mut order: Vec<usize> = Vec::new();
    for (index, (instance, (parent, place))) in document.instances.iter().zip(wanted).enumerate() {
        let known = order.iter().position(|&part| part == place.part);
        let part = known.unwrap_or_else(|| {
            order.push(place.part);
            order.len() - 1
        });
        let name = |what: &str| format!("{what} of placement {index}");
        same(&name("part"), instance.part, loose + part)?;
        same(&name("parent"), instance.parent, parent)?;
        same(&name("name"), &instance.name, &place.name)?;
        let m = &instance.transform;
        for row in 0..3 {
            for axis in 0..3 {
                let (got, wanted) = (m[row + 4 * axis], place.linear[row][axis]);
                ensure((got - wanted).abs() <= 1e-12, || {
                    format!("{}: {m:?}, expected {:?}", name("axes"), place.linear)
                })?;
            }
            ensure((m[row + 12] - place.to[row]).abs() <= 1e-9, || {
                format!("{}: {m:?}, expected {:?}", name("origin"), place.to)
            })?;
        }
    }
    // A group is there only for its placement, so one placed nowhere is something else.
    let all = model.parts.iter().chain([&model.root]);
    let groups: Vec<usize> = all
        .flat_map(|definition| &definition.places)
        .filter(|place| place.group)
        .map(|place| place.part)
        .collect();
    let unplaced = (0..model.parts.len())
        .filter(|part| !order.contains(part) && !groups.contains(part))
        .count();
    let got = document.left_out.unplaced_components;
    same("components placed nowhere", got, unplaced)
}

/// The document with rigid placements has the same bodies in the same places, and each placement
/// is a turn, mirrored or not, and a move.
fn check_rigid(document: &Document, placed: &Measured) -> Result<Document, String> {
    let rigid = document
        .with_rigid_placements(&Limits::default())
        .map_err(|why| format!("no rigid placements: {why}"))?;
    let check = || -> Result<(), String> {
        check_nothing_wrong(&rigid)?;
        let instances = document.instances.len();
        same("placements", rigid.instances.len(), instances)?;
        for (index, instance) in rigid.instances.iter().enumerate() {
            let m = &instance.transform;
            for (a, b) in [(0, 0), (1, 1), (2, 2), (0, 1), (0, 2), (1, 2)] {
                let along: f64 = (0..3).map(|row| m[4 * a + row] * m[4 * b + row]).sum();
                let wanted = if a == b { 1.0 } else { 0.0 };
                ensure((along - wanted).abs() <= 1e-9, || {
                    format!("placement {index} is not rigid: {m:?}")
                })?;
            }
        }
        Measured::of_document(&rigid).check(placed)
    };
    check().map_err(|why| format!("with rigid placements: {why}"))?;
    Ok(rigid)
}

// ── what shows ──────────────────────────────────────────────────────────

/// The tag that all faces of a shell have, whether all are hidden, and the faces of each color.
type Look = (Option<String>, bool, BTreeMap<Option<Paint>, usize>);

fn colors(faces: impl IntoIterator<Item = Option<Paint>>) -> BTreeMap<Option<Paint>, usize> {
    let mut out = BTreeMap::new();
    for color in faces {
        *out.entry(color).or_default() += 1;
    }
    out
}

/// What the reader has to say of a shell.
fn wanted_look(model: &Model, shell: &Shell) -> Look {
    let tag = shell.faces[0].look.tag;
    let shared = shell.faces.iter().all(|face| face.look.tag == tag);
    let hidden = shell.faces.iter().all(|face| model.is_hidden(face));
    let outward = shell.fronts_look_out();
    let faces = model.joined(shell).into_iter().map(|face| {
        if shell.closed {
            model.paint(face.look.outside)
        } else if outward {
            model.paint(face.front())
        } else {
            // Both sides of any other open shell show, and the front counts first.
            model.paint(face.front().or(face.back()))
        }
    });
    let tag = model.tag_name(tag.filter(|_| shared));
    (tag, hidden, colors(faces))
}

/// The tags, what is hidden, and the colors of every shell and placement, and the counts of what a
/// document can't say.
fn check_looks(model: &Model, document: &Document) -> Result<(), String> {
    let (mut shown_hidden, mut untagged) = (0, 0);
    for (part, definition) in document.parts.iter().zip(parts(model)) {
        let shells = definition.shells_in_order();
        let shells = || {
            shells
                .iter()
                .map(|&index| (index, &definition.shells[index]))
        };
        let bodies = shells().filter(|(_, shell)| shell.holder.is_none());
        for (body, (index, shell)) in part.bodies.iter().zip(bodies) {
            let name = |what: &str| format!("{what} {index} of part {}", part.name);
            let faces = colors(body.faces.iter().map(|face| face.color));
            let got = (body.layer.clone(), body.hidden, faces);
            same(&name("look of shell"), got, wanted_look(model, shell))?;
            let hollows = shells().filter(|(_, shell)| shell.holder == Some(index));
            for (cavity, (_, hollow)) in body.cavities.iter().zip(hollows) {
                let faces = colors(cavity.faces.iter().map(|face| face.color));
                let got = (cavity.layer.clone(), cavity.hidden, faces);
                same(&name("look in shell"), got, wanted_look(model, hollow))?;
            }
        }
        for shell in &definition.shells {
            let (tag, hidden, _) = wanted_look(model, shell);
            let faces = || shell.faces.iter();
            if !hidden {
                shown_hidden += faces().filter(|face| model.is_hidden(face)).count();
            }
            if tag.is_none() {
                untagged += faces().filter(|face| face.look.tag.is_some()).count();
            }
        }
    }
    let got = (document.shown_hidden_faces, document.untagged_faces);
    let wanted = (shown_hidden, untagged);
    same("hidden faces that show, and tagged ones", got, wanted)?;
    for (index, (instance, (_, place))) in document.instances.iter().zip(model.placed()).enumerate()
    {
        let got = (instance.layer.clone(), instance.hidden, instance.color);
        let wanted = (
            model.tag_name(place.tag),
            place.hidden || model.hides(place.tag),
            model.paint(place.paint),
        );
        same(&format!("look of placement {index}"), got, wanted)?;
    }
    Ok(())
}

/// How many faces show in each color once everything is placed, and how many are out of sight. An
/// unpainted face has the color of the nearest painted placement around it.
type Seen = BTreeMap<(Option<Paint>, bool), usize>;

fn seen_in_document(document: &Document) -> Seen {
    let mut out = Seen::new();
    let mut add = |part: usize, (paint, hidden): (Option<Paint>, bool)| {
        for body in &document.parts[part].bodies {
            let outside = body.faces.iter().map(|face| (face, body.hidden));
            let hollows = body.cavities.iter();
            let inside = hollows.flat_map(|c| c.faces.iter().map(move |face| (face, c.hidden)));
            for (face, own) in outside.chain(inside) {
                let look = (face.color.or(paint), hidden || own);
                *out.entry(look).or_default() += 1;
            }
        }
    };
    if let Some(root) = document.root {
        add(root, (None, false));
    }
    let mut looks: Vec<(Option<Paint>, bool)> = Vec::new();
    for instance in &document.instances {
        let (paint, hidden) = instance
            .parent
            .map_or((None, false), |parent| looks[parent]);
        let look = (instance.color.or(paint), hidden || instance.hidden);
        add(instance.part, look);
        looks.push(look);
    }
    out
}

fn seen_in_model(model: &Model) -> Seen {
    let mut out = Seen::new();
    let mut add = |definition: &Definition, (paint, hidden): (Option<Paint>, bool)| {
        for shell in &definition.shells {
            let (_, own, colors) = wanted_look(model, shell);
            for (color, count) in colors {
                let look = (color.or(paint), hidden || own);
                *out.entry(look).or_default() += count;
            }
        }
    };
    add(&model.root, (None, false));
    let mut looks: Vec<(Option<Paint>, bool)> = Vec::new();
    for (parent, place) in model.placed() {
        let (paint, hidden) = parent.map_or((None, false), |parent| looks[parent]);
        let own = place.hidden || model.hides(place.tag);
        let look = (model.paint(place.paint).or(paint), hidden || own);
        add(&model.parts[place.part], look);
        looks.push(look);
    }
    out
}

// ── drawn lines ─────────────────────────────────────────────────────────

fn near(a: Point, b: Point) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1e-6)
}

/// Whether these are the points of the line, from either end, and from anywhere on a closed one.
fn is_line(got: &[Point], line: &Line) -> bool {
    let count = line.points.len();
    let starts = if line.closed { count } else { 1 };
    let from = |start: usize, back: bool| {
        line.points.iter().enumerate().all(|(index, &point)| {
            let at = (start + index) % count;
            near(got[if back { count - 1 - at } else { at }], point)
        })
    };
    got.len() == count && (0..starts).any(|start| from(start, false) || from(start, true))
}

/// The wires of every part are the lines it was made with, and with their looks.
fn check_wires(model: &Model, document: &Document) -> Result<(), String> {
    same("wires with an unknown tag", document.unnamed_wires, 0)?;
    for (part, definition) in document.parts.iter().zip(parts(model)) {
        let name = |what: &str| format!("{what} of part {}", part.name);
        same(&name("wires"), part.wires.len(), definition.lines.len())?;
        for line in &definition.lines {
            let mut wires = part.wires.iter();
            let wire = wires.find(|wire| is_line(&wire.points, line));
            let wire = wire.ok_or_else(|| format!("{}: {line:?}", name("no wire for a line")))?;
            let got = (
                wire.closed,
                wire.layer.clone(),
                wire.hidden,
                wire.arcs.len(),
            );
            let hidden = line.hidden || model.hides(line.tag);
            let wanted = (line.closed, model.tag_name(line.tag), hidden, 0);
            same(&name("look of a wire"), got, wanted)?;
        }
    }
    Ok(())
}

/// With rigid placements every wire is where it was.
fn check_rigid_wires(document: &Document, rigid: &Document) -> Result<(), String> {
    let at = |wire: &Wire, matrix: &Matrix| -> Vec<Point> {
        let points = wire.points.iter();
        points.map(|&point| placed::apply(matrix, point)).collect()
    };
    let pairs = placed::placed(document)
        .into_iter()
        .zip(placed::placed(rigid));
    for (index, ((part, matrix), (copy, moved))) in pairs.enumerate() {
        let (wires, copies) = (&document.parts[part].wires, &rigid.parts[copy].wires);
        same("wires with rigid placements", copies.len(), wires.len())?;
        for (wire, copy) in wires.iter().zip(copies) {
            let (wanted, got) = (at(wire, &matrix), at(copy, &moved));
            let mut pairs = got.iter().zip(&wanted);
            let there = got.len() == wanted.len() && pairs.all(|(&a, &b)| near(a, b));
            ensure(there, || {
                format!("wire at place {index} with rigid placements: {got:?}, expected {wanted:?}")
            })?;
            let look = |wire: &Wire| (wire.closed, wire.layer.clone(), wire.hidden);
            same("look with rigid placements", look(copy), look(wire))?;
        }
    }
    Ok(())
}

// ── the placed model ────────────────────────────────────────────────────

/// What there is of a model as placed.
struct Measured {
    bounds: Bounds,
    volume: f64,
    closed: usize,
    open: usize,
    cavities: usize,
}

impl Measured {
    const NOTHING: Measured = Measured {
        bounds: Bounds::EMPTY,
        volume: 0.0,
        closed: 0,
        open: 0,
        cavities: 0,
    };

    fn of_document(document: &Document) -> Measured {
        let mut out = Measured::NOTHING;
        for (part, matrix) in placed::placed(document) {
            let grown = growth(&matrix);
            for body in &document.parts[part].bodies {
                out.cavities += body.cavities.len();
                if body.closed {
                    out.closed += 1;
                    out.volume += volume(body.all_faces()) * grown;
                } else {
                    out.open += 1;
                }
                for &point in body.all_faces().flat_map(|face| &face.outer) {
                    out.bounds.add(placed::apply(&matrix, point));
                }
            }
        }
        out
    }

    fn of_model(model: &Model) -> Measured {
        let mut out = Measured::NOTHING;
        out.add(&model.root, &(IDENTITY, [0.0; 3]));
        let mut world: Vec<(random::Linear, Point)> = Vec::new();
        for (parent, place) in model.placed() {
            let (above, from) = parent.map_or((IDENTITY, [0.0; 3]), |parent| world[parent]);
            let columns = [0, 1, 2].map(|axis| {
                let column = [0, 1, 2].map(|row| place.linear[row][axis]);
                apply(&above, column)
            });
            let linear = [0, 1, 2].map(|row| [0, 1, 2].map(|axis| columns[axis][row]));
            let to = apply(&above, place.to);
            let to = [0, 1, 2].map(|axis| to[axis] + from[axis]);
            out.add(&model.parts[place.part], &(linear, to));
            world.push((linear, to));
        }
        out
    }

    /// Adds what a definition holds itself, placed here.
    fn add(&mut self, definition: &Definition, (linear, to): &(random::Linear, Point)) {
        let grown = determinant(linear).abs();
        for shell in &definition.shells {
            match (shell.closed, shell.holder) {
                (false, _) => self.open += 1,
                (true, None) => {
                    self.closed += 1;
                    self.volume += shell.volume * grown;
                }
                (true, Some(_)) => {
                    self.cavities += 1;
                    self.volume -= shell.volume * grown;
                }
            }
            for &corner in shell.faces.iter().flat_map(|face| &face.loops[0]) {
                let at = apply(linear, shell.corners[corner]);
                self.bounds.add([0, 1, 2].map(|axis| at[axis] + to[axis]));
            }
        }
    }

    fn check(&self, wanted: &Measured) -> Result<(), String> {
        same("closed bodies as placed", self.closed, wanted.closed)?;
        same("open bodies as placed", self.open, wanted.open)?;
        same("cavities as placed", self.cavities, wanted.cavities)?;
        same_volume("as placed", self.volume, wanted.volume)?;
        let size = wanted.bounds.size().into_iter().fold(1.0, f64::max);
        let ends = |bounds: &Bounds| [bounds.low, bounds.high].concat();
        let (got, wanted) = (ends(&self.bounds), ends(&wanted.bounds));
        let mut pairs = got.iter().zip(&wanted);
        ensure(pairs.all(|(a, b)| (a - b).abs() <= size * 1e-9), || {
            format!("box as placed: {got:?}, expected {wanted:?}")
        })
    }
}

fn determinant(rows: &random::Linear) -> f64 {
    let [[a, b, c], [d, e, f], [g, h, i]] = *rows;
    a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
}

/// How many times larger a placement makes a volume, whatever way around.
fn growth(m: &Matrix) -> f64 {
    determinant(&[0, 1, 2].map(|row| [m[row], m[row + 4], m[row + 8]])).abs()
}

// ── both formats ────────────────────────────────────────────────────────

/// The file as a document, without what it says only of itself.
fn plain(format: &str, bytes: &[u8]) -> Result<Document, String> {
    let read = read(bytes, &Limits::default());
    let mut document = read.map_err(|why| format!("{format} file: {why}"))?;
    (document.unit, document.version) = (None, None);
    // Only older files state how many faces they have.
    document.older_faces = None;
    // Each writer has a view of its own.
    document.view = None;
    for part in &mut document.parts {
        part.guid = None;
    }
    Ok(document)
}

/// Two files read as the same document, down to the last digit and the order of everything.
fn check_same((one, first): (&str, Vec<u8>), (two, second): (&str, Vec<u8>)) -> Result<(), String> {
    let (first, second) = (plain(one, &first)?, plain(two, &second)?);
    ensure(first == second, || {
        let [first, second] = [first, second].map(|document| format!("{document:#?}"));
        let mut lines = first.lines().zip(second.lines()).enumerate();
        match lines.find(|(_, (first, second))| first != second) {
            Some((line, (first, second))) => {
                let (first, second) = (first.trim(), second.trim());
                format!("line {line} is {first} in the {one} file, and {second} in the {two} one")
            }
            None => format!("one of the {one} and {two} files has more than the other"),
        }
    })
}

fn check_both_formats(model: &Model) -> Result<(), String> {
    let old = written::old(model);
    check_same(("old", old), ("packed", written::packed(model)))
}

/// The model with the components of each definition before its groups, as OpenSKP's writer for the
/// later format puts them.
fn components_first(model: &Model) -> Model {
    let mut model = model.clone();
    let parts = model.parts.iter_mut().chain([&mut model.root]);
    parts.for_each(|definition| definition.places.sort_by_key(|place| place.group));
    model
}

/// The packed file that OpenSKP writes, which is laid out in another way than ours.
fn check_openskp_packed(model: &Model) -> Result<(), String> {
    let model = components_first(model);
    let theirs = written::packed_by_openskp(&model);
    check_same(("packed", written::packed(&model)), ("OpenSKP", theirs))
}

// ── tests ───────────────────────────────────────────────────────────────

const SHAPES: Wanted = Wanted {
    trees: false,
    looks: false,
    cuts: true,
    lines: false,
};
const TREES: Wanted = Wanted {
    trees: true,
    looks: false,
    cuts: false,
    lines: false,
};
const ALL: Wanted = Wanted {
    trees: true,
    looks: true,
    cuts: true,
    lines: false,
};
const LINES: Wanted = Wanted {
    trees: true,
    looks: true,
    cuts: false,
    lines: true,
};

fn check_shapes(model: &Model) -> Result<(), String> {
    let placed = Measured::of_model(model);
    in_both(model, |document| {
        check_parts(model, document)?;
        Measured::of_document(document).check(&placed)
    })
}

fn check_trees(model: &Model) -> Result<(), String> {
    let placed = Measured::of_model(model);
    in_both(model, |document| {
        check_parts(model, document)?;
        check_placements(model, document)?;
        Measured::of_document(document).check(&placed)?;
        check_rigid(document, &placed).map(|_| ())
    })
}

fn check_all(model: &Model) -> Result<(), String> {
    let placed = Measured::of_model(model);
    let seen = seen_in_model(model);
    in_both(model, |document| {
        check_parts(model, document)?;
        check_placements(model, document)?;
        Measured::of_document(document).check(&placed)?;
        check_looks(model, document)?;
        same("faces as placed", seen_in_document(document), seen.clone())?;
        let rigid = check_rigid(document, &placed)?;
        let what = "faces with rigid placements";
        same(what, seen_in_document(&rigid), seen.clone())
    })
}

/// With wires asked for every line is one, and without them its edges are counted. In both formats,
/// and in the later one as OpenSKP writes it, too.
fn check_lines(model: &Model) -> Result<(), String> {
    let model = &components_first(model);
    let placed = Measured::of_model(model);
    let limits = Limits::default();
    let options = Options {
        wires: true,
        ..Options::default()
    };
    let lines = parts(model).into_iter().flat_map(|part| &part.lines);
    let edges: usize = lines.map(Line::sides).sum();
    let check = |bytes: &[u8]| -> Result<(), String> {
        let document = read_with(bytes, &limits, &options).map_err(|why| why.to_string())?;
        check_parts(model, &document)?;
        check_placements(model, &document)?;
        Measured::of_document(&document).check(&placed)?;
        check_looks(model, &document)?;
        check_wires(model, &document)?;
        let rigid = check_rigid(&document, &placed)?;
        check_rigid_wires(&document, &rigid)?;

        let plain = read(bytes, &limits).map_err(|why| why.to_string())?;
        same("edges that no face uses", plain.left_out.edges, edges)?;
        let wires: usize = plain.parts.iter().map(|part| part.wires.len()).sum();
        same("wires not asked for", wires, 0)
    };
    for (format, bytes) in [
        ("old", written::old(model)),
        ("packed", written::packed(model)),
        ("OpenSKP", written::packed_by_openskp(model)),
    ] {
        check(&bytes).map_err(|why| format!("{format} file: {why}"))?;
    }
    Ok(())
}

/// Boxes, prisms with holes, open shells, and solids with hollows, several in one part.
#[test]
fn shapes_read_as_they_were_made() {
    each_model(SHAPES, check_shapes);
}

/// Parts in parts, shared, turned, mirrored, and scaled evenly and unevenly.
#[test]
fn trees_of_components_read_as_they_were_made() {
    each_model(TREES, check_trees);
}

/// Tags in folders, hidden faces, placements, tags, and folders, and colors on faces and
/// placements, with what each face shows in the end.
#[test]
fn tags_colors_and_hidden_things_read_as_they_were_made() {
    each_model(ALL, check_all);
}

/// Lines beside shapes and alone, open and closed, on tags and hidden, in parts that are turned,
/// mirrored, and scaled.
#[test]
fn drawn_lines_read_as_they_were_made() {
    each_model(LINES, check_lines);
}

#[test]
fn both_formats_read_as_the_same_document() {
    each_model(ALL, check_both_formats);
}

#[test]
fn a_packed_file_of_openskp_reads_as_the_same_document() {
    each_model(ALL, check_openskp_packed);
}

/// All of the above with every seed, for as long as asked for.
#[test]
#[ignore = "takes minutes; see the top of the file"]
fn many_models_read_as_they_were_made() {
    let first = budget::number_from("RANDOM_MODELS_SEED", 1_000_000);
    let time = budget::number_from("RANDOM_MODELS_SECONDS", 600);
    println!("from seed {first}, for {time} seconds");
    let mut models: u64 = 0;
    for seed in budget::seeds(first, Duration::from_secs(time), 1) {
        check_seed(seed, SHAPES, check_shapes);
        check_seed(seed, TREES, check_trees);
        check_seed(seed, ALL, check_all);
        check_seed(seed, ALL, check_both_formats);
        check_seed(seed, ALL, check_openskp_packed);
        check_seed(seed, LINES, check_lines);
        models += 1;
    }
    println!("{models} seeds");
}
