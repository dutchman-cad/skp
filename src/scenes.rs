//! The scenes a user saved, and the view the file was saved with.
//!
//! OpenSKP reads both. A scene names what it hides by the persistent ID that SketchUp gives every
//! entity. Those of placements are followed to our instances while these are made, and only the IDs
//! that some scene names are kept for that.

use std::collections::{HashMap, HashSet};

use openskp::model::{Page, ViewCamera};
use openskp::{EntityId, SkpModel};

use crate::map::{dot, length, minus, MM_PER_INCH};
use crate::tags::Budget;
use crate::{Error, Point};

/// How many scenes are returned.
pub(crate) const MOST_SCENES: usize = 10_000;

/// How many different IDs are followed to placements.
const MOST_IDS: usize = 1_000_000;

/// How many hidden instances all scenes together may list.
const MOST_HIDDEN: usize = 10_000_000;

/// How near the eye may be to the target, beside the larger of their coordinates, before the
/// direction between them is only rounding.
const NEAR: f64 = 1e-12;

/// How far the up direction must be from the line of sight, as the sine of the angle.
const ALONG: f64 = 1e-6;

/// Where someone looks from, and how.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// In millimeters.
    pub eye: Point,
    /// A point looked at, in millimeters. It is never where the eye is.
    pub target: Point,
    /// What is up in the picture: a direction of length 1, perpendicular to the line from the eye
    /// to the target.
    pub up: [f64; 3],
    pub projection: Projection,
}

/// How a [`View`] shows depth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Projection {
    Perspective {
        /// In degrees, more than 0 and less than 180. Whether it is measured across the picture or
        /// upright isn't known here. The file has a mark for it, which OpenSKP does not return. In
        /// the files we looked at, that mark was always the one OpenSKP's notes call upright.
        field_of_view: f64,
    },
    Parallel {
        /// How much of the model the picture shows from its bottom to its top, in millimeters.
        height: f64,
    },
}

/// A scene saved in SketchUp: a named view, with what is hidden in it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene {
    pub name: String,
    /// `None` when the scene does not save a camera, or saves one that is no view: it has no eye,
    /// target, or up direction, the eye is on the target, up is along the line of sight, or a
    /// number it needs is not usable. It is also `None` in older files whose scenes OpenSKP reads
    /// only in part.
    pub view: Option<View>,
    /// The names of the tags the scene hides, each once: themselves, or through a tag folder they
    /// are in, at any depth. [`Scene::unread_tag_folders`] says when folders are missing.
    ///
    /// `None` when the scene does not save which tags it hides, so that showing it leaves them as
    /// they are, or when that isn't known and there are none. SketchUp's own tag for what has none,
    /// `Layer0` or `Untagged`, can be among them, and then stands for everything without a tag.
    pub hidden_tags: Option<Vec<String>>,
    /// The scene hides tag folders that could not be read, so tags may be missing from
    /// [`Scene::hidden_tags`]. The reasons are those of
    /// [`Document::unread_tag_folders`](crate::Document::unread_tag_folders), or there are very
    /// many scenes and folders.
    pub unread_tag_folders: bool,
    /// The placements the scene hides itself, not through a tag, as places in
    /// [`Document::instances`](crate::Document::instances) in rising order. One in a component is
    /// hidden in every copy of that component. What is nested in a hidden one is out of sight too,
    /// but is listed only if it is hidden itself. `None` as for [`Scene::hidden_tags`].
    pub hidden_instances: Option<Vec<usize>>,
    /// How many more things the scene hides that are not in [`Scene::hidden_instances`]: single
    /// faces and edges, pictures, and whatever else is no [`Instance`](crate::Instance) here. Files
    /// from before SketchUp 2017 don't say what these are, and nothing is counted in them.
    pub hidden_elsewhere: usize,
    /// The scene that was selected when the file was saved. The view may have been moved since it
    /// was, and [`Document::view`](crate::Document::view) is the one the file was saved with.
    pub shown: bool,
}

/// The placements that some scene hides, by their ID.
pub(crate) struct Hidden<'a> {
    wanted: HashMap<EntityId, Placed<'a>>,
}

#[derive(Default)]
struct Placed<'a> {
    source: Option<&'a openskp::Instance>,
    /// Every copy of the source.
    instances: Vec<usize>,
    /// Another placement in the file has the same ID, so which is meant isn't known.
    shared: bool,
}

impl<'a> Hidden<'a> {
    pub(crate) fn new(model: &SkpModel) -> Self {
        let mut wanted: HashMap<EntityId, Placed> = HashMap::new();
        let pages = model.pages.iter().take(MOST_SCENES);
        // 0 stands for an entity without an ID.
        let ids = pages.flat_map(|page| &page.hidden_entity_ids);
        for &id in ids.filter(|id| **id != 0) {
            if wanted.len() == MOST_IDS {
                break;
            }
            wanted.entry(id).or_default();
        }
        Self { wanted }
    }

    /// Notes that `placement` became the instance at `index`.
    pub(crate) fn placed(&mut self, placement: &'a openskp::Instance, index: usize) {
        let Some(found) = placement.id.and_then(|id| self.wanted.get_mut(&id)) else {
            return;
        };
        let source = *found.source.get_or_insert(placement);
        if std::ptr::eq(source, placement) {
            found.instances.push(index);
        } else {
            found.shared = true;
        }
    }

    fn instances(&self, id: EntityId) -> Option<&[usize]> {
        let found = self.wanted.get(&id)?;
        let known = !found.shared && !found.instances.is_empty();
        known.then_some(found.instances.as_slice())
    }
}

/// The scenes in the file's order, and how many there are past the bound.
pub(crate) fn read(
    model: &SkpModel,
    hidden: &Hidden,
    budget: &mut Budget,
) -> Result<(Vec<Scene>, usize), Error> {
    let mut left = MOST_HIDDEN;
    let mut scenes = Vec::new();
    for page in model.pages.iter().take(MOST_SCENES) {
        let (hidden_instances, hidden_elsewhere) = hides(page, hidden, &mut left);
        scenes.push(Scene {
            name: budget.keep(Some(&page.name))?.unwrap_or_default(),
            view: view_of(page),
            hidden_tags: tags(page, budget)?,
            // Set by the caller, who has the folders.
            unread_tag_folders: false,
            hidden_instances,
            hidden_elsewhere,
            shown: page.selected,
        });
    }
    let past = model.pages.len() - scenes.len();
    Ok((scenes, past))
}

/// Whether a scene saves what is listed. Where the file doesn't say, a list with something in it
/// does.
fn saved<T>(stated: Option<bool>, listed: &[T]) -> bool {
    stated.unwrap_or(!listed.is_empty())
}

fn tags(page: &Page, budget: &mut Budget) -> Result<Option<Vec<String>>, Error> {
    if !saved(page.use_hidden_layers(), &page.hidden_layers) {
        return Ok(None);
    }
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for name in &page.hidden_layers {
        if seen.insert(name) {
            names.extend(budget.keep(Some(name))?);
        }
    }
    Ok(Some(names))
}

/// The instances a scene hides, and how many other things. `left` is how many more instances may
/// be listed; those of an ID past it count as other things.
fn hides(page: &Page, hidden: &Hidden, left: &mut usize) -> (Option<Vec<usize>>, usize) {
    let ids = &page.hidden_entity_ids;
    let objects = saved(page.use_hidden_objects(), ids);
    if !objects && !saved(page.use_hidden_geometry(), ids) {
        return (None, 0);
    }
    let mut instances = Vec::new();
    let mut elsewhere = 0;
    for &id in ids {
        match hidden.instances(id) {
            Some(found) if objects && found.len() <= *left => {
                *left -= found.len();
                instances.extend_from_slice(found);
            }
            _ => elsewhere += 1,
        }
    }
    instances.sort_unstable();
    // An ID can be listed twice.
    instances.dedup();
    (objects.then_some(instances), elsewhere)
}

fn view_of(page: &Page) -> Option<View> {
    if page.use_camera() == Some(false) {
        return None;
    }
    view(&ViewCamera {
        eye: page.eye?,
        target: page.target?,
        up: page.up?,
        fov: page.fov,
        parallel: page.parallel,
        ortho_height: page.ortho_height,
    })
}

/// The view of a camera, or `None` if it is no camera.
pub(crate) fn view(camera: &ViewCamera) -> Option<View> {
    let eye = camera.eye.map(|at| at * MM_PER_INCH);
    let target = camera.target.map(|at| at * MM_PER_INCH);
    if !eye.iter().chain(&target).all(|at| at.is_finite()) {
        return None;
    }
    let along = minus(target, eye);
    if largest(along) <= largest(eye).max(largest(target)) * NEAR {
        return None;
    }
    let along = unit(along)?;
    let up = unit(camera.up)?;
    let off = dot(up, along);
    let up = minus(up, along.map(|value| value * off));
    if length(up) < ALONG {
        return None;
    }
    let up = unit(up)?;
    let projection = if camera.parallel {
        let height = camera.ortho_height * MM_PER_INCH;
        Projection::Parallel { height }
    } else {
        let field_of_view = camera.fov;
        Projection::Perspective { field_of_view }
    };
    let usable = match projection {
        Projection::Parallel { height } => height > 0.0 && height.is_finite(),
        Projection::Perspective { field_of_view } => field_of_view > 0.0 && field_of_view < 180.0,
    };
    usable.then_some(View {
        eye,
        target,
        up,
        projection,
    })
}

fn largest(vector: Point) -> f64 {
    vector.into_iter().map(f64::abs).fold(0.0, f64::max)
}

/// The direction of a vector of any size. `None` for one without a direction, or with a number
/// that isn't finite.
fn unit(vector: Point) -> Option<Point> {
    if !vector.iter().all(|value| value.is_finite()) {
        return None;
    }
    // First to a size whose square neither vanishes nor overflows.
    let size = largest(vector);
    let near = vector.map(|value| value / size);
    let whole = length(near);
    let out = near.map(|value| value / whole);
    out.iter().all(|value| value.is_finite()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::tests::{box_faces, corners, shape};
    use crate::{Document, LeftOut, Limits, Options};
    use openskp::model::{
        PAGE_USE_CAMERA, PAGE_USE_HIDDEN, PAGE_USE_HIDDEN_GEOMETRY, PAGE_USE_HIDDEN_LAYERS,
        PAGE_USE_HIDDEN_OBJECTS,
    };
    use openskp::Definition;

    /// The ID of the box in the pair, and of a pair at the root.
    const INNER: EntityId = 70;
    const OUTER: EntityId = 80;

    fn placement(id: EntityId, of: EntityId) -> openskp::Instance {
        openskp::Instance {
            id: Some(id),
            ref_idx: Some(of),
            ..Default::default()
        }
    }

    /// Two copies of a pair that holds one box, and a picture. The instances are a pair, its box,
    /// the other pair, and its box.
    fn model(pages: Vec<Page>) -> SkpModel {
        let mut model = SkpModel::default();
        let mut boxed = shape(&corners([0.0; 3], [1.0; 3]), &box_faces(0));
        boxed.id = 1;
        let pair = Definition {
            id: 2,
            instances: vec![placement(INNER, 1)],
            ..Definition::default()
        };
        let picture = Definition {
            id: 3,
            is_image: true,
            ..Definition::default()
        };
        for definition in [boxed, pair, picture] {
            model.definitions.insert(definition.id, definition);
        }
        model.root_mut().instances = vec![
            placement(OUTER, 2),
            placement(OUTER + 1, 2),
            placement(OUTER + 2, 3),
        ];
        model.pages = pages;
        model
    }

    fn read_with(model: &SkpModel, limits: &Limits) -> Result<Document, Error> {
        crate::map::document(model, limits, &Options::default())
    }

    fn document(model: &SkpModel) -> Document {
        read_with(model, &Limits::default()).unwrap()
    }

    /// The first scene of a model with this one.
    fn scene(page: Page) -> Scene {
        document(&model(vec![page])).scenes.remove(0)
    }

    /// A view from the front, with an up direction that leans back.
    fn page(name: &str) -> Page {
        Page {
            name: name.into(),
            eye: Some([0.0, -10.0, 0.0]),
            target: Some([0.0; 3]),
            up: Some([0.0, 3.0, 3.0]),
            capture_flags: Some(PAGE_USE_CAMERA),
            ..Page::default()
        }
    }

    fn hiding(flags: u32, ids: &[EntityId]) -> Scene {
        scene(Page {
            hidden_entity_ids: ids.to_vec(),
            capture_flags: Some(flags),
            ..page("Hiding")
        })
    }

    #[test]
    fn a_model_without_scenes_or_a_camera_has_none() {
        let doc = document(&model(Vec::new()));
        assert_eq!((doc.scenes, doc.view), (Vec::new(), None));
        assert_eq!(doc.left_out.scenes, 0);
    }

    #[test]
    fn scenes_keep_their_order_and_the_selected_one_is_marked() {
        let mut second = page("Above");
        second.selected = true;
        let doc = document(&model(vec![page("Front"), second]));
        let found: Vec<_> = doc
            .scenes
            .iter()
            .map(|scene| (scene.name.as_str(), scene.shown))
            .collect();
        assert_eq!(found, [("Front", false), ("Above", true)]);
        assert_eq!(doc.left_out.scenes, 0);
        let expected = View {
            eye: [0.0, -10.0 * MM_PER_INCH, 0.0],
            target: [0.0; 3],
            up: [0.0, 0.0, 1.0],
            projection: Projection::Perspective {
                field_of_view: 35.0,
            },
        };
        assert_eq!(doc.scenes[0].view, Some(expected));
        assert_eq!(doc.view, None);
    }

    #[test]
    fn a_parallel_view_has_its_height_in_millimeters() {
        let found = scene(Page {
            parallel: true,
            ortho_height: 4.0,
            ..page("Plan")
        });
        let height = 4.0 * MM_PER_INCH;
        assert_eq!(
            found.view.unwrap().projection,
            Projection::Parallel { height }
        );
    }

    #[test]
    fn the_view_the_file_was_saved_with_is_returned() {
        let mut model = model(Vec::new());
        let camera = ViewCamera {
            eye: [10.0, 0.0, 0.0],
            ..ViewCamera::default()
        };
        model.camera = Some(camera);
        let view = document(&model).view.unwrap();
        assert_eq!(view.eye, [10.0 * MM_PER_INCH, 0.0, 0.0]);
        assert_eq!(view.up, [0.0, 0.0, 1.0]);
        model.camera = Some(ViewCamera {
            eye: camera.target,
            ..camera
        });
        assert_eq!(document(&model).view, None);
    }

    #[test]
    fn a_camera_that_is_no_view_gives_none_and_the_scene_stays() {
        type Change = fn(&mut Page);
        let changes: [(&str, Change); 17] = [
            ("not saved", |page| page.capture_flags = Some(0)),
            ("no eye", |page| page.eye = None),
            ("no target", |page| page.target = None),
            ("no up", |page| page.up = None),
            ("eye on target", |page| page.eye = page.target),
            ("eye on a far target, but for rounding", |page| {
                page.eye = Some([1e6, 0.0, 0.0]);
                page.target = Some([1e6 + 2e-10, 0.0, 0.0]);
            }),
            ("up along the view", |page| page.up = Some([0.0, 5.0, 0.0])),
            ("up against the view", |page| {
                page.up = Some([0.0, -5.0, 1e-9])
            }),
            ("no direction up", |page| page.up = Some([0.0; 3])),
            ("eye not finite", |page| {
                page.eye = Some([f64::NAN, 0.0, 1.0])
            }),
            ("target not finite", |page| {
                page.target = Some([0.0, f64::INFINITY, 0.0])
            }),
            ("target not finite in millimeters", |page| {
                page.target = Some([f64::MAX, 0.0, 0.0])
            }),
            ("up not finite", |page| {
                page.up = Some([0.0, f64::NAN, 1.0])
            }),
            ("angle not finite", |page| page.fov = f64::NAN),
            ("no angle", |page| page.fov = 0.0),
            ("half a turn", |page| page.fov = 180.0),
            ("no height", |page| page.parallel = true),
        ];
        for (why, change) in changes {
            let mut page = page("Kept");
            change(&mut page);
            let found = scene(page);
            assert_eq!((found.name.as_str(), found.view), ("Kept", None), "{why}");
        }
        for ortho_height in [-1.0, f64::NAN, f64::INFINITY] {
            let page = Page {
                parallel: true,
                ortho_height,
                ..page("")
            };
            assert_eq!(scene(page).view, None, "{ortho_height}");
        }
    }

    #[test]
    fn a_camera_counts_when_the_file_does_not_say_whether_it_is_saved() {
        let mut page = page("");
        page.capture_flags = None;
        assert!(scene(page).view.is_some());
    }

    #[test]
    fn a_direction_of_any_size_has_length_one() {
        for size in [1e-300, 1.0, 1e300] {
            assert_eq!(unit([0.0, 0.0, size]), Some([0.0, 0.0, 1.0]));
        }
        assert_eq!(unit([0.0; 3]), None);
        assert_eq!(unit([f64::NAN, 1.0, 1.0]), None);
    }

    #[test]
    fn hidden_tags_come_once_each_and_only_when_saved() {
        let tags = |flags: Option<u32>, names: &[&str]| {
            let page = Page {
                hidden_layers: names.iter().map(|name| name.to_string()).collect(),
                capture_flags: flags,
                ..page("")
            };
            scene(page).hidden_tags
        };
        let some = |names: &[&str]| {
            let names = names.iter().map(|name| name.to_string());
            Some(names.collect::<Vec<_>>())
        };
        let saved = Some(PAGE_USE_HIDDEN_LAYERS);
        assert_eq!(
            tags(saved, &["Notes", "Legs", "Notes"]),
            some(&["Notes", "Legs"])
        );
        assert_eq!(tags(saved, &[]), some(&[]));
        assert_eq!(tags(Some(PAGE_USE_CAMERA), &["Notes"]), None);
        assert_eq!(tags(None, &["Notes"]), some(&["Notes"]));
        assert_eq!(tags(None, &[]), None);
    }

    #[test]
    fn a_hidden_placement_is_found_and_a_nested_one_in_every_copy() {
        let hidden = |ids: &[EntityId]| {
            let scene = hiding(PAGE_USE_HIDDEN_OBJECTS, ids);
            (scene.hidden_instances.unwrap(), scene.hidden_elsewhere)
        };
        assert_eq!(hidden(&[OUTER + 1]), (vec![2], 0));
        assert_eq!(hidden(&[INNER]), (vec![1, 3], 0));
        assert_eq!(hidden(&[INNER, OUTER, INNER]), (vec![0, 1, 3], 0));
        assert_eq!(hidden(&[]), (vec![], 0));
        // A picture, something that is no placement, and no ID.
        assert_eq!(hidden(&[OUTER + 2, 999, 0, OUTER]), (vec![0], 3));
    }

    #[test]
    fn what_a_scene_hides_follows_what_it_saves() {
        let hidden = |flags| {
            let scene = hiding(flags, &[OUTER, 999]);
            (scene.hidden_instances, scene.hidden_elsewhere)
        };
        assert_eq!(hidden(PAGE_USE_CAMERA), (None, 0));
        assert_eq!(hidden(PAGE_USE_HIDDEN), (Some(vec![0]), 1));
        assert_eq!(hidden(PAGE_USE_HIDDEN_OBJECTS), (Some(vec![0]), 1));
        assert_eq!(hidden(PAGE_USE_HIDDEN_GEOMETRY), (None, 2));
    }

    #[test]
    fn an_id_that_two_placements_have_is_only_counted() {
        let mut model = model(vec![Page {
            hidden_entity_ids: vec![OUTER],
            ..Page::default()
        }]);
        model.root_mut().instances[1].id = Some(OUTER);
        let scene = &document(&model).scenes[0];
        assert_eq!(scene.hidden_instances, Some(Vec::new()));
        assert_eq!(scene.hidden_elsewhere, 1);
    }

    #[test]
    fn hidden_instances_past_the_bound_are_only_counted() {
        let model = model(vec![Page {
            hidden_entity_ids: vec![OUTER, INNER, OUTER + 1],
            ..Page::default()
        }]);
        let mut hidden = Hidden::new(&model);
        hidden.placed(&model.root().instances[0], 0);
        let inner = &model.definitions[&2].instances[0];
        hidden.placed(inner, 1);
        hidden.placed(inner, 3);
        hidden.placed(&model.root().instances[1], 2);
        let mut left = 2;
        let found = hides(&model.pages[0], &hidden, &mut left);
        assert_eq!(found, (Some(vec![0, 2]), 1));
        assert_eq!(left, 0);
    }

    #[test]
    fn the_names_of_scenes_and_their_tags_count_toward_the_limit() {
        let page = Page {
            hidden_layers: vec!["12345".into()],
            capture_flags: None,
            ..page("1234567890")
        };
        let model = model(vec![page]);
        let limited = |max_name_bytes| {
            let limits = Limits {
                max_name_bytes,
                ..Limits::default()
            };
            read_with(&model, &limits)
        };
        assert!(limited(15).is_ok());
        for limit in [9, 14] {
            assert!(matches!(limited(limit), Err(Error::TooComplex { .. })));
        }
    }

    #[test]
    fn scenes_past_the_bound_are_counted_as_left_out() {
        let doc = document(&model(vec![Page::default(); MOST_SCENES + 2]));
        assert_eq!(doc.scenes.len(), MOST_SCENES);
        let expected = LeftOut {
            pictures: 1,
            scenes: 2,
            ..LeftOut::default()
        };
        assert_eq!(doc.left_out, expected);
    }

    #[test]
    fn rigid_copies_keep_the_scenes_and_the_view() {
        let mut model = model(vec![Page {
            hidden_entity_ids: vec![INNER],
            ..page("Front")
        }]);
        model.pages[0].capture_flags = None;
        model.camera = Some(ViewCamera {
            eye: [10.0, 0.0, 0.0],
            ..ViewCamera::default()
        });
        // The second pair is twice as large, so its box becomes a part of its own.
        model.root_mut().instances[1].matrix =
            vec![2., 0., 0., 0., 2., 0., 0., 0., 2., 0., 0., 0., 1.];
        let doc = document(&model);
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        assert!(rigid.parts.len() > doc.parts.len());
        assert_eq!(rigid.scenes, doc.scenes);
        assert_eq!(rigid.scenes[0].hidden_instances, Some(vec![1, 3]));
        assert!(rigid.view.is_some());
        assert_eq!(rigid.view, doc.view);
    }
}
