//! Says what the reader found in a `.skp` file. Run it with
//! `cargo run -q --release --example describe -- [--names] [--sew] [--cells] <file.skp>`.
//!
//! By default the text has counts and sizes only, and no names of parts, placements, tags, or
//! scenes, so that it can be sent in place of a private file. `--names` adds the names. `--sew`
//! joins pieces stored in separate groups first. `--cells` divides bodies with walls inside into
//! closed ones. Without `-q`, cargo also prints the name of the file. A file that is refused gives
//! the error alone, and exit code 1. Attributes are counted and never shown, not even with
//! `--names`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write as _;
use std::process::ExitCode;

use dutchman_skp::{
    Cells, DimensionText, Document, Error, GuideShape, Limits, OpenReason, Options, Projection,
    SceneSection,
};

#[path = "common/placed.rs"]
mod placed;
use placed::{apply, placed, Bounds};

const USAGE: &str = "usage: describe [--names] [--sew] [--cells] <file.skp>";

fn main() -> ExitCode {
    // The message of a panic can quote the file, so it is not shown.
    std::panic::set_hook(Box::new(|_| {}));
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let crashed = |_| Err((1, "the reader crashed on this file".to_owned()));
    match std::panic::catch_unwind(|| run(&args)).unwrap_or_else(crashed) {
        Ok(text) => match std::io::stdout().write_all(text.as_bytes()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        },
        Err((code, why)) => {
            eprintln!("{why}");
            ExitCode::from(code)
        }
    }
}

/// The text for the file named, or an exit code and what went wrong.
pub fn run(args: &[OsString]) -> Result<String, (u8, String)> {
    let (flags, files): (Vec<_>, Vec<_>) = args
        .iter()
        .partition(|arg| arg.to_string_lossy().starts_with('-'));
    let known = |flag: &&OsString| {
        ["--names", "--sew", "--cells"]
            .iter()
            .any(|name| *flag == name)
    };
    let ([file], true) = (&files[..], flags.iter().all(known)) else {
        return Err((2, USAGE.into()));
    };
    let asked = |name: &str| flags.iter().any(|flag| *flag == name);
    let names = asked("--names");
    let options = Options {
        sew: asked("--sew"),
        cells: asked("--cells"),
        cylinders: true,
        wires: true,
        slabs: true,
        attributes: true,
    };
    let bytes =
        std::fs::read(file).map_err(|why| (1_u8, format!("the file can't be read: {why}")))?;
    let read = |options| dutchman_skp::read_with(&bytes, &Limits::default(), &options);
    let refused = |why: Error| (1_u8, refusal(&why.to_string(), names));
    match read(options) {
        Ok(doc) => Ok(describe(&doc, names)),
        // Attributes have limits of their own, and a file past them is still worth describing.
        Err(Error::TooComplex { .. }) => {
            let without = Options {
                attributes: false,
                ..options
            };
            let doc = read(without).map_err(refused)?;
            let note = "The attributes are past a limit, so none are counted.\n";
            Ok(describe(&doc, names) + note)
        }
        Err(why) => Err(refused(why)),
    }
}

/// An error in one line. The parser can quote the name of an entry in the file, which has the name
/// of a material in it, so what is quoted is left out unless names are asked for.
pub fn refusal(why: &str, names: bool) -> String {
    let quoted = why.find('\'').zip(why.rfind('\''));
    let shown = match quoted {
        Some((from, to)) if from < to && !names => {
            format!("{}'(name left out)'{}", &why[..from], &why[to + 1..])
        }
        _ => why.to_owned(),
    };
    let mut out = String::new();
    for c in shown.chars() {
        match c {
            '\'' | '"' | '\\' => out.push(c),
            _ => out.extend(c.escape_debug()),
        }
    }
    out
}

#[derive(Default)]
struct Tag {
    placements: usize,
    bodies: usize,
    wires: usize,
}

/// What a document holds, in lines. Names are escaped, so none can add a line of its own.
pub fn describe(doc: &Document, names: bool) -> String {
    let mut out = String::new();
    let mut line = |text: std::fmt::Arguments| {
        // Writing to a string doesn't fail.
        let _ = writeln!(out, "{text}");
    };
    line(format_args!(
        "{}",
        if names {
            "What dutchman-skp read. This text has names from the file in it."
        } else {
            "What dutchman-skp read. Names are left out; --names adds them."
        }
    ));
    line(format_args!(
        "What is in a part counts once, however often the part is placed."
    ));

    let version = doc.version.as_deref().unwrap_or("not known");
    line(format_args!("SketchUp version in the file: {version}"));
    let has = |text: &Option<String>| if text.is_some() { "yes" } else { "no" };
    line(format_args!(
        "The model has a name: {}, a description: {}",
        has(&doc.name),
        has(&doc.description)
    ));
    match size(doc) {
        Some([x, y, z]) => line(format_args!(
            "Overall size: {x:.2} x {y:.2} x {z:.2} mm, hidden things included \
             (from a box around each part, so parts turned at an angle can make it too large)"
        )),
        None => line(format_args!(
            "Overall size: none, no faces or wires are placed"
        )),
    }
    let loose = if doc.root.is_some() {
        ", one of them the loose geometry"
    } else {
        ""
    };
    line(format_args!("Parts: {}{loose}", doc.parts.len()));
    let described = doc.parts.iter().filter(|part| part.description.is_some());
    line(format_args!(
        "Parts with a description: {}",
        described.count()
    ));
    line(format_args!("Placements: {}", doc.instances.len()));
    line(format_args!("Nesting depth: {}", depth(doc)));

    let bodies = || doc.parts.iter().flat_map(|part| &part.bodies);
    let faces = || bodies().flat_map(|body| body.all_faces());
    let closed = bodies().filter(|body| body.closed).count();
    let open = bodies().count() - closed;
    line(format_args!("Bodies: {closed} closed, {open} open"));
    let mut reasons: BTreeMap<OpenReason, usize> = BTreeMap::new();
    for open in bodies().filter_map(|body| body.open) {
        *reasons.entry(open.reason).or_default() += 1;
    }
    for (reason, bodies) in reasons {
        line(format_args!("  Open, {}: {bodies}", why(reason)));
    }
    let levels = || bodies().filter_map(|body| body.slabs.as_ref().map(|s| s.levels.len()));
    line(format_args!(
        "Closed bodies made of outlines pushed one way: {} in one level, {} in two or more",
        levels().filter(|&levels| levels == 1).count(),
        levels().filter(|&levels| levels > 1).count(),
    ));
    if doc.unchecked_slabs > 0 {
        line(format_args!(
            "  Closed bodies not looked at for that to the end, as it would take too long: {}",
            doc.unchecked_slabs
        ));
    }
    if doc.sewn.pieces > 0 {
        line(format_args!(
            "Joined: {} into {}",
            count(doc.sewn.pieces, "placement", "placements"),
            count(doc.sewn.bodies, "body", "bodies"),
        ));
        line(format_args!(
            "  Lost by that: {}, {}, {}",
            count(
                doc.sewn.lost_names,
                "name of a placement",
                "names of placements"
            ),
            count(doc.sewn.lost_descriptions, "description", "descriptions"),
            count(
                doc.sewn.lost_attributes,
                "set of attributes",
                "sets of attributes"
            ),
        ));
    }
    if doc.cells != Cells::default() {
        let cells = &doc.cells;
        line(format_args!(
            "Bodies divided: {} by walls inside, {} with solids that touch along edges only",
            cells.divided_bodies, cells.touching_bodies
        ));
        line(format_args!(
            "  Their faces: {} between two rooms, {} of loose walls, {} drawn twice",
            cells.shared_faces, cells.loose_faces, cells.doubled_faces
        ));
    }
    line(format_args!("Faces: {}", faces().count()));
    let holes: usize = faces().map(|face| face.holes.len()).sum();
    line(format_args!("Holes in faces: {holes}"));
    let cavities: usize = bodies().map(|body| body.cavities.len()).sum();
    line(format_args!("Cavities: {cavities}"));
    let turned = || bodies().flat_map(|body| &body.turned);
    let alone: usize = bodies().map(|body| body.cylinders.len()).sum();
    let beside: usize = turned().map(|turned| turned.beside.len()).sum();
    let cones: usize = bodies().map(|body| body.cones.len()).sum();
    let beside_cones: usize = turned().map(|turned| turned.beside_cones.len()).sum();
    let balls = turned().filter(|turned| turned.ring_radius == 0.0).count();
    let worked_out = turned().filter(|turned| !turned.profile_from_file);
    line(format_args!(
        "Round surfaces among the faces: {}, {}, {}, {}",
        count(alone + beside, "cylinder", "cylinders"),
        count(cones + beside_cones, "cone", "cones"),
        count(balls, "part of a ball", "parts of balls"),
        count(turned().count() - balls, "part of a ring", "parts of rings"),
    ));
    line(format_args!(
        "  Parts of balls and rings whose profile is worked out from corners: {}",
        worked_out.count()
    ));
    line(format_args!(
        "Faces with a fault in the file: {} too thin, {} bent, {} with invalid loops, {} not checked",
        doc.thin_faces, doc.bent_faces, doc.invalid_faces, doc.unchecked_faces
    ));

    let wires = || doc.parts.iter().flat_map(|part| &part.wires);
    let closed = wires().filter(|wire| wire.closed).count();
    let arcs = || wires().flat_map(|wire| &wire.arcs);
    let circles = arcs().filter(|arc| arc.sweep == std::f64::consts::TAU);
    let circles = circles.count();
    line(format_args!(
        "Wires, of edges that no face uses: {closed} closed, {} open",
        wires().count() - closed
    ));
    line(format_args!(
        "Arcs in wires: {}, and {}",
        count(circles, "full circle", "full circles"),
        count(arcs().count() - circles, "other", "others"),
    ));

    let on_faces = || faces().filter_map(|face| face.color);
    let on_placements = || doc.instances.iter().filter_map(|instance| instance.color);
    let colors: HashSet<[u8; 4]> = on_faces().chain(on_placements()).collect();
    line(format_args!(
        "Colors: {} (on {} and {})",
        colors.len(),
        count(on_faces().count(), "face", "faces"),
        count(on_placements().count(), "placement", "placements"),
    ));

    let pictures = doc.materials.iter().filter(|material| material.picture);
    line(format_args!(
        "Materials: {}, {} of them with a picture",
        doc.materials.len(),
        pictures.count()
    ));

    let notes = || doc.parts.iter().flat_map(|part| &part.notes);
    line(format_args!(
        "Texts: {}, {} of them hidden",
        notes().count(),
        notes().filter(|note| note.hidden).count()
    ));

    let dimensions = || doc.parts.iter().flat_map(|part| &part.dimensions);
    let typed = dimensions().filter(|found| matches!(found.text, DimensionText::Typed(_)));
    let unknown = dimensions().filter(|found| found.text == DimensionText::Unknown);
    line(format_args!(
        "Dimensions: {}, {} of them hidden, {} with a typed text, {} with one that is not read",
        dimensions().count(),
        dimensions().filter(|dimension| dimension.hidden).count(),
        typed.count(),
        unknown.count()
    ));

    let guides = || doc.parts.iter().flat_map(|part| &part.guides);
    let points = guides().filter(|guide| matches!(guide.shape, GuideShape::Point(_)));
    line(format_args!(
        "Guides: {}, {} of them points, {} hidden",
        guides().count(),
        points.count(),
        guides().filter(|guide| guide.hidden).count()
    ));
    let planes = || doc.parts.iter().flat_map(|part| &part.section_planes);
    line(format_args!(
        "Section planes: {}, {} known to be active, {} hidden",
        planes().count(),
        planes().filter(|plane| plane.active == Some(true)).count(),
        planes().filter(|plane| plane.hidden).count()
    ));

    // Only counted, even with names: they can hold private data that SketchUp doesn't show.
    let on_parts = || doc.parts.iter().flat_map(|part| &part.attributes);
    let on_placements = || {
        let placed = doc.instances.iter();
        placed.flat_map(|instance| &instance.attributes)
    };
    line(format_args!(
        "Attributes: {} on parts and {} on placements, in {} and {}",
        on_parts().map(|set| set.values.len()).sum::<usize>(),
        on_placements().map(|set| set.values.len()).sum::<usize>(),
        count(on_parts().count(), "set", "sets"),
        count(on_placements().count(), "set", "sets"),
    ));
    let on_materials = || {
        let materials = doc.materials.iter();
        materials.flat_map(|material| &material.attributes)
    };
    let on_model = &doc.attributes;
    line(format_args!(
        "Attributes: {} on the model and {} on materials, in {} and {}",
        on_model.iter().map(|set| set.values.len()).sum::<usize>(),
        on_materials().map(|set| set.values.len()).sum::<usize>(),
        count(on_model.len(), "set", "sets"),
        count(on_materials().count(), "set", "sets"),
    ));

    let tags = tags(doc);
    line(format_args!(
        "Tags on placements, whole bodies, and wires: {}",
        tags.len()
    ));
    for (number, (name, tag)) in (1..).zip(&tags) {
        let placements = count(tag.placements, "placement", "placements");
        let bodies = count(tag.bodies, "body", "bodies");
        let wires = count(tag.wires, "wire", "wires");
        if names {
            line(format_args!(
                "  Tag {number}, {name:?}: {placements}, {bodies}, {wires}"
            ));
        } else {
            line(format_args!(
                "  Tag {number}: {placements}, {bodies}, {wires}"
            ));
        }
    }
    line(format_args!(
        "Faces with an unnamed tag: {}",
        doc.unnamed_tags
    ));
    line(format_args!(
        "Texts, dimensions, guides, and section planes with an unnamed tag: {}",
        doc.unnamed_drawn_tags
    ));
    line(format_args!(
        "Placements with an unnamed tag: {}",
        doc.unnamed_placement_tags
    ));
    line(format_args!(
        "Wires with an unnamed tag: {}",
        doc.unnamed_wires
    ));
    line(format_args!(
        "Faces with a tag that is lost, as others of the same body or cavity differ: {}",
        doc.untagged_faces
    ));
    let hidden = doc.instances.iter().filter(|instance| instance.hidden);
    line(format_args!(
        "Hidden: {}, {}, {}",
        count(hidden.count(), "placement", "placements"),
        count(
            bodies().filter(|body| body.hidden).count(),
            "body",
            "bodies"
        ),
        count(wires().filter(|wire| wire.hidden).count(), "wire", "wires"),
    ));
    line(format_args!(
        "Hidden faces that show, as others of the same body or cavity do: {}",
        doc.shown_hidden_faces
    ));
    if doc.unread_tag_folders {
        line(format_args!(
            "Tag folders that could not be read: what a hidden one hides may show"
        ));
    }
    if let Some(faces) = doc.older_faces.filter(|faces| faces.read < faces.in_file) {
        line(format_args!(
            "Faces read: {} of about {} in the file, so part of the design may be missing",
            faces.read, faces.in_file
        ));
    }
    let views = doc.scenes.iter().filter(|scene| scene.view.is_some());
    line(format_args!(
        "Scenes: {}, {} with a view",
        doc.scenes.len(),
        views.count()
    ));
    let tags = doc.scenes.iter().flat_map(|scene| &scene.hidden_tags);
    let placements = doc.scenes.iter().flat_map(|scene| &scene.hidden_instances);
    let others: usize = doc.scenes.iter().map(|scene| scene.hidden_elsewhere).sum();
    line(format_args!(
        "Hidden by scenes, added up over them: {}, {}, {}",
        count(tags.map(Vec::len).sum(), "tag", "tags"),
        count(placements.map(Vec::len).sum(), "placement", "placements"),
        count(others, "other thing", "other things"),
    ));
    if doc.scenes.iter().any(|scene| scene.unread_tag_folders) {
        line(format_args!(
            "Tag folders of scenes that could not be read: tags a scene hides may be missing"
        ));
    }
    let cuts = |section: SceneSection| {
        let scenes = doc.scenes.iter();
        scenes.filter(|scene| scene.section == section).count()
    };
    line(format_args!(
        "Cuts in scenes: {} by a section plane, {} by none, {} not known, {} not saved",
        cuts(SceneSection::Plane),
        cuts(SceneSection::NoPlane),
        cuts(SceneSection::Unknown),
        cuts(SceneSection::NotSaved),
    ));
    let view = doc.view.map(|view| view.projection);
    line(format_args!(
        "View the file was saved with: {}",
        match view {
            Some(Projection::Perspective { .. }) => "perspective",
            Some(Projection::Parallel { .. }) => "parallel",
            None => "none",
        }
    ));
    line(format_args!("In the file but not read: {}", doc.left_out));

    if names {
        if let Some(name) = &doc.name {
            line(format_args!("Name of the model: {name:?}"));
        }
        line(format_args!("Names of parts:"));
        for (number, part) in (1..).zip(&doc.parts) {
            line(format_args!("  Part {number}: {:?}", part.name));
        }
        line(format_args!("Names of placements that have one:"));
        for (number, instance) in (1..).zip(&doc.instances) {
            if let Some(name) = &instance.name {
                let part = instance.part + 1;
                line(format_args!(
                    "  Placement {number}, of part {part}: {name:?}"
                ));
            }
        }
        line(format_args!("Names of scenes, and of the tags each hides:"));
        for (number, scene) in (1..).zip(&doc.scenes) {
            let (name, tags) = (&scene.name, scene.hidden_tags.as_deref());
            let tags = tags.unwrap_or_default();
            line(format_args!("  Scene {number}: {name:?}, {tags:?}"));
        }
        line(format_args!("Names of materials:"));
        for (number, material) in (1..).zip(&doc.materials) {
            line(format_args!("  Material {number}: {:?}", material.name));
        }
    }
    out
}

fn why(reason: OpenReason) -> &'static str {
    match reason {
        OpenReason::ManyFaces => "an edge has three or more faces",
        OpenReason::OneFace => "an edge has only one face",
        OpenReason::FaceTwice => "a face walks an edge more than once",
        OpenReason::OneSided => "the surface has only one side",
        OpenReason::NoVolume => "the faces enclose nothing",
        OpenReason::ThinFace => "a face is too thin",
        OpenReason::BentFace => "a face is bent",
        OpenReason::ShortEdge => "an edge is too short",
    }
}

fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

/// The size of the placed model, by the corners of its faces and wires. Only the corners of the box
/// around a part are placed, so many copies of a part with many faces stay cheap.
fn size(doc: &Document) -> Option<[f64; 3]> {
    let boxes: Vec<Option<Bounds>> = doc
        .parts
        .iter()
        .map(|part| {
            let faces = part.bodies.iter().flat_map(|body| body.all_faces());
            let mut bounds = None;
            let wires = part.wires.iter().flat_map(|wire| &wire.points);
            for &point in faces.flat_map(|face| &face.outer).chain(wires) {
                bounds.get_or_insert(Bounds::EMPTY).add(point);
            }
            bounds
        })
        .collect();
    let mut whole = None;
    for (part, matrix) in placed(doc) {
        let Some(Bounds { low, high }) = boxes[part] else {
            continue;
        };
        let whole = whole.get_or_insert(Bounds::EMPTY);
        for corner in 0..8 {
            let far = |axis: usize| corner & (1 << axis) != 0;
            let at = |axis: usize| if far(axis) { high[axis] } else { low[axis] };
            whole.add(apply(&matrix, [at(0), at(1), at(2)]));
        }
    }
    whole.map(|whole: Bounds| whole.size())
}

/// How many placements are inside one another at most: 1 when none is in another.
fn depth(doc: &Document) -> usize {
    let mut depths: Vec<usize> = Vec::with_capacity(doc.instances.len());
    for instance in &doc.instances {
        depths.push(1 + instance.parent.map_or(0, |parent| depths[parent]));
    }
    depths.into_iter().max().unwrap_or(0)
}

/// Each tag with its counts, in the order they are first found.
fn tags(doc: &Document) -> Vec<(&str, Tag)> {
    let mut tags: Vec<(&str, Tag)> = Vec::new();
    let mut known: HashMap<&str, usize> = HashMap::new();
    // Which count each one adds to.
    let placement = |tag: &mut Tag| tag.placements += 1;
    let body = |tag: &mut Tag| tag.bodies += 1;
    let wire = |tag: &mut Tag| tag.wires += 1;
    let placements = doc.instances.iter();
    let placements = placements.map(|instance| (&instance.layer, placement as fn(&mut Tag)));
    let bodies = doc.parts.iter().flat_map(|part| &part.bodies);
    let bodies = bodies.map(|found| (&found.layer, body as fn(&mut Tag)));
    let wires = doc.parts.iter().flat_map(|part| &part.wires);
    let wires = wires.map(|found| (&found.layer, wire as fn(&mut Tag)));
    for (layer, add) in placements.chain(bodies).chain(wires) {
        let Some(name) = layer.as_deref() else {
            continue;
        };
        let index = *known.entry(name).or_insert_with(|| {
            tags.push((name, Tag::default()));
            tags.len() - 1
        });
        add(&mut tags[index].1);
    }
    tags
}
