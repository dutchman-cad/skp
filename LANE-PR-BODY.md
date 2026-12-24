# Return what else a file says about its parts

What a program that reads `.skp` files gets now:

- **Materials.** `Document::materials` lists each one with its name, color, opacity, and whether it has a picture. Faces and placements say which one they have.
- **Names and descriptions.** The model has its name and description, and each part has the description typed for its component.
- **Texts.** `Part::notes` has the words, the point they are about, and where they are shown.
- **Dimensions.** `Part::dimensions` has both ends of each linear dimension, how far its line is from them, and any text typed in place of the length. We compute the length from the ends, as the file doesn't state it.
- **Guides and section planes.** Guides are points or lines, with or without ends. Section planes have a point, a normal, and a name, and say which one is active.
- **Attributes.** The names and values that programs attach to the model, materials, components, and placements come only with `Options::attributes`, as they can hold private data. `describe` prints how many there are and never what they say.

## What changes for code that uses the crate

- `Face`, `Part`, `Instance`, `Document`, `Limits`, and `Options` have new public fields. Code that lists every field must add them, or end with `..Default::default()`. `Instance` has no default.
- `Document::left_out` counts only the texts, dimensions, guides, and section planes that we can't return.
- `Document::unnamed_drawn_tags` is new. It counts texts, dimensions, guides, and section planes whose tag the file doesn't list.
- `Document::root` is now also set when the model root holds one of these and no faces.
- Neighboring faces in one plane that have two materials of the same color stay apart.
- `Limits::max_name_bytes` now covers texts, descriptions, and material names too. `Limits::max_attributes` is new.

## What is still not known

- We don't find the author of a model.
- Which section plane is active is not known for files from before SketchUp 2021.
- Dimensions of radius and diameter are not read or counted.
- OpenSKP doesn't read a text typed on a dimension in files since SketchUp 2021. Such a dimension says `DimensionText::Unknown`.
- A placement with a tag that the file doesn't list comes without one, and is not counted.
- An attribute that is empty, of a kind we can't read, or with a number that is not finite comes as `Value::Nothing`.
- The attributes of faces, edges, and tags are not returned, and OpenSKP doesn't read those of materials in files since SketchUp 2021.
- A color in an attribute is known as one only in files from before SketchUp 2021.

## Checks

Tests are written for each kind, with names over the limit, numbers that are not finite, and references that lead nowhere. None of this has been compiled, formatted, linted, or tested yet.
