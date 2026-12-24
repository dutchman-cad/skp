//! What programs and people have attached to the model, its materials, components, and their
//! placements, as names and values.

use std::collections::HashMap;

use openskp::{AttributeValue, OrderedAttributeDict, ParsedAttrDictionaries, ParsedAttribute};

use crate::map::{millimeters, MM_PER_INCH};
use crate::tags::Budget;
use crate::{Error, Point};

/// How deep lists may nest. A list right in a set is one deep.
const MOST_NESTED: usize = 16;

/// Attributes under one name. SketchUp calls it an attribute dictionary.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AttributeSet {
    pub name: String,
    /// Each attribute with its name, sorted by name.
    pub values: Vec<(String, Value)>,
}

/// The value of an attribute in an [`AttributeSet`].
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Value {
    /// It is empty in the file, is of a kind we can't read, or has a number that is not finite.
    #[default]
    Nothing,
    Text(String),
    Whole(i64),
    Number(f64),
    /// A length in millimeters. A length that a program stored as a plain number or a text comes as
    /// that, in the unit of that program.
    Length(f64),
    Flag(bool),
    /// A color as RGBA. Only files from before SketchUp 2021 say that a value is one. In later files
    /// OpenSKP doesn't read colors, and one comes as [`Value::Nothing`].
    Color([u8; 4]),
    /// Seconds since the start of 1970, in UTC.
    Time(i64),
    /// A point in millimeters. The file doesn't say what it is measured from.
    Point(Point),
    /// A direction, as the file has it, at any length.
    Vector([f64; 3]),
    List(Vec<Value>),
}

/// The attributes of a thing, or none if they are not asked for. Each set and each value counts,
/// those in lists too, before it is copied.
///
/// OpenSKP gives a color as a whole number in `sets`. `typed` has the same values with their kinds,
/// for files from before SketchUp 2021 only, and tells the two apart.
pub(crate) fn read(
    sets: &ParsedAttrDictionaries,
    typed: &[OrderedAttributeDict],
    budget: &mut Budget,
) -> Result<Vec<AttributeSet>, Error> {
    let mut out = Vec::new();
    if !budget.attributes {
        return Ok(out);
    }
    // Of several with one name the last counts, here as in `sets`.
    let typed: HashMap<&str, &OrderedAttributeDict> =
        typed.iter().map(|set| (set.name.as_str(), set)).collect();
    for (name, values) in sets {
        budget.attribute()?;
        let entries = typed.get(name.as_str()).map(|set| set.entries.as_slice());
        let entries = entries.unwrap_or_default().iter();
        let kinds: HashMap<&str, &AttributeValue> = entries
            .map(|(name, value)| (name.as_str(), value))
            .collect();
        let mut set = AttributeSet {
            name: budget.text(name)?,
            values: Vec::new(),
        };
        for (name, value) in values {
            budget.attribute()?;
            let kind = kinds.get(name.as_str()).copied();
            let name = budget.text(name)?;
            set.values.push((name, read_value(value, kind, 0, budget)?));
        }
        out.push(set);
    }
    Ok(out)
}

/// One value that has been counted, inside this many lists. `kind` is the same value with its kind,
/// if that is known.
fn read_value(
    value: &ParsedAttribute,
    kind: Option<&AttributeValue>,
    depth: usize,
    budget: &mut Budget,
) -> Result<Value, Error> {
    let finite = |value: f64| Some(value).filter(|value| value.is_finite());
    let found = match value {
        ParsedAttribute::Null => None,
        ParsedAttribute::String(text) => Some(Value::Text(budget.text(text)?)),
        ParsedAttribute::Integer(whole) => Some(match kind {
            Some(AttributeValue::Color(color)) => Value::Color(*color),
            _ => Value::Whole(*whole),
        }),
        ParsedAttribute::Float(number) => finite(*number).map(Value::Number),
        ParsedAttribute::Length(inches) => finite(*inches * MM_PER_INCH).map(Value::Length),
        ParsedAttribute::Boolean(flag) => Some(Value::Flag(*flag)),
        ParsedAttribute::Time(seconds) => Some(Value::Time(*seconds)),
        ParsedAttribute::Point3d(point) => millimeters(*point).map(Value::Point),
        ParsedAttribute::Vector3d(vector) => {
            let sound = vector.iter().all(|value| value.is_finite());
            sound.then_some(Value::Vector(*vector))
        }
        ParsedAttribute::Array(items) => {
            if depth == MOST_NESTED {
                return Err(Error::TooComplex {
                    what: "levels of lists in an attribute",
                    limit: MOST_NESTED as u64,
                });
            }
            let kinds: &[AttributeValue] = match kind {
                Some(AttributeValue::Array(kinds)) => kinds,
                _ => &[],
            };
            let mut list = Vec::new();
            for (at, item) in items.iter().enumerate() {
                budget.attribute()?;
                list.push(read_value(item, kinds.get(at), depth + 1, budget)?);
            }
            Some(Value::List(list))
        }
    };
    Ok(found.unwrap_or_default())
}

impl AttributeSet {
    /// About how much memory it takes.
    pub(crate) fn bytes(&self) -> usize {
        let values = self.values.iter();
        let values = values.map(|(name, value)| size_of::<String>() + name.len() + value.bytes());
        size_of::<AttributeSet>() + self.name.len() + values.sum::<usize>()
    }
}

impl Value {
    fn bytes(&self) -> usize {
        let more = match self {
            Value::Text(text) => text.len(),
            Value::List(items) => items.iter().map(Value::bytes).sum(),
            _ => 0,
        };
        size_of::<Value>() + more
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, Limits, Options};
    use openskp::{Definition, SkpModel};

    fn sets(values: Vec<(&str, ParsedAttribute)>) -> ParsedAttrDictionaries {
        let values = values.into_iter();
        let values = values.map(|(name, value)| (name.to_owned(), value));
        [("Shop".to_owned(), values.collect())].into()
    }

    /// The attributes on a component and on two placements of it, one of them twice as wide.
    fn model(sets: &ParsedAttrDictionaries) -> SkpModel {
        let mut model = SkpModel::default();
        let definition = Definition {
            id: 1,
            parsed_dictionaries: sets.clone(),
            ..Default::default()
        };
        model.definitions.insert(1, definition);
        let placed = |x| openskp::Instance {
            ref_idx: Some(1),
            matrix: vec![x, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            attribute_dictionaries: sets.clone(),
            ..Default::default()
        };
        let root = model.root_mut();
        root.instances = vec![placed(1.0), placed(2.0)];
        root.parsed_dictionaries = sets.clone();
        model
    }

    fn read_all(sets: &ParsedAttrDictionaries, limits: &Limits) -> Result<Document, Error> {
        let options = Options {
            attributes: true,
            ..Options::default()
        };
        crate::map::document(&model(sets), limits, &options)
    }

    /// What the part and each placement have, when all have the same.
    fn only(doc: &Document) -> &[(String, Value)] {
        let [set] = doc.parts[0].attributes.as_slice() else {
            panic!("{:?}", doc.parts[0].attributes);
        };
        assert_eq!(set.name, "Shop");
        for instance in &doc.instances {
            assert_eq!(instance.attributes, doc.parts[0].attributes);
        }
        &set.values
    }

    #[test]
    fn every_kind_of_value_comes_with_its_name() {
        let kinds = vec![
            ("a", ParsedAttribute::String("Oak".into())),
            ("b", ParsedAttribute::Integer(-3)),
            ("c", ParsedAttribute::Float(0.5)),
            ("d", ParsedAttribute::Length(2.0)),
            ("e", ParsedAttribute::Boolean(true)),
            ("f", ParsedAttribute::Time(86_400)),
            ("g", ParsedAttribute::Point3d([0.0, 0.0, 1.0])),
            ("h", ParsedAttribute::Vector3d([0.0, 0.0, 2.0])),
            ("i", ParsedAttribute::Null),
            (
                "j",
                ParsedAttribute::Array(vec![
                    ParsedAttribute::Array(Vec::new()),
                    ParsedAttribute::Integer(1),
                ]),
            ),
        ];
        let doc = read_all(&sets(kinds), &Limits::default()).unwrap();
        let expected = [
            ("a", Value::Text("Oak".into())),
            ("b", Value::Whole(-3)),
            ("c", Value::Number(0.5)),
            ("d", Value::Length(50.8)),
            ("e", Value::Flag(true)),
            ("f", Value::Time(86_400)),
            ("g", Value::Point([0.0, 0.0, 25.4])),
            ("h", Value::Vector([0.0, 0.0, 2.0])),
            ("i", Value::Nothing),
            (
                "j",
                Value::List(vec![Value::List(Vec::new()), Value::Whole(1)]),
            ),
        ]
        .map(|(name, value)| (name.to_owned(), value));
        assert_eq!(only(&doc), expected);

        // A copy at another scale keeps them as they are.
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        assert_eq!(rigid.parts.len(), 2);
        assert_eq!(only(&rigid), expected);
        assert_eq!(rigid.parts[1].attributes, rigid.parts[0].attributes);
    }

    #[test]
    fn a_color_is_no_whole_number_where_the_file_says_so() {
        // As OpenSKP packs a color into a number.
        let packed = || ParsedAttribute::Integer(0xFF03_0201);
        let color = || AttributeValue::Color([1, 2, 3, 255]);
        let some = sets(vec![
            ("a", packed()),
            ("b", packed()),
            ("c", ParsedAttribute::Array(vec![packed(), packed()])),
            ("d", packed()),
        ]);
        let entries = [
            ("a", color()),
            ("b", AttributeValue::Int32(5)),
            // One kind too few: the rest stay numbers.
            ("c", AttributeValue::Array(vec![color()])),
        ];
        let entries = entries.map(|(name, value)| (name.to_owned(), value));
        let typed = [OrderedAttributeDict {
            name: "Shop".into(),
            entries: entries.into(),
        }];
        let limits = Limits::default();
        let mut budget = Budget::new(&limits);
        budget.attributes = true;
        let found = read(&some, &typed, &mut budget).unwrap().remove(0).values;
        let (color, whole) = (Value::Color([1, 2, 3, 255]), Value::Whole(0xFF03_0201));
        let expected = [
            ("a", color.clone()),
            ("b", whole.clone()),
            ("c", Value::List(vec![color, whole.clone()])),
            ("d", whole),
        ]
        .map(|(name, value)| (name.to_owned(), value));
        assert_eq!(found, expected);
    }

    #[test]
    fn none_come_unless_asked_for() {
        let some = sets(vec![("a", ParsedAttribute::String("Oak".into()))]);
        // Nor do they count toward the limits then.
        let limits = Limits {
            max_attributes: 0,
            max_name_bytes: 0,
            ..Limits::default()
        };
        let doc = crate::map::document(&model(&some), &limits, &Options::default()).unwrap();
        assert!(doc.parts[0].attributes.is_empty());
        assert!(doc
            .instances
            .iter()
            .all(|placed| placed.attributes.is_empty()));
    }

    #[test]
    fn the_model_and_its_materials_have_their_own() {
        let mut model = SkpModel::default();
        model.attribute_dictionaries = sets(vec![("a", ParsedAttribute::Integer(1))]);
        model.materials = vec![openskp::Material {
            attribute_dictionaries: sets(vec![("b", ParsedAttribute::Integer(2))]),
            ..Default::default()
        }];
        let read = |attributes, max_attributes| {
            let options = Options {
                attributes,
                ..Options::default()
            };
            let limits = Limits {
                max_attributes,
                ..Limits::default()
            };
            crate::map::document(&model, &limits, &options)
        };
        let one = |name: &str, whole| {
            vec![AttributeSet {
                name: "Shop".into(),
                values: vec![(name.into(), Value::Whole(whole))],
            }]
        };
        // A set and a value each.
        let doc = read(true, 4).unwrap();
        let rigid = doc.with_rigid_placements(&Limits::default()).unwrap();
        for doc in [&doc, &rigid] {
            assert_eq!(doc.attributes, one("a", 1));
            assert_eq!(doc.materials[0].attributes, one("b", 2));
        }
        assert!(matches!(
            read(true, 3),
            Err(Error::TooComplex { limit: 3, .. })
        ));
        let bare = read(false, 0).unwrap();
        assert!(bare.attributes.is_empty() && bare.materials[0].attributes.is_empty());
    }

    #[test]
    fn numbers_that_are_not_finite_are_no_values() {
        let doc = read_all(
            &sets(vec![
                ("a", ParsedAttribute::Float(f64::NAN)),
                ("b", ParsedAttribute::Length(f64::MAX)),
                ("c", ParsedAttribute::Point3d([0.0, f64::INFINITY, 0.0])),
                ("d", ParsedAttribute::Vector3d([f64::NAN; 3])),
            ]),
            &Limits::default(),
        )
        .unwrap();
        assert_eq!(only(&doc).len(), 4);
        assert!(only(&doc).iter().all(|(_, value)| *value == Value::Nothing));
    }

    #[test]
    fn the_number_and_the_bytes_are_bounded_over_all_placements() {
        // A set, a list, and its two items: four on the part and on each placement.
        let items = vec![ParsedAttribute::Null, ParsedAttribute::String("Oak".into())];
        let some = sets(vec![("Wood", ParsedAttribute::Array(items))]);
        // "Shop", "Wood", and "Oak", three times.
        let fits = Limits {
            max_attributes: 12,
            max_name_bytes: 33,
            ..Limits::default()
        };
        assert!(read_all(&some, &fits).is_ok());
        let number = Limits {
            max_attributes: 11,
            ..fits
        };
        assert_eq!(
            read_all(&some, &number),
            Err(Error::TooComplex {
                what: "attributes",
                limit: 11
            })
        );
        let bytes = Limits {
            max_name_bytes: 32,
            ..fits
        };
        assert_eq!(
            read_all(&some, &bytes),
            Err(Error::TooComplex {
                what: "bytes of names and texts",
                limit: 32
            })
        );
    }

    #[test]
    fn lists_nest_only_so_deep() {
        let nested = |levels| {
            let mut value = ParsedAttribute::Null;
            for _ in 0..levels {
                value = ParsedAttribute::Array(vec![value]);
            }
            read_all(&sets(vec![("a", value)]), &Limits::default())
        };
        assert!(nested(MOST_NESTED).is_ok());
        assert!(matches!(
            nested(MOST_NESTED + 1),
            Err(Error::TooComplex { limit: 16, .. })
        ));
    }

    #[test]
    fn copies_at_other_scales_count_them() {
        let long = "x".repeat(10_000);
        let some = sets(vec![("a", ParsedAttribute::String(long))]);
        let doc = read_all(&some, &Limits::default()).unwrap();
        let limits = Limits {
            max_copied_bytes: 15_000,
            ..Limits::default()
        };
        assert!(matches!(
            doc.with_rigid_placements(&limits),
            Err(Error::TooComplex { limit: 15_000, .. })
        ));
    }
}
