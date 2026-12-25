//! SketchUp (`.skp`) reader for Dutchman.
//!
//! [`read`] turns the bytes of a `.skp` file into a [`Document`]: planar faces with their holes,
//! grouped into bodies, parts (component definitions, each kept once), and placed instances.
//! Dutchman maps a [`Document`] into its own model behind its optional `import-skp` feature; this
//! crate knows nothing about Dutchman or SolidCraft. [`read_with`] can also return the lines drawn
//! without faces, as [`Wire`]s.
//!
//! A file that is seen to be damaged, or could only be read in part, is refused with a clear error,
//! and so is a file without any faces, unless it has wires and those are asked for. Not all damage
//! can be seen. See the README for that, and for what is not mapped yet. [`LeftOut`] counts what a
//! file holds that is not read.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod attributes;
mod by_id;
mod cells;
mod cones;
mod cylinders;
mod dimensions;
mod face_count;
mod flat;
mod folders;
mod guides;
mod header;
mod info;
mod left_out;
mod loops;
mod many_tags;
mod map;
mod materials;
mod merge;
mod notes;
mod open;
mod packed;
mod partly;
mod records;
mod rigid;
mod scene_folders;
mod scenes;
mod sew;
mod slabs;
mod small;
mod strips;
mod tags;
mod turned;
mod wires;

use std::fmt;

pub use attributes::{AttributeSet, Value};
pub use cells::Cells;
pub use cones::Cone;
pub use cylinders::Cylinder;
pub use dimensions::{Dimension, DimensionText, Offset};
pub use guides::{Guide, GuideShape, SectionPlane};
pub use info::Unit;
pub use left_out::LeftOut;
pub use materials::Material;
pub use notes::{Label, Note};
pub use open::{Open, OpenReason};
pub use scenes::{Projection, Scene, SceneSection, View};
pub use sew::Sewn;
pub use slabs::{Outline, OutlineArc, Slab, Slabs};
pub use turned::Turned;
pub use wires::{Wire, WireArc};

/// A point or vector in millimeters.
pub type Point = [f64; 3];

/// A planar face: its outer boundary and any holes, each a closed loop of points in order
/// (the last point is not repeated). Holes run the other way around from the outer boundary.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Face {
    pub outer: Vec<Point>,
    pub holes: Vec<Vec<Point>>,
    /// Base color as RGBA, if the face itself is painted on the side that shows: the outside of a
    /// closed body, or the front of an open one. An open face painted only on its back has that
    /// color, as faces are often drawn the wrong way around, unless the fronts of its body clearly
    /// look out, as in a box without its lid. An unpainted face takes the [`Instance::color`] it is
    /// placed with.
    pub color: Option<[u8; 4]>,
    /// The material that color is of, as its place in [`Document::materials`].
    pub material: Option<usize>,
}

/// A sealed hollow inside a [`Body`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cavity {
    /// A closed shell whose faces look into the hollow.
    pub faces: Vec<Face>,
    /// The SketchUp tag (layer) all these faces have, as [`Body::layer`].
    pub layer: Option<String>,
    /// Every one of these faces is hidden, as [`Body::hidden`].
    pub hidden: bool,
}

/// Faces that hang together through shared edges. Separate pieces of one group or component
/// definition are separate bodies.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Body {
    /// Neighboring faces in one plane are joined when they look the same and have the same
    /// material.
    pub faces: Vec<Face>,
    /// Sealed hollows inside a closed body.
    /// Where a face without a plane, or an edge that is too short, keeps such a body from being
    /// closed, each hollow is a body of its own instead.
    pub cavities: Vec<Cavity>,
    /// The true cylinders among the faces, which stay as they are. Empty unless asked for with
    /// [`Options::cylinders`].
    pub cylinders: Vec<Cylinder>,
    /// The cones among the faces, such as countersinks and tapered pins, in the same way. Looked
    /// for together with the cylinders. Read about shared rims at [`Cone`] and [`Cylinder`] before
    /// using either.
    pub cones: Vec<Cone>,
    /// The body as outlines pushed along one direction, in one or more levels, when that is all
    /// it is. The faces stay as they are. `None` unless asked for with [`Options::slabs`], and for
    /// a body that is open, has cavities, or has a face that is slanted to every such direction.
    pub slabs: Option<Slabs>,
    /// The parts of balls and rings among the faces, which stay as they are too. Those of one
    /// [`Turned::set`] are used together or not at all. Empty unless asked for with
    /// [`Options::cylinders`].
    pub turned: Vec<Turned>,
    /// True when the faces close into a watertight shell and each has a plane. An open body stays
    /// a surface body; holes are never patched to force a solid. The outer loops of a closed body
    /// run counterclockwise seen from outside.
    pub closed: bool,
    /// Why the body is not closed, and where to look. `None` for a closed body.
    pub open: Option<Open>,
    /// The SketchUp tag (layer) all faces around the outside have. `None` when they are untagged
    /// or differ, and [`Document::untagged_faces`] counts the faces whose tag is lost so.
    pub layer: Option<String>,
    /// Every face around the outside is hidden in SketchUp, directly, through its tag, or through a
    /// folder its tag is in, at any depth. When only some are, all of them show, and
    /// [`Document::shown_hidden_faces`] counts those. Folders that can't be read hide nothing, and
    /// [`Document::unread_tag_folders`] says so.
    pub hidden: bool,
}

impl Body {
    /// Every face, those of the cavities included.
    pub fn all_faces(&self) -> impl Iterator<Item = &Face> {
        let cavities = self.cavities.iter().flat_map(|cavity| &cavity.faces);
        self.faces.iter().chain(cavities)
    }
}

/// A component definition (or a group's own geometry). Every instance of it shares this one copy.
/// It has no bodies when it only holds other components, or only drawn lines. A definition placed
/// nowhere is left out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Part {
    pub name: String,
    /// The GUID of the definition, as 32 hex digits. SketchUp gives a definition a new one when it
    /// is edited, so it names one shape of it, in this file or another. `None` for the model's
    /// loose geometry, a definition without one, and a copy that
    /// [`Document::with_rigid_placements`] made with another shape.
    pub guid: Option<String>,
    /// The description typed for the component in SketchUp, if there is one.
    pub description: Option<String>,
    pub bodies: Vec<Body>,
    /// The edges that no face uses, joined end to end. Empty unless asked for with
    /// [`Options::wires`].
    pub wires: Vec<Wire>,
    /// The texts and labels drawn in it.
    pub notes: Vec<Note>,
    /// The linear dimensions drawn in it.
    pub dimensions: Vec<Dimension>,
    /// The guides drawn in it, points first and then lines.
    pub guides: Vec<Guide>,
    pub section_planes: Vec<SectionPlane>,
    /// The attributes of the component itself, which all its placements share, if
    /// [`Options::attributes`] asks for them. A copy at another scale keeps their values. The part
    /// [`Document::root`] has none, as those of the model are in [`Document::attributes`].
    pub attributes: Vec<AttributeSet>,
}

/// A placement of a [`Part`]. `parent` is the instance it is nested in (`None` at the model
/// root); `transform` is relative to that parent, as a column-major 4x4 matrix in millimeters.
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    pub part: usize,
    pub parent: Option<usize>,
    pub name: Option<String>,
    pub transform: [f64; 16],
    /// The SketchUp tag (layer) of this placement, if any.
    pub layer: Option<String>,
    /// This placement is hidden in SketchUp, directly, through its tag, or through a folder its tag
    /// is in, as [`Body::hidden`]. What is nested in it is then out of sight too, but is marked only
    /// if it is hidden itself.
    pub hidden: bool,
    /// The paint on this placement, as RGBA. It colors the unpainted faces of its part and of
    /// everything nested in it, unless a placement nearer to the face is painted too.
    pub color: Option<[u8; 4]>,
    /// The material that color is of, as its place in [`Document::materials`].
    pub material: Option<usize>,
    /// The attributes of this placement alone, if [`Options::attributes`] asks for them.
    pub attributes: Vec<AttributeSet>,
}

/// The faces of a file from before SketchUp 2021, those of components placed nowhere included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OlderFaces {
    /// Faces that were read, before any are joined, split, or left out.
    pub read: usize,
    /// Records in the file that look like faces, counted apart from the reading. When these are
    /// more, the rest of the design may be missing in part, though nothing else says so.
    pub in_file: usize,
}

/// What a `.skp` file holds, in millimeters.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Document {
    pub parts: Vec<Part>,
    pub instances: Vec<Instance>,
    /// The part with what sits at the model root, outside any instance, if there are faces, wires,
    /// or anything else there that a part can hold.
    pub root: Option<usize>,
    /// Every material the file lists, in its order, used or not. Those that SketchUp keeps for the
    /// colors of tags are not among them.
    pub materials: Vec<Material>,
    /// Faces with a tag that the file's list of tags doesn't have, counted once per part. Such a
    /// face has no [`Body::layer`], and shows. A file from before SketchUp 2021 can give one tag
    /// several numbers. After 1,000 numbers that are not the first of their tag, or of none, faces
    /// with any other such number count here too.
    pub unnamed_tags: usize,
    /// Texts, dimensions, guides, and section planes with a tag that the file's list of tags doesn't
    /// have, counted once per part. Such a one comes without a tag, and shows unless it is hidden
    /// itself.
    pub unnamed_drawn_tags: usize,
    /// Placements with a tag that the file's list of tags doesn't have, counted as they are in
    /// [`Document::instances`], but before [`Options::sew`] joins any. Such a placement has no [`Instance::layer`], and its tag hides
    /// nothing.
    pub unnamed_placement_tags: usize,
    /// Wires with a tag that has no known name, counted once per part. Such a wire has no
    /// [`Wire::layer`], and shows even if its tag is hidden.
    pub unnamed_wires: usize,
    /// Faces that are hidden in the file, as [`Body::hidden`] says, but show here, because
    /// not every face of their shell is hidden: the outside of a body, or one cavity. Counted once
    /// per part, as the file has them, before any are joined or split. Not counted are a face too
    /// thin to have a plane that is left out, and one with a tag that could not be named, unless
    /// the face is hidden itself. A hidden [`Instance`] changes nothing here.
    pub shown_hidden_faces: usize,
    /// Faces with a named tag that is lost, because the faces of their shell do not all have the
    /// same one, so that it has no [`Body::layer`] or [`Cavity::layer`]. Counted as
    /// [`Document::shown_hidden_faces`], and a face can be in both. Those in
    /// [`Document::unnamed_tags`] are not counted again.
    pub untagged_faces: usize,
    /// The file has tag folders that could not be read, so what a hidden one hides may show. They
    /// are damaged, nest more than 100 deep, or are over a million with the tags in them, or one has
    /// a mark that is neither that for shown nor that for hidden.
    pub unread_tag_folders: bool,
    /// How many faces a file from before SketchUp 2021 holds, and how many of them were read.
    /// `None` for newer files, whose records are checked in another way.
    pub older_faces: Option<OlderFaces>,
    /// What [`Options::sew`] joined. All zeros unless it was asked for and found something to join.
    /// The counts of faces here are of the file's own faces, as they were before that, but
    /// [`Document::invalid_faces`] and [`Document::unchecked_faces`] are of the faces as returned.
    pub sewn: Sewn,
    /// Faces too thin to have a plane, counted once per part. One is left out where the shell is
    /// closed without it, as its outline runs back over itself. Another may be joined into a
    /// neighbor in its plane, and then its body can be closed. A face that stays without a plane
    /// keeps its body from being closed.
    pub thin_faces: usize,
    /// Faces with corners spread across their plane by more than 0.001 mm, or a millionth of the
    /// face's size if that is more, and at most 0.0254 mm; counted once per part. One spread by
    /// no more than 0.254 mm, at the largest size the part is placed at, is split into triangles on
    /// its own corners. Where it is spread
    /// further, or how to split it is not certain, it stays, and its body is not closed.
    ///
    /// In a scaled copy from [`Document::with_rigid_placements`], a face that had a plane is bent
    /// only when it is off by more, beside its size, than it was allowed, or by more than
    /// 0.0254 mm. One that can't be split there keeps its body from being closed, too. However many
    /// scaled copies a part has, a face of it counts once.
    pub bent_faces: usize,
    /// What was done to bodies with walls inside, counted once per part. Nothing unless asked for
    /// with [`Options::cells`].
    pub cells: Cells,
    /// What the file holds that is not read, for the caller to tell the user.
    pub left_out: LeftOut,
    /// Faces that a CAD kernel is likely to refuse, counted once per part: a loop has two corners
    /// in one place, or crosses or touches itself or another, or a hole is not inside the outer
    /// loop. They are kept as they are.
    pub invalid_faces: usize,
    /// Faces not checked for that, counted once per part: too many corners close together, wrong
    /// in very many places, or past the bound on the comparing. Reading has one bound for the whole
    /// file.
    pub unchecked_faces: usize,
    /// Closed bodies that have no [`Body::slabs`] only because looking for them would take too long,
    /// counted once per part. They may be plain extrusions all the same. Those that lost theirs in
    /// a scaled copy for that reason count too. 0 unless asked for with [`Options::slabs`].
    pub unchecked_slabs: usize,
    /// The unit the file shows lengths in, for display only: the document is in millimeters.
    /// `None` when the file doesn't say, or says it in a way we don't read, as files from before
    /// SketchUp 2021 do.
    pub unit: Option<Unit>,
    /// The SketchUp version in the file's header, such as `25.0.575`. A file saved for an older
    /// SketchUp has that older version.
    pub version: Option<String>,
    /// The scenes saved in the file, in its order. [`LeftOut::scenes`] counts those past 10,000,
    /// and those that could not be read in a file from before SketchUp 2021.
    pub scenes: Vec<Scene>,
    /// The view the file was saved with, whichever scene was selected. `None` when the file has
    /// none, or one that is no view, as [`Scene::view`] says.
    pub view: Option<View>,
    /// The name of the model, as typed in SketchUp's model info, if there is one. It is not the name
    /// of the file.
    pub name: Option<String>,
    /// The description of the model, from the same place.
    pub description: Option<String>,
    /// The attributes of the model itself, if [`Options::attributes`] asks for them. In a file from
    /// before SketchUp 2021 OpenSKP has to search for them, and says nothing when it can't read what
    /// it finds.
    pub attributes: Vec<AttributeSet>,
}

/// Why a file was not read.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The file is not a readable SketchUp file (damaged, truncated, or another format).
    Unreadable(String),
    /// The file is larger than the caller allows.
    TooLarge { bytes: u64, limit: u64 },
    /// The file is packed, and could unpack to more than the caller allows, or its model is over
    /// 4 GiB, which can't be checked.
    TooLargeUnpacked { bytes: u64, limit: u64 },
    /// Only part of the file could be read, so opening it would lose geometry. `unread` counts
    /// what is known to be missing: top-level objects that couldn't be read, groups that the file
    /// holds but places nowhere, or, where the faces that were read make no body, the other faces.
    Incomplete { unread: usize },
    /// The file describes more than the caller allows.
    TooComplex { what: &'static str, limit: u64 },
    /// The file has no body, no wire, and nothing that is counted as left out: it is empty, or is
    /// damaged in a way that hides its contents.
    Empty,
    /// The file has no body, and no wire if those are asked for, but it holds other things, such as
    /// drawn lines without [`Options::wires`]. All of them are counted, those too that would come
    /// with a body.
    NoFaces(LeftOut),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unreadable(why) => write!(f, "not a readable SketchUp file: {why}"),
            Error::TooLarge { bytes, limit } => {
                write!(f, "the file is {bytes} bytes, over the {limit}-byte limit")
            }
            Error::TooLargeUnpacked { bytes, limit } => write!(
                f,
                "the file could unpack to {bytes} bytes, over the {limit}-byte limit"
            ),
            Error::Incomplete { unread } => write!(
                f,
                "only part of the file could be read: {unread} objects are missing"
            ),
            Error::TooComplex { what, limit } => {
                write!(f, "the file has more than {limit} {what}")
            }
            Error::Empty => write!(
                f,
                "there is nothing to convert: no faces were found in the file"
            ),
            Error::NoFaces(left_out) => write!(
                f,
                "there is nothing to convert: no faces were found in the model, only {left_out}"
            ),
        }
    }
}

impl std::error::Error for Error {}

/// Limits the caller sets on a read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_bytes: u64,
    /// The most that parsing may unpack: the model and the materials, without pictures and styles,
    /// which are left out. This limits what is unpacked, not what reading takes in memory. The
    /// model is also unpacked once before parsing, for a check, and that copy is freed first. Files
    /// since SketchUp 2021 are ZIP containers, and older files are not packed.
    pub max_unpacked_bytes: u64,
    /// Placed components, counting each one inside every copy of what holds it.
    pub max_instances: usize,
    /// Bytes of names, descriptions, and texts, those of tags, materials, scenes, and the tags they
    /// hide included, over all placed components. With [`Options::attributes`], those of attributes
    /// count here too.
    pub max_name_bytes: usize,
    /// Attributes over the model, its materials, all parts, and all placed components, when
    /// [`Options::attributes`] asks for them.
    /// Each set counts as one, and so does each value, those in lists included.
    pub max_attributes: usize,
    /// Memory for the copies [`Document::with_rigid_placements`] makes of parts at other scales.
    pub max_copied_bytes: usize,
    /// How deep components may nest.
    pub max_depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_bytes: 1 << 30,
            max_unpacked_bytes: 1 << 30,
            max_instances: 1_000_000,
            max_name_bytes: 64 << 20,
            max_attributes: 1_000_000,
            max_copied_bytes: 1 << 30,
            max_depth: 100,
        }
    }
}

/// What to do beyond reading the flat faces as they are. Nothing by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// Report the round surfaces the file states: right circular cylinders in [`Body::cylinders`],
    /// right circular cones in [`Body::cones`], and parts of spheres and tori in [`Body::turned`].
    pub cylinders: bool,
    /// Report the edges that no face uses, in [`Part::wires`]. A file that holds only such edges is
    /// then read, and not refused.
    pub wires: bool,
    /// Report which closed bodies are plain extrusions, or stacks of them, in [`Body::slabs`].
    pub slabs: bool,
    /// Join pieces that the file stores in separate groups or components into one body, where their
    /// border edges coincide. Some programs write one solid as hundreds of placed groups with a
    /// face or a few each, and without this each of them is an open body.
    ///
    /// A border edge has one face of its piece. Two of them join when no third one lies there, not
    /// even one that covers only a part of them and meets no other, their corners are at most
    /// 0.00005 mm apart, and they run opposite ways, or do once whole pieces are turned over. That
    /// is half the distance below which this reader takes two corners for one, so that no two
    /// corners it keeps apart are both that near to a third. It is measured in the model; where the
    /// group around the pieces is itself scaled down, it is that much less there. Matched corners
    /// take a position that one of them has. Where one long edge faces several short ones, it gets
    /// the corners between them, if each is that near to it and every stretch then joins.
    ///
    /// The hollow of a solid shares no edge with its outside. It becomes a cavity where both close,
    /// and every face of the hollow looks into it in the file, and every face of the outside out.
    ///
    /// No hole is filled, and no face is added or stretched. The result is
    /// [`closed`](Body::closed) by the same check as every other body, and otherwise says why not in
    /// [`Body::open`].
    ///
    /// Only placements with the same parent, tag, and hidden state join, whose parts are placed
    /// once, hold nothing else, and have only open bodies, all with one tag and hidden state. So a
    /// component that is used many times stays one. What joined is one [`Part`], named after its
    /// parent if it has one, and placed once under it without a transform. Paint on a placement goes
    /// to its unpainted faces. Cylinders, cones, and slabs, when asked for, are looked for in the
    /// joined body. A placement that a scene hides by itself stays one, and so does one whose part
    /// has a text, a dimension, a guide, a section plane, or, when those are asked for, a wire. The
    /// names, descriptions, and attributes of what was joined are lost. [`Document::sewn`] counts
    /// them, and what was joined.
    pub sew: bool,
    /// Divide a body with walls inside into closed bodies, one for each room, which each have a
    /// copy of the walls between them. The outside does not change, and the volumes add up to what
    /// it holds. Solids drawn as one that touch along edges only come apart, too.
    ///
    /// A wall that ends inside a room, with a free edge, divides nothing, and becomes a surface
    /// body of its own. So does a face with the outside on both sides and no free edge, such as one
    /// that covers an end of a hole through a solid. Of faces that lie exactly on each other, one
    /// stays.
    ///
    /// The body stays as it is where the faces around an edge have no certain order, a solid would
    /// touch itself along an edge, the outside has a gap or a fin, or a face is too thin or bent.
    ///
    /// The rooms of a cavity become one cavity, and the walls between them surface bodies. Cavities
    /// that touch along edges only stay an open body. [`Document::cells`] counts what was done.
    pub cells: bool,
    /// Report the attributes of the model, materials, components, and placements, in
    /// [`Document::attributes`], [`Material::attributes`], [`Part::attributes`], and
    /// [`Instance::attributes`]. Programs and people store what they like there, such as prices and
    /// names, so they can hold private data that nothing on the screen shows. Those of faces, edges,
    /// and tags are not returned.
    pub attributes: bool,
}

/// Read a `.skp` file. Never panics on bad input.
pub fn read(bytes: &[u8], limits: &Limits) -> Result<Document, Error> {
    read_with(bytes, limits, &Options::default())
}

/// [`read`], with more to report as `options` asks.
pub fn read_with(bytes: &[u8], limits: &Limits, options: &Options) -> Result<Document, Error> {
    let size = bytes.len() as u64;
    if size > limits.max_bytes {
        return Err(Error::TooLarge {
            bytes: size,
            limit: limits.max_bytes,
        });
    }
    let stopped = |_| Error::Unreadable("the reader stopped on this file".into());
    let limit = limits.max_unpacked_bytes;
    let used =
        std::panic::catch_unwind(|| packed::used_entries(bytes, limit)).map_err(stopped)??;
    let bytes = used.as_deref().unwrap_or(bytes);
    let older = !header::is_packed(bytes);
    let in_file = older.then(|| face_count::in_older(bytes));
    let older_scenes = if older { scenes::in_older(bytes) } else { 0 };
    // Checked before parsing, so that this copy of the model is freed before OpenSKP unpacks its
    // own. The answer is used further down, as the errors on the way there come first.
    let checked = std::panic::catch_unwind(|| check_model(bytes)).map_err(stopped);
    let checked = match checked {
        Ok(Err(too_many)) => return Err(too_many),
        Ok(Ok(hidden)) => Ok(hidden),
        Err(stopped) => Err(stopped),
    };
    let parsed =
        std::panic::catch_unwind(|| openskp::parse_skp(bytes, &openskp::ParseOptions::default()))
            .map_err(stopped)?;
    drop(used);
    let mut model = parsed.map_err(|e| Error::Unreadable(e.to_string()))?;
    let mut unread = Vec::new();
    let mut certain_cuts: &[bool] = &[];
    if let Ok(Some((hidden, by_scene))) = &checked {
        folders::hide(&mut model, hidden);
        unread = by_scene.hide(&mut model.pages, limits.max_name_bytes);
        certain_cuts = by_scene.certain_cuts(model.pages.len());
    }
    let older_faces = in_file.map(|in_file| OlderFaces {
        read: std::iter::once(model.root())
            .chain(model.definitions.values())
            .map(|definition| definition.faces.len())
            .sum(),
        in_file,
    });
    let mut document = map::document(&model, limits, options)?;
    let unread_scenes = older_scenes.saturating_sub(model.pages.len());
    document.left_out.scenes = document.left_out.scenes.saturating_add(unread_scenes);
    drop(model);
    document.older_faces = older_faces;
    for (scene, unread) in document.scenes.iter_mut().zip(unread) {
        scene.unread_tag_folders = unread;
    }
    scenes::check_sections(&mut document, certain_cuts);
    // OpenSKP can read a damaged file as a model with nothing in it, and says nothing that tells
    // it apart from an empty one.
    let no_body = document.parts.iter().all(|part| part.bodies.is_empty());
    if let Some(faces) = older_faces.filter(|faces| no_body && faces.read < faces.in_file) {
        return Err(Error::Incomplete {
            unread: faces.in_file - faces.read,
        });
    }
    let empty = no_body && document.parts.iter().all(|part| part.wires.is_empty());
    let mut held = document.left_out.and_returned(&document.parts);
    held.scenes += document.scenes.len();
    if empty && held == LeftOut::default() {
        return Err(Error::Empty);
    }
    // OpenSKP drops a record that runs past the one that holds it, with everything after it
    // there, and says nothing.
    let Some((hidden, _)) = checked? else {
        return Err(Error::Unreadable(
            "a record in the model runs past the one that holds it".into(),
        ));
    };
    document.unread_tag_folders = hidden.unread;
    // After the check above, so that a damaged file is not described by what is left of it.
    if empty {
        return Err(Error::NoFaces(held));
    }
    Ok(document)
}

/// What tag folders hide: in the model as it is, and in each scene.
type Folders = (folders::Hidden, scene_folders::ByScene);

/// The tags that folders hide in a packed file's model, as it is and in each scene, or `None` if
/// its records don't fill one another exactly. No tags for a file that has no such model, or that
/// OpenSKP does not read as a packed one. `None` for a model that OpenSKP refuses to unpack, which
/// isn't unpacked here either: parsing then ends in OpenSKP's own error. An error for a file with
/// too many tags.
fn check_model(bytes: &[u8]) -> Result<Option<Folders>, Error> {
    if !header::is_packed(bytes) {
        return Ok(Some(Folders::default()));
    }
    if packed::refused(bytes) {
        return Ok(None);
    }
    let Some(model) = packed::model(bytes) else {
        return Ok(Some(Folders::default()));
    };
    // Past 4 GiB the lengths wrap around, which this does not follow.
    if u32::try_from(model.len()).is_err() {
        return Err(Error::TooLargeUnpacked {
            bytes: model.len() as u64,
            limit: u64::from(u32::MAX),
        });
    }
    let fit = many_tags::check(&model)?;
    Ok(fit.then(|| (folders::read(&model), scene_folders::read(&model))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_bytes_are_refused_cleanly() {
        let bytes: Vec<u8> = (0..4096u32)
            .map(|i| (i.wrapping_mul(2654435761) >> 24) as u8)
            .collect();
        assert!(matches!(
            read(&bytes, &Limits::default()),
            Err(Error::Unreadable(_))
        ));
    }

    #[test]
    fn empty_and_truncated_input_is_refused_cleanly() {
        assert!(matches!(
            read(&[], &Limits::default()),
            Err(Error::Unreadable(_))
        ));
        assert!(matches!(
            read(b"PK\x03\x04", &Limits::default()),
            Err(Error::Unreadable(_))
        ));
    }

    /// A SketchUp header and a ZIP container. Each entry has a name, its packed bytes, and the
    /// size it states. It is stored as is when that is the number of bytes, and deflated if not.
    pub(crate) fn packed(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
        let (mut zip, mut directory) = (Vec::new(), Vec::new());
        let short = |out: &mut Vec<u8>, value: usize| out.extend((value as u16).to_le_bytes());
        let long = |out: &mut Vec<u8>, value: usize| out.extend((value as u32).to_le_bytes());
        for &(name, data, size) in entries {
            let method = if size as usize == data.len() { 0 } else { 8 };
            let at = zip.len();
            zip.extend(b"PK\x03\x04");
            zip.extend([0u8; 22]);
            short(&mut zip, name.len());
            short(&mut zip, 0);
            zip.extend(name.as_bytes());
            zip.extend(data);

            directory.extend(b"PK\x01\x02");
            // Versions, flags, method, time, and date.
            for value in [20, 20, 0, method, 0, 0] {
                short(&mut directory, value);
            }
            long(&mut directory, openskp::zip::crc32(data) as usize);
            long(&mut directory, data.len());
            long(&mut directory, size as usize);
            short(&mut directory, name.len());
            // Extra field, comment, disk, and attributes.
            directory.extend([0u8; 12]);
            long(&mut directory, at);
            directory.extend(name.as_bytes());
        }
        let at = zip.len();
        zip.extend(&directory);
        zip.extend(b"PK\x05\x06");
        for value in [0, 0, entries.len(), entries.len()] {
            short(&mut zip, value);
        }
        long(&mut zip, directory.len());
        long(&mut zip, at);
        short(&mut zip, 0);
        [&[0xff, 0xfe, 0xff, 0x0e][..], &zip].concat()
    }

    fn unpacked_to(limit: u64) -> Limits {
        Limits {
            max_unpacked_bytes: limit,
            ..Limits::default()
        }
    }

    #[test]
    fn a_small_file_that_unpacks_past_the_limit_is_refused_before_parsing() {
        let bytes = packed(&[
            ("model.dat", &[0], 100_000),
            ("meta/meta.dat", &[0], 100_000),
        ]);
        assert_eq!(
            read(&bytes, &unpacked_to(150_000)),
            Err(Error::TooLargeUnpacked {
                bytes: 200_000,
                limit: 150_000
            })
        );
    }

    #[test]
    fn pictures_do_not_count_and_materials_count_as_often_as_they_can_be_unpacked() {
        let bytes = packed(&[
            ("model.dat", &[0], 100),
            ("materials/a/material.xml", &[0], 1000),
            ("materials/b/material.xml", &[0], 10),
            ("materials/b/b.jpg", &[0], 1_000_000),
        ]);
        assert_eq!(
            read(&bytes, &unpacked_to(2000)),
            Err(Error::TooLargeUnpacked {
                bytes: 100 + 2 * 1000 + 2 * 10,
                limit: 2000
            })
        );
    }

    #[test]
    fn a_damaged_file_that_reads_as_empty_is_refused() {
        // The first record claims more bytes than there are, so OpenSKP reads none.
        let bytes = packed(&[("model.dat", &[0xff; 16], 16)]);
        assert_eq!(read(&bytes, &unpacked_to(16)), Err(Error::Empty));
    }

    #[test]
    fn the_errors_of_parsing_come_before_that_of_the_records() {
        // The record runs past the end, and the header is not that of a SketchUp file.
        let mut bytes = packed(&[("model.dat", &[0xff; 16], 16)]);
        assert!(matches!(check_model(&bytes), Ok(None)));
        bytes[0] = 0;
        let parsed = openskp::parse_skp(&bytes, &openskp::ParseOptions::default());
        let why = parsed.unwrap_err().to_string();
        assert_eq!(read(&bytes, &unpacked_to(16)), Err(Error::Unreadable(why)));
    }

    #[test]
    fn only_a_file_read_as_a_packed_one_has_its_records_checked() {
        // The record runs past the end.
        let packed = packed(&[("model.dat", &[0xff; 16], 16)]);
        assert!(matches!(check_model(&packed), Ok(None)));
        let version = "{17.0.0}".encode_utf16().flat_map(u16::to_le_bytes);
        let mut older = vec![0xff, 0xfe, 0xff, 0x0e, 0xff, 0xfe, 0xff, 8];
        older.extend(version);
        older.extend(&packed[4..]);
        assert!(!header::is_packed(&older));
        assert!(matches!(check_model(&older), Ok(Some(_))));
        let mut other = packed;
        other[0] = 0;
        assert!(matches!(check_model(&other), Ok(Some(_))));
    }

    #[test]
    fn a_model_that_openskp_does_not_unpack_ends_in_its_error() {
        let bytes = packed(&[("model.dat", &[0], 2 << 20)]);
        assert!(packed::refused(&bytes));
        let parsed = openskp::parse_skp(&bytes, &openskp::ParseOptions::default());
        let why = parsed.unwrap_err().to_string();
        assert!(why.contains("ratio"), "{why}");
        assert_eq!(
            read(&bytes, &Limits::default()),
            Err(Error::Unreadable(why))
        );
        assert!(!packed::refused(&packed(&[("model.dat", &[0], 1000)])));
    }

    #[test]
    fn a_file_over_the_limit_is_refused_before_parsing() {
        let limits = Limits {
            max_bytes: 4,
            ..Limits::default()
        };
        assert_eq!(
            read(&[0; 8], &limits),
            Err(Error::TooLarge { bytes: 8, limit: 4 })
        );
    }
}
