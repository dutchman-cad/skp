//! Linear dimensions: the two points each one measures between, and where its line is drawn.

use openskp::Definition;

use crate::map::{cross, dot, millimeters, minus, Look, MM_PER_INCH};
use crate::rigid::{apply, direction, unit_of, Linear};
use crate::tags::Budget;
use crate::{Error, Point};

/// A linear dimension in a [`Part`](crate::Part), in the part's own millimeters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dimension {
    /// The two points it measures between.
    pub ends: [Point; 2],
    /// The direction its line is held to, at length one. `None` for a line that runs from one end
    /// to the other.
    pub along: Option<Point>,
    /// The measured length: how far apart the ends are, [`Dimension::along`] its direction if it
    /// has one. It is computed from the ends, as the file doesn't state it, and is not rounded.
    pub length: f64,
    /// How far its line is from the ends. `None` when that is not known, as in a copy that
    /// [`Document::with_rigid_placements`](crate::Document::with_rigid_placements) stretched more
    /// in one direction than in another, if the file gives only a distance.
    pub offset: Option<Offset>,
    /// What it shows.
    pub text: DimensionText,
    /// The paint on it, as RGBA. `None` for one without, which SketchUp shows in its usual color.
    pub color: Option<[u8; 4]>,
    /// The material that color is of, as its place in
    /// [`Document::materials`](crate::Document::materials).
    pub material: Option<usize>,
    /// The SketchUp tag (layer) of this dimension, if any.
    pub layer: Option<String>,
    /// Hidden in SketchUp, directly, through its tag, or through a folder its tag is in.
    pub hidden: bool,
}

/// What a [`Dimension`] shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum DimensionText {
    /// The measured length.
    #[default]
    Length,
    /// What someone typed in its place. It need not agree with [`Dimension::length`].
    Typed(String),
    /// OpenSKP doesn't read whether something was typed in files since SketchUp 2021.
    Unknown,
}

/// How far the line of a [`Dimension`] is from its ends, in millimeters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Offset {
    /// The way from the ends to the line.
    By(Point),
    /// Only the distance, for a line that runs from one end to the other. It is less than zero for
    /// the other side. We are not sure which side is which, so the file's number is given as it is.
    Distance(f64),
}

/// Where a dimension is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Place {
    ends: [Point; 2],
    along: Option<Point>,
    length: f64,
    offset: Option<Offset>,
}

/// Where a dimension is, or `None`, which is counted as left out, for one with an end that can't be
/// found, or with a line held to a direction we don't know: its length would be wrong.
///
/// OpenSKP keeps the frame of a dimension's plane in two fields whose meaning is not the same in
/// files from before SketchUp 2021, which `older` tells apart: see `Dimension::plane_x` and
/// `Dimension::normal` in its `model.rs`.
pub(crate) fn place(dimension: &openskp::Dimension, older: bool) -> Option<Place> {
    let ends = [millimeters(dimension.a?)?, millimeters(dimension.b?)?];
    let frame = (dimension.plane_x, dimension.normal);
    let (x, normal) = if older { frame } else { (frame.1, frame.0) };
    let along = match dimension.axis {
        0 => None,
        1 => Some(unit_of(x?)?),
        2 => Some(unit_of(cross(unit_of(normal?)?, unit_of(x?)?))?),
        _ => return None,
    };
    let offset = match dimension.offset_vector {
        Some(by) => millimeters(by).map(Offset::By),
        None => {
            let distance = dimension.offset * MM_PER_INCH;
            distance.is_finite().then_some(Offset::Distance(distance))
        }
    };
    Some(Place {
        ends,
        along,
        length: length(ends, along)?,
        offset,
    })
}

/// How far apart two points are, in this direction if there is one. `None` when that is too large
/// to be a number.
fn length([a, b]: [Point; 2], along: Option<Point>) -> Option<f64> {
    let between = minus(b, a);
    let length = match along {
        Some(along) => dot(between, along).abs(),
        None => {
            let [x, y, z] = between;
            x.hypot(y).hypot(z)
        }
    };
    length.is_finite().then_some(length)
}

pub(crate) fn read(
    definition: &Definition,
    look: &Look,
    budget: &mut Budget,
) -> Result<Vec<Dimension>, Error> {
    let mut out = Vec::new();
    for dimension in &definition.dimensions {
        let Some(place) = place(dimension, look.older) else {
            continue;
        };
        let text = match budget.stated(&dimension.text)? {
            Some(typed) => DimensionText::Typed(typed),
            None if look.older => DimensionText::Length,
            None => DimensionText::Unknown,
        };
        let (layer, hidden) = look.tags.drawn(&dimension.layer, dimension.hidden, budget)?;
        let paint = look.paint(dimension.material_id);
        out.push(Dimension {
            ends: place.ends,
            along: place.along,
            length: place.length,
            offset: place.offset,
            text,
            color: paint.map(|paint| paint.color),
            material: paint.map(|paint| paint.material),
            layer,
            hidden,
        });
    }
    Ok(out)
}

impl Dimension {
    /// Applies a scale to it, which is `alike` in every direction if that is given, and measures it
    /// again. `None` when something ends up too large to be a number.
    pub(crate) fn rescale(&mut self, scale: &Linear, alike: Option<f64>) -> Option<()> {
        let finite = |point: Point| point.iter().all(|value| value.is_finite()).then_some(point);
        let [a, b] = self.ends;
        self.ends = [finite(apply(scale, a))?, finite(apply(scale, b))?];
        if let Some(along) = self.along {
            self.along = Some(direction(scale, along)?);
        }
        self.length = length(self.ends, self.along)?;
        self.offset = match self.offset {
            Some(Offset::By(by)) => Some(Offset::By(finite(apply(scale, by))?)),
            Some(Offset::Distance(distance)) => match alike {
                Some(times) => {
                    let distance = distance * times;
                    Some(Offset::Distance(distance.is_finite().then_some(distance)?))
                }
                None => None,
            },
            None => None,
        };
        Some(())
    }

    /// About how much memory it takes.
    pub(crate) fn bytes(&self) -> usize {
        let typed = match &self.text {
            DimensionText::Typed(typed) => typed.len(),
            DimensionText::Length | DimensionText::Unknown => 0,
        };
        size_of::<Dimension>() + typed + self.layer.as_ref().map_or(0, String::len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, Limits, Options};
    use openskp::SkpModel;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    /// Between two points 3 inches apart along x and 4 along z, in a plane that looks along -y,
    /// with its line held as `axis` says. This is how OpenSKP gives one of a packed file.
    fn slanted(axis: u32) -> openskp::Dimension {
        openskp::Dimension {
            a: Some([0.0; 3]),
            b: Some([3.0, 0.0, 4.0]),
            offset: 2.0,
            plane_x: Some([0.0, -1.0, 0.0]),
            normal: Some([1.0, 0.0, 0.0]),
            axis,
            ..Default::default()
        }
    }

    fn document(dimensions: Vec<openskp::Dimension>, matrix: [f64; 9]) -> Document {
        versioned("{25.0.575}", dimensions, matrix)
    }

    fn versioned(
        version: &str,
        dimensions: Vec<openskp::Dimension>,
        matrix: [f64; 9],
    ) -> Document {
        let mut model = SkpModel::default();
        model.version = version.into();
        let definition = Definition {
            id: 1,
            dimensions,
            ..Default::default()
        };
        model.definitions.insert(1, definition);
        let moved = [0.0; 3];
        model.root_mut().instances = vec![openskp::Instance {
            ref_idx: Some(1),
            matrix: matrix.into_iter().chain(moved).collect(),
            ..Default::default()
        }];
        crate::map::document(&model, &Limits::default(), &Options::default()).unwrap()
    }

    const AS_IT_IS: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

    #[test]
    fn the_length_is_measured_along_the_line() {
        for (axis, along, length) in [
            (0, None, 127.0),
            (1, Some([1.0, 0.0, 0.0]), 76.2),
            (2, Some([0.0, 0.0, 1.0]), 101.6),
        ] {
            let newer = slanted(axis);
            let older = openskp::Dimension {
                plane_x: newer.normal,
                normal: newer.plane_x,
                ..newer.clone()
            };
            for (dimension, older) in [(newer, false), (older, true)] {
                let found = place(&dimension, older).unwrap();
                assert!(close(found.length, length), "{axis}: {found:?}");
                assert_eq!(found.along, along, "{axis}, {older}");
                assert_eq!(found.offset, Some(Offset::Distance(50.8)));
            }
        }
    }

    #[test]
    fn what_can_not_be_measured_counts_as_left_out() {
        let no_end = openskp::Dimension {
            b: None,
            ..slanted(0)
        };
        let far = openskp::Dimension {
            a: Some([f64::NAN, 0.0, 0.0]),
            ..slanted(0)
        };
        let vast = openskp::Dimension {
            a: Some([-6e306, 0.0, 0.0]),
            b: Some([6e306, 0.0, 0.0]),
            ..slanted(0)
        };
        let no_frame = openskp::Dimension {
            normal: None,
            ..slanted(1)
        };
        let no_direction = openskp::Dimension {
            normal: Some([0.0; 3]),
            ..slanted(2)
        };
        let lost = vec![no_end, far, vast, no_frame, no_direction, slanted(3)];
        let count = lost.len();
        let doc = document([lost, vec![slanted(0)]].concat(), AS_IT_IS);
        assert_eq!(doc.left_out.dimensions, count);
        assert_eq!(doc.parts[0].dimensions.len(), 1);
    }

    #[test]
    fn an_offset_that_is_not_a_number_is_not_known() {
        let mut dimension = slanted(0);
        dimension.offset = f64::INFINITY;
        assert_eq!(place(&dimension, false).unwrap().offset, None);
        dimension.offset_vector = Some([0.0, f64::NAN, 0.0]);
        assert_eq!(place(&dimension, false).unwrap().offset, None);
    }

    #[test]
    fn no_typed_text_is_certain_only_in_older_files() {
        let typed = openskp::Dimension {
            text: "about a foot".into(),
            ..slanted(0)
        };
        for (version, bare) in [
            ("{17.0.1}", DimensionText::Length),
            ("{25.0.575}", DimensionText::Unknown),
        ] {
            let doc = versioned(version, vec![slanted(0), typed.clone()], AS_IT_IS);
            let texts: Vec<_> = doc.parts[0].dimensions.iter().map(|d| &d.text).collect();
            let words = DimensionText::Typed("about a foot".into());
            assert_eq!(texts, [&bare, &words], "{version}");
        }
    }

    #[test]
    fn a_scaled_copy_is_measured_again() {
        let mut held = slanted(1);
        held.offset_vector = Some([0.0, 0.0, 2.0]);
        let both = vec![slanted(0), held];
        let twice = [2.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 2.0];
        let taller = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 3.0];
        for (matrix, free, held, distance, by) in [
            (twice, 254.0, 152.4, Some(Offset::Distance(101.6)), 101.6),
            (taller, 25.4 * 153_f64.sqrt(), 76.2, None, 152.4),
        ] {
            let doc = document(both.clone(), matrix);
            let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
            let [one, two] = rigid.parts[0].dimensions.as_slice() else {
                panic!("{:?}", rigid.parts[0].dimensions);
            };
            assert!(close(one.length, free) && close(two.length, held));
            assert_eq!(one.offset, distance);
            let Some(Offset::By([x, y, z])) = two.offset else {
                panic!("{:?}", two.offset);
            };
            assert!(x == 0.0 && y == 0.0 && close(z, by));
            assert_eq!(two.along, Some([1.0, 0.0, 0.0]));
        }
    }
}
