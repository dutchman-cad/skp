//! Guide points, guide lines, and section planes. None of them is part of the shape.

use openskp::{ConstructionLine, Definition, EntityId};

use crate::map::{millimeters, Look};
use crate::rigid::{apply, direction, normal, unit_of, Linear};
use crate::tags::Budget;
use crate::{Error, Point};

/// A guide in a [`Part`](crate::Part), in the part's own millimeters.
#[derive(Debug, Clone, PartialEq)]
pub struct Guide {
    pub shape: GuideShape,
    /// The SketchUp tag (layer) of this guide, if any.
    pub layer: Option<String>,
    /// Hidden in SketchUp, directly, through its tag, or through a folder its tag is in.
    pub hidden: bool,
}

/// What a [`Guide`] is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GuideShape {
    Point(Point),
    Line {
        /// A point on the line, which need not be between its ends.
        through: Point,
        /// The way the line runs, at length one.
        direction: Point,
        /// Where it starts and ends, the start first along the direction as a rule. `None` for a
        /// side on which it has no end.
        ends: [Option<Point>; 2],
    },
}

/// A section plane in a [`Part`](crate::Part), in the part's own millimeters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SectionPlane {
    /// The point of the plane that is nearest to the part's origin.
    pub point: Point,
    /// The direction the plane faces, at length one.
    pub normal: Point,
    pub name: Option<String>,
    /// The short sign SketchUp shows on the plane, such as `1`.
    pub symbol: Option<String>,
    /// Whether it is the one that cuts what is in its part. At most one of a part is. `None` when we
    /// don't know which one is, as for a file from before SketchUp 2021.
    pub active: Option<bool>,
    /// The scenes in which this plane is the one that cuts, as places in
    /// [`Document::scenes`](crate::Document::scenes) in rising order. [`Scene::section`] says of
    /// each scene whether there is such a plane, or whether that isn't known.
    ///
    /// [`Scene::section`]: crate::Scene::section
    pub scenes: Vec<usize>,
    /// The SketchUp tag (layer) of this plane, if any.
    pub layer: Option<String>,
    /// Hidden in SketchUp, directly, through its tag, or through a folder its tag is in. A hidden
    /// plane can still cut.
    pub hidden: bool,
}

/// A guide line, or `None`, which is counted as left out, for one with a number that is not finite,
/// or without a direction.
pub(crate) fn line(line: &ConstructionLine) -> Option<GuideShape> {
    let end = |end: Option<Point>| match end {
        Some(end) => millimeters(end).map(Some),
        None => Some(None),
    };
    Some(GuideShape::Line {
        through: millimeters(line.point)?,
        direction: unit_of(line.direction)?,
        ends: [end(line.start)?, end(line.end)?],
    })
}

/// The point and the normal of a section plane, or `None`, which is counted as left out, for one
/// that is no plane.
pub(crate) fn plane(plane: &openskp::SectionPlane) -> Option<(Point, Point)> {
    let [a, b, c, d] = plane.plane;
    let normal = unit_of([a, b, c])?;
    // How long the stated normal is. The plane is as much nearer than its last number says.
    let long = Some(a.hypot(b).hypot(c)).filter(|long| long.is_finite())?;
    let point = millimeters(normal.map(|value| value * (-d / long)))?;
    Some((point, normal))
}

pub(crate) fn read_guides(
    definition: &Definition,
    look: &Look,
    budget: &mut Budget,
) -> Result<Vec<Guide>, Error> {
    let points = definition.construction_points.iter().map(|point| {
        let shape = millimeters(point.position).map(GuideShape::Point);
        (shape, &point.layer, point.hidden)
    });
    let lines = definition.construction_lines.iter();
    let lines = lines.map(|guide| (line(guide), &guide.layer, guide.hidden));
    let mut out = Vec::new();
    for (shape, layer, hidden) in points.chain(lines) {
        let Some(shape) = shape else {
            continue;
        };
        let (layer, hidden) = look.tags.drawn(layer, hidden, budget)?;
        out.push(Guide {
            shape,
            layer,
            hidden,
        });
    }
    Ok(out)
}

pub(crate) fn read_planes(
    definition: &Definition,
    look: &Look,
    budget: &mut Budget,
) -> Result<Vec<SectionPlane>, Error> {
    let active = active(definition, look.older);
    let mut out = Vec::new();
    for section in &definition.section_planes {
        let Some((point, normal)) = plane(section) else {
            continue;
        };
        let (layer, hidden) = look.tags.drawn(&section.layer, section.hidden, budget)?;
        out.push(SectionPlane {
            point,
            normal,
            name: budget.stated(&section.name)?,
            symbol: budget.stated(&section.label)?,
            active: active.map(|active| active.is_some() && section.id == active),
            // Set later, when the scenes are read.
            scenes: Vec::new(),
            layer,
            hidden,
        });
    }
    Ok(out)
}

/// The number of the plane that cuts, if one does. `None` when that is not known: OpenSKP doesn't
/// read it from older files, and a number that not exactly one plane has says nothing.
fn active(definition: &Definition, older: bool) -> Option<Option<EntityId>> {
    let Some(active) = definition.active_section_plane_id else {
        return (!older).then_some(None);
    };
    let planes = definition.section_planes.iter();
    let named = planes.filter(|plane| plane.id == Some(active));
    (named.count() == 1).then_some(Some(active))
}

/// How many guides and how many section planes of the definition can't be returned.
pub(crate) fn lost(definition: &Definition) -> (usize, usize) {
    let points = definition.construction_points.iter();
    let points = points.filter(|point| millimeters(point.position).is_none());
    let lines = definition.construction_lines.iter();
    let lines = lines.filter(|guide| line(guide).is_none());
    let planes = definition.section_planes.iter();
    let planes = planes.filter(|section| plane(section).is_none());
    (points.count() + lines.count(), planes.count())
}

/// How many guides and section planes of the definition are returned.
pub(crate) fn returned(definition: &Definition) -> usize {
    let guides = definition.construction_points.len() + definition.construction_lines.len();
    let (lost_guides, lost_planes) = lost(definition);
    guides + definition.section_planes.len() - lost_guides - lost_planes
}

fn finite(point: Point) -> Option<Point> {
    point.iter().all(|value| value.is_finite()).then_some(point)
}

impl Guide {
    /// Applies a scale to it. `None` when something ends up too large to be a number.
    pub(crate) fn rescale(&mut self, scale: &Linear) -> Option<()> {
        match &mut self.shape {
            GuideShape::Point(point) => *point = finite(apply(scale, *point))?,
            GuideShape::Line {
                through,
                direction: way,
                ends,
            } => {
                *through = finite(apply(scale, *through))?;
                *way = direction(scale, *way)?;
                for end in ends.iter_mut().flatten() {
                    *end = finite(apply(scale, *end))?;
                }
            }
        }
        Some(())
    }

    /// About how much memory it takes.
    pub(crate) fn bytes(&self) -> usize {
        size_of::<Guide>() + self.layer.as_ref().map_or(0, String::len)
    }
}

impl SectionPlane {
    /// Applies a scale to it. `None` when something ends up too large to be a number.
    pub(crate) fn rescale(&mut self, scale: &Linear) -> Option<()> {
        let moved = finite(apply(scale, self.point))?;
        self.normal = normal(scale, self.normal)?;
        // The nearest point to the origin is another one when the scale is not alike.
        let [a, b, c] = self.normal;
        let [x, y, z] = moved;
        let away = a * x + b * y + c * z;
        self.point = finite(self.normal.map(|value| value * away))?;
        Some(())
    }

    /// About how much memory it takes.
    pub(crate) fn bytes(&self) -> usize {
        let texts = [&self.name, &self.symbol, &self.layer]
            .into_iter()
            .flatten();
        let scenes = size_of_val(self.scenes.as_slice());
        size_of::<SectionPlane>() + scenes + texts.map(String::len).sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, Limits, Options, Part};
    use openskp::{ConstructionPoint, SkpModel};

    fn near(a: Point, b: Point) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    /// The definition placed at `scale` along each axis, in a file with this version.
    fn placed(mut definition: Definition, scale: [f64; 3], version: &str) -> Document {
        let mut model = SkpModel::default();
        model.version = version.into();
        definition.id = 1;
        model.definitions.insert(1, definition);
        let [x, y, z] = scale;
        model.root_mut().instances = vec![openskp::Instance {
            ref_idx: Some(1),
            matrix: vec![x, 0.0, 0.0, 0.0, y, 0.0, 0.0, 0.0, z, 0.0, 0.0, 0.0],
            ..Default::default()
        }];
        crate::map::document(&model, &Limits::default(), &Options::default()).unwrap()
    }

    fn rigid(doc: &Document) -> Part {
        let mut rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        rigid.parts.remove(0)
    }

    const NEW: &str = "{25.0.575}";

    fn guide(direction: Point, start: Option<Point>, end: Option<Point>) -> ConstructionLine {
        ConstructionLine {
            point: [1.0, 0.0, 0.0],
            direction,
            start,
            end,
            ..Default::default()
        }
    }

    #[test]
    fn guides_come_as_points_and_lines_and_scale_with_their_part() {
        let definition = Definition {
            construction_points: vec![ConstructionPoint {
                position: [0.0, 0.0, 2.0],
                hidden: true,
                ..Default::default()
            }],
            construction_lines: vec![
                guide([0.0, 3.0, 4.0], None, None),
                guide(
                    [1.0, 0.0, 0.0],
                    Some([1.0, 0.0, 0.0]),
                    Some([2.0, 0.0, 0.0]),
                ),
            ],
            ..Default::default()
        };
        let doc = placed(definition, [1.0, 4.0, 1.0], NEW);
        assert_eq!(doc.left_out.guides, 0);
        let part = rigid(&doc);
        for (part, way) in [
            (&doc.parts[0], [0.0, 0.6, 0.8]),
            (&part, [0.0, 12.0 / 160_f64.sqrt(), 4.0 / 160_f64.sqrt()]),
        ] {
            let [point, endless, short] = part.guides.as_slice() else {
                panic!("{:?}", part.guides);
            };
            assert_eq!(point.shape, GuideShape::Point([0.0, 0.0, 50.8]));
            assert!(point.hidden && !endless.hidden);
            let GuideShape::Line {
                through,
                direction,
                ends,
            } = endless.shape
            else {
                panic!("{endless:?}");
            };
            assert_eq!((through, ends), ([25.4, 0.0, 0.0], [None, None]));
            assert!(near(direction, way), "{direction:?}");
            let GuideShape::Line { ends, .. } = short.shape else {
                panic!("{short:?}");
            };
            assert_eq!(ends, [Some([25.4, 0.0, 0.0]), Some([50.8, 0.0, 0.0])]);
        }
    }

    #[test]
    fn guides_and_planes_with_no_place_count_as_left_out() {
        let nowhere = [f64::NAN, 0.0, 0.0];
        let along = [1.0, 0.0, 0.0];
        let section = |plane| openskp::SectionPlane {
            plane,
            ..Default::default()
        };
        let definition = Definition {
            construction_points: vec![ConstructionPoint {
                position: nowhere,
                ..Default::default()
            }],
            construction_lines: vec![
                guide([0.0; 3], None, None),
                guide(nowhere, None, None),
                guide(along, Some(nowhere), None),
                guide(along, None, Some([f64::INFINITY; 3])),
                guide(along, None, None),
            ],
            section_planes: vec![
                section([0.0, 0.0, 0.0, 1.0]),
                section([0.0, 0.0, f64::NAN, 1.0]),
                section([0.0, 0.0, 1.0, f64::INFINITY]),
                section([f64::MAX, f64::MAX, 0.0, 1.0]),
                section([0.0, 0.0, 1.0, 1.0]),
            ],
            ..Default::default()
        };
        assert_eq!(returned(&definition), 2);
        let doc = placed(definition, [1.0; 3], NEW);
        assert_eq!((doc.left_out.guides, doc.left_out.section_planes), (5, 4));
        let part = &doc.parts[0];
        assert_eq!((part.guides.len(), part.section_planes.len()), (1, 1));
    }

    #[test]
    fn a_section_plane_stays_a_plane_of_the_scaled_part() {
        // Through (1, 0, 0) and (0, 0, 1), with a normal that is not of length one.
        let definition = Definition {
            section_planes: vec![openskp::SectionPlane {
                plane: [2.0, 0.0, 2.0, -2.0],
                name: "Front".into(),
                label: "1".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let doc = placed(definition, [3.0, 1.0, 1.0], NEW);
        let part = rigid(&doc);
        for (part, on) in [(&doc.parts[0], 25.4), (&part, 76.2)] {
            let plane = &part.section_planes[0];
            assert_eq!(plane.name.as_deref(), Some("Front"));
            assert_eq!(plane.symbol.as_deref(), Some("1"));
            let [a, b, c] = plane.normal;
            assert!(((a * a + b * b + c * c).sqrt() - 1.0).abs() < 1e-9);
            let off = |[x, y, z]: Point| {
                let [p, q, r] = plane.point;
                a * (x - p) + b * (y - q) + c * (z - r)
            };
            assert!(off([on, 0.0, 0.0]).abs() < 1e-9, "{plane:?}");
            assert!(off([0.0, 5.0, 25.4]).abs() < 1e-9, "{plane:?}");
            // The nearest point is straight along the normal.
            let away = off([0.0; 3]);
            assert!(near(plane.point, plane.normal.map(|value| value * -away)));
        }
    }

    #[test]
    fn the_active_plane_is_named_only_when_it_is_certain() {
        let found = |ids: &[Option<EntityId>], active, version| -> Vec<Option<bool>> {
            let planes = ids.iter().map(|&id| openskp::SectionPlane {
                id,
                ..Default::default()
            });
            let definition = Definition {
                section_planes: planes.collect(),
                active_section_plane_id: active,
                ..Default::default()
            };
            let doc = placed(definition, [1.0; 3], version);
            let planes = doc.parts[0].section_planes.iter();
            planes.map(|plane| plane.active).collect()
        };
        let ids = [Some(7), None, Some(8)];
        let (yes, no) = (Some(true), Some(false));
        assert_eq!(found(&ids, Some(8), NEW), [no, no, yes]);
        assert_eq!(found(&ids, None, NEW), [no, no, no]);
        // It leads nowhere, or to two of them, or is not read.
        assert_eq!(found(&ids, Some(9), NEW), [None; 3]);
        assert_eq!(found(&[Some(7); 2], Some(7), NEW), [None; 2]);
        assert_eq!(found(&ids, None, "{17.0.1}"), [None; 3]);
    }
}
