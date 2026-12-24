//! The materials a file lists: what they are called and how they look, without their pictures.

use openskp::SkpModel;

use crate::attributes::{self, AttributeSet};
use crate::tags::Budget;
use crate::Error;

/// A SketchUp material. [`Face::material`](crate::Face::material) and
/// [`Instance::material`](crate::Instance::material) say where it is used.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Material {
    /// As the file has it. SketchUp puts names like `<Oak>` or `[Oak]1` on its own materials.
    pub name: String,
    /// The base color as RGBA, the same as on what is painted with it. The last value is the
    /// opacity.
    pub color: [u8; 4],
    /// The opacity as the file has it, from 0 for clear to 1 for opaque. One that is not a number
    /// counts as 1.
    pub opacity: f64,
    /// It has a picture (a texture), which is not read. [`Material::color`] stands for it.
    pub picture: bool,
    /// Its attributes, if [`Options::attributes`](crate::Options::attributes) asks for them. OpenSKP
    /// doesn't read them in files since SketchUp 2021, so there are none then.
    pub attributes: Vec<AttributeSet>,
}

/// All materials in the order of the model, so that its numbers for them hold here too.
pub(crate) fn read(model: &SkpModel, budget: &mut Budget) -> Result<Vec<Material>, Error> {
    let materials = model.materials.iter().map(|material| {
        Ok(Material {
            name: budget.text(&material.name)?,
            color: color(material),
            opacity: opacity(material),
            picture: material.texture.is_some(),
            attributes: attributes::read(
                &material.attribute_dictionaries,
                &material.typed_attribute_dictionaries,
                budget,
            )?,
        })
    });
    materials.collect()
}

/// The color of a material. Its opacity is kept apart from the color in the file, and the color's
/// own fourth value means nothing to SketchUp.
pub(crate) fn color(material: &openskp::Material) -> [u8; 4] {
    let [red, green, blue, _] = material.color;
    let last = (opacity(material) * 255.0).round() as u8;
    [red, green, blue, last]
}

fn opacity(material: &openskp::Material) -> f64 {
    if material.transparency.is_nan() {
        return 1.0;
    }
    material.transparency.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::tests::{box_faces, corners, shape};
    use crate::{Limits, Options};

    fn material(name: &str, transparency: f64) -> openskp::Material {
        openskp::Material {
            name: name.into(),
            color: [1, 2, 3, 4],
            transparency,
            ..Default::default()
        }
    }

    #[test]
    fn an_opacity_is_always_a_number_from_0_to_1() {
        for (stated, opacity, last) in [
            (0.5, 0.5, 128),
            (-1.0, 0.0, 0),
            (7.0, 1.0, 255),
            (f64::NEG_INFINITY, 0.0, 0),
            (f64::NAN, 1.0, 255),
        ] {
            let mut model = SkpModel::default();
            model.materials.push(material("Oak", stated));
            let budget = &mut Budget::new(&Limits::default());
            let found = read(&model, budget).unwrap().remove(0);
            assert_eq!(found.opacity, opacity, "{stated}");
            assert_eq!(found.color, [1, 2, 3, last], "{stated}");
        }
    }

    #[test]
    fn names_count_toward_the_limit() {
        let mut model = SkpModel::default();
        model.materials = vec![material(&"x".repeat(60), 1.0); 2];
        let read = |max_name_bytes| {
            let limits = Limits {
                max_name_bytes,
                ..Limits::default()
            };
            crate::map::document(&model, &limits, &Options::default())
        };
        assert_eq!(read(120).unwrap().materials.len(), 2);
        assert!(matches!(read(119), Err(Error::TooComplex { .. })));
    }

    #[test]
    fn a_number_that_no_material_has_paints_nothing() {
        let mut model = SkpModel::default();
        let mut boxed = shape(&corners([0.0; 3], [1.0; 3]), &box_faces(0));
        for face in boxed.faces.values_mut() {
            face.material_id = Some(9);
        }
        boxed.id = 1;
        model.definitions.insert(1, boxed);
        model.root_mut().instances = vec![openskp::Instance {
            ref_idx: Some(1),
            material_id: Some(-1),
            ..Default::default()
        }];
        let doc = crate::map::document(&model, &Limits::default(), &Options::default()).unwrap();
        assert_eq!(
            (doc.instances[0].color, doc.instances[0].material),
            (None, None)
        );
        let mut faces = doc.parts[0].bodies[0].all_faces();
        assert!(faces.all(|face| face.color.is_none() && face.material.is_none()));
    }
}
