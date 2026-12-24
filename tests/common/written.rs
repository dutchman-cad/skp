//! A model of `random.rs` as a file: in the format from before SketchUp 2021 with OpenSKP's writer,
//! and in the later one record by record. Both have the same things in the same order. OpenSKP also
//! has a writer for the later format, which lays a file out more as SketchUp does.

// Each test uses only a part of this.
#![allow(dead_code)]

use crate::common::{number, pack, placement, record, Entry, HEADER};
use crate::random::{Definition, Face, Line, Model, Place, Point, Shell};
use openskp::create::{
    create, DefinitionHandle, DefinitionOptions, FaceOptions, GroupInstanceOptions,
    InstanceOptions, LayerOptions, Matrix3x3, PolylineOptions,
};
use openskp::create_vff::{create_vff, VffCreateOptions};
use std::collections::HashMap;

/// Millimeters to the inches SketchUp stores.
fn inches(point: Point) -> Point {
    point.map(|value| value / 25.4)
}

// ── OpenSKP's writers ───────────────────────────────────────────────────

/// The numbers that OpenSKP's writer gave to the materials and tags.
#[derive(Default)]
struct Handles {
    materials: Vec<i32>,
    tags: Vec<i32>,
}

impl Handles {
    fn material(&self, index: Option<usize>) -> Option<i32> {
        index.map(|index| self.materials[index])
    }

    fn tag(&self, index: Option<usize>) -> Option<i32> {
        index.map(|index| self.tags[index])
    }

    fn face(&self, shell: &Shell, face: &Face) -> (Vec<Point>, FaceOptions) {
        let points = |around: &Vec<usize>| -> Vec<Point> {
            let corners = around.iter().map(|&corner| shell.corners[corner]);
            corners.map(inches).collect()
        };
        let loops = face.written();
        let options = FaceOptions {
            material: self.material(face.front()),
            back_material: self.material(face.back()),
            layer: self.tag(face.look.tag),
            hidden: face.look.hidden,
            holes: loops[1..].iter().map(points).collect(),
            ..Default::default()
        };
        (points(&loops[0]), options)
    }

    fn line(&self, line: &Line) -> (Vec<Point>, PolylineOptions) {
        let options = PolylineOptions {
            closed: line.closed,
            layer: self.tag(line.tag),
            hidden_edges: line.hidden,
            ..Default::default()
        };
        (line.points.iter().copied().map(inches).collect(), options)
    }

    fn component(&self, place: &Place) -> InstanceOptions {
        InstanceOptions {
            // Without a name the writer takes that of the part.
            name: Some(place.name.clone().unwrap_or_default()),
            translation: inches(place.to),
            matrix3x3: Some(matrix(place)),
            material: self.material(place.paint),
            layer: self.tag(place.tag),
            hidden: place.hidden,
            ..Default::default()
        }
    }

    fn group(&self, place: &Place) -> GroupInstanceOptions {
        GroupInstanceOptions {
            name: Some(place.name.clone().unwrap_or_default()),
            translation: inches(place.to),
            matrix3x3: Some(matrix(place)),
            material: self.material(place.paint),
            layer: self.tag(place.tag),
            hidden: place.hidden,
            ..Default::default()
        }
    }
}

/// The parts that are placed as groups somewhere.
fn groups(model: &Model) -> Vec<usize> {
    let all = model.parts.iter().chain([&model.root]);
    let places = all.flat_map(|definition| &definition.places);
    let groups = places.filter(|place| place.group);
    groups.map(|place| place.part).collect()
}

fn matrix(place: &Place) -> Matrix3x3 {
    let [[a, b, c], [d, e, f], [g, h, i]] = place.linear;
    [a, b, c, d, e, f, g, h, i]
}

/// The file in the format from before SketchUp 2021. It has no folders for tags, so a tag that a
/// folder hides is hidden itself.
pub fn old(model: &Model) -> Vec<u8> {
    let mut skp = create();
    skp.use_deterministic_ids(1_700_000_000);
    let mut handles = Handles::default();
    let mut parts: Vec<DefinitionHandle> = Vec::new();
    for (index, material) in model.materials.iter().enumerate() {
        let name = format!("Paint{index}");
        let made = skp.add_material(&name, material.color, material.opacity);
        handles.materials.push(made.unwrap());
    }
    for (index, tag) in model.tags.iter().enumerate() {
        let options = LayerOptions {
            hidden: model.hides(Some(index)),
            ..Default::default()
        };
        let made = skp.add_layer(&tag.name, &options);
        handles.tags.push(made.unwrap());
    }
    for definition in &model.parts {
        let mut part = skp
            .add_component_definition(&definition.name, &DefinitionOptions::default())
            .unwrap();
        for &(shell, face) in &definition.order {
            let shell = &definition.shells[shell];
            let (points, options) = handles.face(shell, &shell.faces[face]);
            part.add_face(&points, &options).unwrap();
        }
        for line in &definition.lines {
            let (points, options) = handles.line(line);
            part.add_polyline(&points, &options).unwrap();
        }
        for place in &definition.places {
            let held = parts[place.part];
            if place.group {
                part.add_group_instance(held, &handles.group(place))
                    .unwrap();
            } else {
                part.add_instance(held, &handles.component(place)).unwrap();
            }
        }
        let made = part.close().unwrap();
        parts.push(made);
    }
    for &(shell, face) in &model.root.order {
        let shell = &model.root.shells[shell];
        let (points, options) = handles.face(shell, &shell.faces[face]);
        skp.add_face(&points, &options).unwrap();
    }
    for line in &model.root.lines {
        let (points, options) = handles.line(line);
        skp.add_polyline(&points, &options).unwrap();
    }
    for place in &model.root.places {
        let held = parts[place.part];
        if place.group {
            skp.add_group_instance(held, &handles.group(place)).unwrap();
        } else {
            skp.add_instance(held, &handles.component(place)).unwrap();
        }
    }
    skp.to_bytes().unwrap()
}

/// The file in the later format with OpenSKP's writer. That puts the components of a definition
/// before its groups, and has no folders for tags, so a tag that a folder hides is hidden itself.
pub fn packed_by_openskp(model: &Model) -> Vec<u8> {
    // The same bytes each time.
    let options = VffCreateOptions {
        guid_seed: Some(1),
        save_time: Some(1_700_000_000),
        definition_time: Some(1_700_000_000),
        ..Default::default()
    };
    let mut skp = create_vff(options).unwrap();
    let mut handles = Handles::default();
    let mut parts = Vec::new();
    for (index, material) in model.materials.iter().enumerate() {
        let name = format!("Paint{index}");
        let made = skp.add_material(&name, &material.color, material.opacity, &[]);
        handles.materials.push(made.unwrap());
    }
    for (index, tag) in model.tags.iter().enumerate() {
        let made = skp.add_layer(&tag.name, None, model.hides(Some(index)), &[]);
        handles.tags.push(made.unwrap());
    }
    let groups = groups(model);
    for (index, definition) in model.parts.iter().enumerate() {
        let options = DefinitionOptions {
            is_group: groups.contains(&index),
            ..Default::default()
        };
        let mut part = skp
            .add_component_definition(&definition.name, &options)
            .unwrap();
        for &(shell, face) in &definition.order {
            let shell = &definition.shells[shell];
            let (points, options) = handles.face(shell, &shell.faces[face]);
            part.add_face(&points, &options).unwrap();
        }
        for line in &definition.lines {
            let (points, options) = handles.line(line);
            part.add_polyline(&points, &options).unwrap();
        }
        for place in &definition.places {
            let held = &parts[place.part];
            if place.group {
                part.add_group_instance(held, &handles.group(place))
                    .unwrap();
            } else {
                part.add_instance(held, &handles.component(place)).unwrap();
            }
        }
        let made = part.close().unwrap();
        parts.push(made);
    }
    for &(shell, face) in &model.root.order {
        let shell = &model.root.shells[shell];
        let (points, options) = handles.face(shell, &shell.faces[face]);
        skp.add_face(&points, &options).unwrap();
    }
    for line in &model.root.lines {
        let (points, options) = handles.line(line);
        skp.add_polyline(&points, &options).unwrap();
    }
    for place in &model.root.places {
        let held = &parts[place.part];
        if place.group {
            skp.add_group_instance(held, &handles.group(place)).unwrap();
        } else {
            skp.add_instance(held, &handles.component(place)).unwrap();
        }
    }
    skp.to_bytes().unwrap()
}

// ── the later format ────────────────────────────────────────────────────

/// Where the numbers of each kind of thing start. SketchUp uses 1 for the tag of the untagged.
const TAGS: u32 = 10;
const MATERIALS: u32 = 50;
const PARTS: u32 = 1000;
const VERTICES: u32 = 100_000;
const EDGES: u32 = 200_000;
const FACES: u32 = 300_000;
const PLACES: u32 = 400_000;

fn id(first: u32, index: usize) -> u32 {
    first + index as u32
}

/// The record that gives the number that others use for a tag or a material.
fn named(first: u32, index: usize) -> Vec<u8> {
    record(0xDC05, &number(0xDE05, id(first, index)))
}

/// The tag of something drawn, its paint, and whether it is hidden.
fn drawn(tag: Option<usize>, paint: Option<usize>, hidden: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if let Some(paint) = paint {
        out.extend(number(0xD107, id(MATERIALS, paint)));
    }
    if let Some(tag) = tag {
        out.extend(number(0xD207, id(TAGS, tag)));
    }
    out.extend(record(0xD307, &[6 | u8::from(hidden)]));
    record(0xD007, &out)
}

/// The vertices, edges, faces, and placements of a definition. Vertices and edges get their numbers
/// as the faces come to them, as with OpenSKP's writer, and those of lines follow. Neighbors share an
/// edge whichever way they walk it. A line has a vertex of its own where it touches a shape.
fn contents(definition: &Definition, placed: &mut usize) -> Vec<u8> {
    let mut vertices: HashMap<(usize, usize), u32> = HashMap::new();
    let mut edges: HashMap<(u32, u32), (u32, u32)> = HashMap::new();
    let (mut points, mut lines, mut faces) = (Vec::new(), Vec::new(), Vec::new());
    for (index, &(shell, face)) in definition.order.iter().enumerate() {
        let from = &definition.shells[shell];
        let face = &from.faces[face];
        let mut loops = Vec::new();
        for around in face.written() {
            let ends: Vec<u32> = around
                .iter()
                .map(|&corner| {
                    let next = id(VERTICES, vertices.len());
                    *vertices.entry((shell, corner)).or_insert_with(|| {
                        let at = crate::common::doubles(&inches(from.corners[corner]));
                        let vertex = [number(0xDE05, next), record(0xC509, &at)];
                        points.extend(record(0xC409, &vertex.concat()));
                        next
                    })
                })
                .collect();
            let mut uses = Vec::new();
            for (&a, &b) in ends.iter().zip(ends.iter().cycle().skip(1)) {
                let next = id(EDGES, edges.len());
                let &mut (edge, start) = edges.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    let line = [number(0xDE05, next), number(0xB90B, a), number(0xBA0B, b)];
                    lines.extend(record(0xB80B, &line.concat()));
                    (next, a)
                });
                let backward = u32::from(start != a);
                let used = [number(0xA10F, edge), number(0xA20F, backward)];
                uses.extend(record(0xA00F, &used.concat()));
            }
            loops.extend(record(0x9411, &uses));
        }
        let mut parts = vec![
            number(0xDE05, id(FACES, index)),
            record(0xAE0D, &loops),
            drawn(face.look.tag, face.front(), face.look.hidden),
        ];
        if let Some(back) = face.back() {
            parts.push(number(0xAF0D, id(MATERIALS, back)));
        }
        faces.extend(record(0xAC0D, &parts.concat()));
    }
    let (mut corners, mut sides) = (vertices.len(), edges.len());
    for line in &definition.lines {
        let first = corners;
        corners += line.points.len();
        let ends: Vec<u32> = (first..corners).map(|at| id(VERTICES, at)).collect();
        for (&end, &point) in ends.iter().zip(&line.points) {
            let at = crate::common::doubles(&inches(point));
            let vertex = [number(0xDE05, end), record(0xC509, &at)];
            points.extend(record(0xC409, &vertex.concat()));
        }
        let next = ends.iter().cycle().skip(1);
        for (&a, &b) in ends.iter().zip(next).take(line.sides()) {
            let side = [
                number(0xDE05, id(EDGES, sides)),
                number(0xB90B, a),
                number(0xBA0B, b),
                drawn(line.tag, None, line.hidden),
            ];
            lines.extend(record(0xB80B, &side.concat()));
            sides += 1;
        }
    }
    let mut out = [points, lines, faces].concat();
    for place in &definition.places {
        let [[a, b, c], [d, e, f], [g, h, i]] = place.linear;
        let [x, y, z] = inches(place.to);
        let matrix = [a, b, c, d, e, f, g, h, i, x, y, z, 1.0];
        let plain = placement(id(PLACES, *placed), id(PARTS, place.part), &matrix);
        *placed += 1;
        let mut inside = plain[6..].to_vec();
        if let Some(name) = &place.name {
            inside.extend(record(0x6519, name.as_bytes()));
        }
        inside.extend(drawn(place.tag, place.paint, place.hidden));
        out.extend(record(0x6419, &inside));
    }
    out
}

/// A folder with what is in it, or the one that stands for the whole list.
fn folder(model: &Model, at: Option<usize>) -> Vec<u8> {
    let inside = model.folders.iter().enumerate();
    let inside = inside.filter(|(_, folder)| folder.parent == at);
    let folders: Vec<_> = inside
        .map(|(index, _)| folder(model, Some(index)))
        .collect();
    let tags = model.tags.iter().enumerate();
    let tags = tags.filter(|(_, tag)| tag.folder == at);
    // Each number after its length, and all of them fit in one byte.
    let tags: Vec<u8> = tags
        .flat_map(|(index, _)| [1, id(TAGS, index) as u8])
        .collect();
    let hidden = at.is_some_and(|index| model.folders[index].hidden);
    let parts = [
        record(0x813E, b"Folder"),
        record(0x833E, &folders.concat()),
        record(0x843E, &tags),
        record(0x823E, &[u8::from(hidden)]),
        record(0x853E, &[0]),
    ];
    record(0x803E, &parts.concat())
}

/// A material's own entry. A tag has one too.
fn xml(name: &str, [red, green, blue]: [u8; 3], opacity: Option<f64>) -> Entry {
    let seen_through = opacity.map_or(String::new(), |opacity| {
        format!(r#" useTrans="1" trans="{}""#, 1.0 - opacity)
    });
    let xml = format!(
        r#"<material name="{name}" colorRed="{red}" colorGreen="{green}" colorBlue="{blue}"{seen_through}></material>"#
    );
    let entry = format!("materials/{name}/material.xml");
    (entry.into_bytes(), xml.into_bytes())
}

/// The entries of the file in the format since SketchUp 2021, the model last.
pub fn entries(model: &Model) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut records = Vec::new();
    let mut list = Vec::new();
    for (index, tag) in model.tags.iter().enumerate() {
        let parts = [
            named(TAGS, index),
            record(0x8D3C, tag.name.as_bytes()),
            record(0x8E3C, &[u8::from(tag.hidden)]),
        ];
        list.extend(record(0x8C3C, &parts.concat()));
        entries.push(xml(&format!("Layer_{}", tag.name), [1, 2, 3], None));
    }
    let mut manager = record(0x993A, &list);
    if !model.folders.is_empty() {
        manager.extend(record(0x9B3A, &folder(model, None)));
    }
    records.extend(record(0xF801, &record(0x983A, &manager)));
    for (index, material) in model.materials.iter().enumerate() {
        let name = format!("Paint{index}");
        let parts = [named(MATERIALS, index), record(0xCC32, name.as_bytes())];
        records.extend(record(0xC832, &parts.concat()));
        entries.push(xml(&name, material.color, material.opacity));
    }
    let groups = groups(model);
    let mut placed = 0;
    for (index, definition) in model.parts.iter().enumerate() {
        let parts = [
            number(0xDE05, id(PARTS, index)),
            record(0x7E15, definition.name.as_bytes()),
            number(0x8315, u32::from(groups.contains(&index))),
            contents(definition, &mut placed),
        ];
        records.extend(record(0x7C15, &parts.concat()));
    }
    records.extend(record(0xF601, &contents(&model.root, &mut placed)));
    entries.push((b"model.dat".to_vec(), record(0xF401, &records)));
    entries
}

/// The file in the format since SketchUp 2021.
pub fn packed(model: &Model) -> Vec<u8> {
    pack(&HEADER, &entries(model))
}
