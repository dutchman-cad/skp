//! Texts and labels: their words, the point they are about, and where they are shown.

use openskp::{Definition, TextEntity};

use crate::map::{millimeters, Look};
use crate::rigid::{apply, Linear};
use crate::tags::Budget;
use crate::{Error, Point};

/// A text or label in a [`Part`](crate::Part), in the part's own millimeters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Note {
    /// The words, as typed.
    pub text: String,
    /// The point it is about, which its leader line runs to. `None` for a text that is fixed to the
    /// screen. The file can also say which corner or face that point is on, and we do not.
    pub at: Option<Point>,
    /// Where the words are. `None` when the file doesn't say it in a way we are sure of.
    pub label: Option<Label>,
    /// Whether a line is drawn from the words to [`Note::at`].
    pub leader: bool,
    /// The paint on the words and the line, as RGBA. `None` for one without, which SketchUp shows
    /// in its usual color.
    pub color: Option<[u8; 4]>,
    /// The material that color is of, as its place in
    /// [`Document::materials`](crate::Document::materials).
    pub material: Option<usize>,
    /// The SketchUp tag (layer) of this text, if any.
    pub layer: Option<String>,
    /// Hidden in SketchUp, directly, through its tag, or through a folder its tag is in.
    pub hidden: bool,
}

/// Where the words of a [`Note`] are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Label {
    /// At this point of the part.
    At(Point),
    /// This far to the right of [`Note::at`] and up from it, in millimeters, as seen on the screen
    /// in the view the file was saved with. A copy at another scale keeps the distance.
    View([f64; 2]),
    /// At this place on the screen, in fractions of its width and height, as the file has them.
    Screen([f64; 2]),
}

type Place = (Option<Point>, Option<Label>);

/// The point a text is about and where its words are. `None` for one that is neither on the screen
/// nor about a point that can be found, which is counted as left out.
///
/// A text without a leader line can be either kind. In OpenSKP's sample files of both formats, one
/// that is fixed to the screen has a place there and no point, or zeros for it, and one that isn't
/// has zeros for its place on the screen. One with zeros there and no point at all can be either: in
/// the corner of the screen, or about a point that was not found.
pub(crate) fn place(text: &TextEntity) -> Option<Place> {
    if text.leader_type == 0 {
        let nowhere = |point: Option<Point>| point.is_none_or(|point| point == [0.0; 3]);
        let bare = nowhere(text.point) && nowhere(text.leader);
        let on = text.screen_position;
        if let Some(on) = on.filter(|&on| on != [0.0; 2] || bare) {
            let lost = on == [0.0; 2] && text.point.is_none();
            let sound = !lost && on.iter().all(|value| value.is_finite());
            return sound.then_some((None, Some(Label::Screen(on))));
        }
    }
    let at = millimeters(text.point?)?;
    let label = text.leader.and_then(millimeters);
    let label = label.and_then(|[x, y, z]| match text.leader_type {
        1 => Some(Label::View([x, y])),
        2 => {
            let [a, b, c] = at;
            let end = [a + x, b + y, c + z];
            let sound = end.iter().all(|value| value.is_finite());
            sound.then_some(Label::At(end))
        }
        _ => None,
    });
    Some((Some(at), label))
}

pub(crate) fn read(
    definition: &Definition,
    look: &Look,
    budget: &mut Budget,
) -> Result<Vec<Note>, Error> {
    let mut out = Vec::new();
    for text in &definition.texts {
        let Some((at, label)) = place(text) else {
            continue;
        };
        let (layer, hidden) = look.tags.drawn(&text.layer, text.hidden, budget)?;
        let paint = look.paint(text.material_id);
        out.push(Note {
            text: budget.text(&text.text)?,
            at,
            label,
            leader: at.is_some() && text.display_leader && text.leader_type != 0,
            color: paint.map(|paint| paint.color),
            material: paint.map(|paint| paint.material),
            layer,
            hidden,
        });
    }
    Ok(out)
}

impl Note {
    /// Applies a scale to it. `None` when a point ends up too large to be a number.
    pub(crate) fn rescale(&mut self, scale: &Linear) -> Option<()> {
        let words = match &mut self.label {
            Some(Label::At(point)) => Some(point),
            _ => None,
        };
        for point in self.at.iter_mut().chain(words) {
            *point = apply(scale, *point);
            if !point.iter().all(|value| value.is_finite()) {
                return None;
            }
        }
        Some(())
    }

    /// About how much memory it takes.
    pub(crate) fn bytes(&self) -> usize {
        size_of::<Note>() + self.text.len() + self.layer.as_ref().map_or(0, String::len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::tests::{box_faces, corners, shape};
    use crate::{Document, Limits, Options};
    use openskp::SkpModel;

    /// A label ten inches above a point one inch along x.
    fn label() -> TextEntity {
        TextEntity {
            text: "Drill here".into(),
            point: Some([1.0, 0.0, 0.0]),
            leader: Some([0.0, 0.0, 10.0]),
            ..Default::default()
        }
    }

    /// A box with these texts in it, placed at each of these scales.
    fn placed(texts: Vec<TextEntity>, scales: &[f64], limits: &Limits) -> Result<Document, Error> {
        let mut model = SkpModel::default();
        model.layers.push(openskp::Layer {
            name: "Notes".into(),
            hidden: true,
            ..Default::default()
        });
        let mut boxed = shape(&corners([0.0; 3], [1.0; 3]), &box_faces(0));
        (boxed.id, boxed.texts) = (1, texts);
        model.definitions.insert(1, boxed);
        for &scale in scales {
            model.root_mut().instances.push(openskp::Instance {
                ref_idx: Some(1),
                matrix: vec![
                    1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, scale,
                ],
                ..Default::default()
            });
        }
        crate::map::document(&model, limits, &Options::default())
    }

    #[test]
    fn a_label_comes_with_its_words_and_both_places() {
        let hidden = TextEntity {
            layer: "Notes".into(),
            ..label()
        };
        let doc = placed(vec![label(), hidden], &[1.0, 2.0], &Limits::default()).unwrap();
        assert_eq!((doc.parts.len(), doc.left_out.texts), (1, 0));
        let [shown, hidden] = doc.parts[0].notes.as_slice() else {
            panic!("{:?}", doc.parts[0].notes);
        };
        assert_eq!(shown.text, "Drill here");
        assert_eq!(shown.at, Some([25.4, 0.0, 0.0]));
        assert_eq!(shown.label, Some(Label::At([25.4, 0.0, 254.0])));
        assert!(shown.leader && !shown.hidden && shown.layer.is_none());
        assert_eq!(
            (hidden.layer.as_deref(), hidden.hidden),
            (Some("Notes"), true)
        );

        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        let larger = &rigid.parts[rigid.instances[1].part].notes[0];
        assert_eq!(larger.at, Some([50.8, 0.0, 0.0]));
        assert_eq!(larger.label, Some(Label::At([50.8, 0.0, 508.0])));
    }

    #[test]
    fn a_text_is_on_the_screen_only_when_it_says_where() {
        let without_line = |point, leader, on| {
            place(&TextEntity {
                leader_type: 0,
                point,
                leader,
                screen_position: Some(on),
                ..label()
            })
        };
        let zero = Some([0.0; 3]);
        let on = |x, y| Some((None, Some(Label::Screen([x, y]))));
        assert_eq!(without_line(None, zero, [0.25, 0.75]), on(0.25, 0.75));
        assert_eq!(without_line(zero, zero, [0.25, 0.75]), on(0.25, 0.75));
        assert_eq!(without_line(zero, zero, [0.0; 2]), on(0.0, 0.0));
        assert_eq!(without_line(None, zero, [f64::NAN, 0.0]), None);
        // In the corner of the screen, or about something that was not found.
        assert_eq!(without_line(None, zero, [0.0; 2]), None);
        let near = Some([1.0; 3]);
        let found = without_line(near, near, [0.0; 2]);
        assert_eq!(found, Some((Some([25.4; 3]), None)));
    }

    #[test]
    fn a_tag_or_a_paint_that_leads_nowhere_is_none() {
        let odd = TextEntity {
            layer: "99".into(),
            material_id: Some(7),
            ..label()
        };
        let hidden = TextEntity {
            hidden: true,
            ..odd.clone()
        };
        let doc = placed(vec![label(), odd, hidden], &[1.0; 3], &Limits::default()).unwrap();
        // Once per part, however often it is placed.
        assert_eq!((doc.unnamed_drawn_tags, doc.unnamed_tags), (2, 0));
        let notes = &doc.parts[0].notes;
        assert!(notes.iter().all(|note| note.layer.is_none()));
        assert!(notes
            .iter()
            .all(|note| (note.color, note.material) == (None, None)));
        assert_eq!([0, 1, 2].map(|at| notes[at].hidden), [false, false, true]);
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        assert_eq!(rigid.unnamed_drawn_tags, 2);
    }

    #[test]
    fn a_label_placed_in_the_view_stays_as_far_away() {
        let text = TextEntity {
            leader_type: 1,
            leader: Some([1.0, -2.0, 0.0]),
            ..label()
        };
        let doc = placed(vec![text], &[3.0], &Limits::default()).unwrap();
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        for doc in [&doc, &rigid] {
            let label = doc.parts[0].notes[0].label;
            assert_eq!(label, Some(Label::View([25.4, -50.8])));
        }
    }

    #[test]
    fn a_text_about_nothing_that_can_be_found_counts_as_left_out() {
        let lost = TextEntity {
            point: None,
            ..label()
        };
        let far = TextEntity {
            point: Some([0.0, f64::INFINITY, 0.0]),
            ..label()
        };
        let no_words_place = TextEntity {
            leader: Some([f64::NAN; 3]),
            ..label()
        };
        let texts = vec![lost, far, no_words_place];
        let doc = placed(texts, &[1.0], &Limits::default()).unwrap();
        assert_eq!(doc.left_out.texts, 2);
        assert_eq!(doc.parts[0].notes.len(), 1);
        assert_eq!(doc.parts[0].notes[0].label, None);
    }

    #[test]
    fn words_count_toward_the_limits() {
        let long = TextEntity {
            text: "x".repeat(10_000),
            ..label()
        };
        let limited = |max_name_bytes| {
            let limits = Limits {
                max_name_bytes,
                ..Limits::default()
            };
            // Per part, so many copies take no more.
            placed(vec![long.clone()], &[1.0; 50], &limits)
        };
        assert!(limited(10_000).is_ok());
        assert!(matches!(limited(9_999), Err(Error::TooComplex { .. })));

        let scales: Vec<f64> = (1..30).map(f64::from).collect();
        let doc = placed(vec![long.clone()], &scales, &Limits::default()).unwrap();
        let limits = Limits {
            max_copied_bytes: 200_000,
            ..Limits::default()
        };
        assert!(doc.with_rigid_placements(&Limits::default()).is_ok());
        assert!(doc.with_rigid_placements(&limits).is_err());
    }

    #[test]
    fn a_scale_that_takes_a_label_past_any_number_is_refused() {
        let far = TextEntity {
            point: Some([1e306, 0.0, 0.0]),
            leader: None,
            ..label()
        };
        let doc = placed(vec![far], &[100.0], &Limits::default()).unwrap();
        assert!(doc.with_rigid_placements(&Limits::default()).is_err());
    }

    #[test]
    fn texts_beside_the_components_are_in_a_part_of_their_own() {
        let mut model = SkpModel::default();
        model.root_mut().texts = vec![label()];
        let doc = crate::map::document(&model, &Limits::default(), &Options::default()).unwrap();
        let part = &doc.parts[doc.root.unwrap()];
        assert_eq!((part.bodies.len(), part.notes.len()), (0, 1));
    }
}
