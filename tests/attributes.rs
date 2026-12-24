//! The attributes of the model, materials, components, and placements, on files written here with
//! OpenSKP's writer and read back.

use dutchman_skp::{read, read_with, AttributeSet, Limits, Options, Value};
use openskp::create::{
    create, create_with_model_attributes, DefinitionOptions, FaceOptions, InstanceOptions,
    MaterialOptions,
};
use openskp::{AttributeValue, OrderedAttributeDict};

fn set(name: &str, values: Vec<(&str, Value)>) -> AttributeSet {
    let values = values.into_iter();
    AttributeSet {
        name: name.into(),
        values: values.map(|(name, value)| (name.into(), value)).collect(),
    }
}

#[test]
fn components_and_placements_have_their_own_attributes() {
    let mut skp = create();
    let options = DefinitionOptions {
        attributes: [("price".to_owned(), AttributeValue::Double(2.5))].into(),
        attribute_dict_name: "Shop".into(),
        ..Default::default()
    };
    let mut part = skp.add_component_definition("Tile", &options).unwrap();
    let square = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    part.add_face(&square, &FaceOptions::default()).unwrap();
    let tile = part.close().unwrap();
    let options = InstanceOptions {
        attributes: [
            ("owner".to_owned(), AttributeValue::String("Us".into())),
            ("cut".to_owned(), AttributeValue::Bool(true)),
            ("stain".to_owned(), AttributeValue::Color([1, 2, 3, 255])),
        ]
        .into(),
        attribute_dict_name: "Order".into(),
        ..Default::default()
    };
    skp.add_instance(tile, &options).unwrap();
    let bare = InstanceOptions {
        translation: [5.0, 0.0, 0.0],
        ..Default::default()
    };
    skp.add_instance(tile, &bare).unwrap();
    let bytes = skp.to_bytes().unwrap();

    let limits = Limits::default();
    let plain = read(&bytes, &limits).unwrap();
    assert!(plain.parts.iter().all(|part| part.attributes.is_empty()));
    let mut placed = plain.instances.iter();
    assert!(placed.all(|placed| placed.attributes.is_empty()));

    let options = Options {
        attributes: true,
        ..Options::default()
    };
    let doc = read_with(&bytes, &limits, &options).unwrap();
    // The writer may add sets of its own.
    let on_part = set("Shop", vec![("price", Value::Number(2.5))]);
    assert!(doc.parts[0].attributes.contains(&on_part));
    let on_placement = set(
        "Order",
        vec![
            ("cut", Value::Flag(true)),
            ("owner", Value::Text("Us".into())),
            ("stain", Value::Color([1, 2, 3, 255])),
        ],
    );
    let has = doc.instances.iter();
    let has = has.map(|placed| placed.attributes.contains(&on_placement));
    assert_eq!(has.collect::<Vec<_>>(), [true, false]);
}

#[test]
fn the_model_and_its_materials_have_their_own_attributes() {
    let dict = |name: &str, key: &str, value| OrderedAttributeDict {
        name: name.into(),
        entries: vec![(key.into(), value)],
    };
    let job = dict("Job", "number", AttributeValue::Int32(7));
    let mut skp = create_with_model_attributes(vec![job]).unwrap();
    let options = MaterialOptions {
        ordered_attribute_dicts: vec![dict("Shop", "price", AttributeValue::Double(2.5))],
        ..Default::default()
    };
    skp.add_material_with_options("Oak", [9, 9, 9], &options)
        .unwrap();
    let triangle = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    skp.add_face(&triangle, &FaceOptions::default()).unwrap();
    let bytes = skp.to_bytes().unwrap();

    let limits = Limits::default();
    let plain = read(&bytes, &limits).unwrap();
    assert!(plain.attributes.is_empty() && plain.materials[0].attributes.is_empty());

    let options = Options {
        attributes: true,
        ..Options::default()
    };
    let doc = read_with(&bytes, &limits, &options).unwrap();
    let on_model = set("Job", vec![("number", Value::Whole(7))]);
    assert!(doc.attributes.contains(&on_model));
    let on_material = set("Shop", vec![("price", Value::Number(2.5))]);
    assert!(doc.materials[0].attributes.contains(&on_material));
    // They are those of the model, not of what is drawn in it.
    assert!(doc.parts[doc.root.unwrap()].attributes.is_empty());
}
