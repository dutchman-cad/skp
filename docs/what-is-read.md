# What is read

SketchUp 2021 changed the file format. Files since then are ZIP containers, which we call packed
here, and older ones are not. A file saved for an older SketchUp has the older format. The version
in the header decides: 20 or less, up to the first dot, is read as an older file.

The words in the tables:

- **Read**: it is in the `Document`.
- **Counted**: it is not, but a number says how much of it there is.
- **Used**: it has an effect on what is read, and is not in the `Document` itself.
- **Not seen**: nothing in the `Document` says whether the file has it.

[OpenSKP](https://github.com/iamahsanmehmood/openskp) reads the file, and this crate maps what it
finds, so "read" means as far as OpenSKP finds it. The last column names the source file in `src/`.

## Shape

| What | Before 2021 | Since 2021 | Where |
|---|---|---|---|
| Faces with holes | Read | Read | `map.rs` |
| Loose geometry at the model root | Read, as the part `Document::root` | Same | `map.rs` |
| Component definitions and groups | Read, each once, as a `Part`. The two are not told apart | Same | `map.rs` |
| Name of a definition | Read | Read | `map.rs` |
| GUID of a definition | Read, if it is 32 hex digits and not all zeros | Same | `info.rs` |
| Description of a component | Read | Read | `map.rs` |
| Components placed nowhere | Counted: `unplaced_components` | Same | `left_out.rs` |
| Groups placed nowhere | The file is refused as `Incomplete`, as a placement was lost | Same | `map.rs` |
| Placements, nested, mirrored, and scaled | Read | Read | `map.rs` |
| Name of a placement | Read | Read | `map.rs` |
| Edges that a face uses | Used, as the sides of the faces | Same | `map.rs` |
| Edges that no face uses | Read, joined end to end, with `Options::wires`. Otherwise counted: `edges`, each straight segment | Same | `wires.rs`, `left_out.rs` |
| Soft and smooth edges | Used, only to find round surfaces and the arcs of outlines | Same | `cylinders.rs`, `slabs.rs` |
| Arcs and circles that faces use | Used, only for the same. The faces stay flat | Same | `cylinders.rs`, `cones.rs`, `turned.rs`, `slabs.rs` |
| Arcs and circles that no face uses | Read, as the arcs of a wire, with `Options::wires` | Same | `wires.rs` |

Some things are worked out from the faces, each only when its field of `Options` asks for it:

| Field | What it gives | Where |
|---|---|---|
| `cylinders` | Cylinders, cones, and parts of balls and rings among the faces | `cylinders.rs`, `cones.rs`, `turned.rs` |
| `slabs` | Which closed bodies are outlines pushed along one direction | `slabs.rs` |
| `sew` | Pieces stored in separate groups, joined into one body | `sew.rs` |
| `cells` | A body with walls inside, divided into its rooms | `cells.rs` |

Some faces and corners are not as in the file, so that a body can close or a CAD kernel can take it:

| What | What becomes of it | Counted | Where |
|---|---|---|---|
| Faces too thin to have a plane | Left out, where the shell closes without them. Otherwise they stay | `thin_faces`, whether or not they stay | `flat.rs` |
| Bent faces | Split into triangles on their own corners, where it is certain how. Otherwise they stay | `bent_faces`, whether or not they are split | `flat.rs` |
| Neighbors in one plane that look the same | Joined into one face. The line between them is gone | No | `merge.rs` |
| Corners less than 0.0001 mm apart on one edge | Merged into one of them, where every face can drop one | No | `loops.rs` |
| Faces whose outline touches itself at a corner | Split there, where that is exact | No | `loops.rs` |
| Faces whose loops cross or touch | Kept as they are | `invalid_faces`, and `unchecked_faces` for those not checked | `loops.rs` |

[tolerances.md](tolerances.md) has the sizes.

## Look

| What | Before 2021 | Since 2021 | Where |
|---|---|---|---|
| Color and opacity of a material on a face or placement | Read, as RGBA | Same | `map.rs` |
| Paint of a closed body whose faces look inward | Read from the side that is outside | Same | `map.rs` |
| Paint on the inside of a closed body | Not seen | Not seen | `map.rs` |
| Paint on the back of an open face | Read, when the front has none, unless the fronts of its body clearly look out. Otherwise not seen | Same | `map.rs` |
| Materials | Read, all that the file lists, with name, color, and opacity | Same | `materials.rs` |
| Textures | Not read, and counted: `textures`, each painted material once. The base color is kept | Same | `left_out.rs` |
| Imported pictures | Counted: `pictures`, each placement in a definition | Same | `left_out.rs` |
| Styles | Not seen | Not seen, and never unpacked | `packed.rs` |

## Tags and hiding

SketchUp called tags layers before 2020.

| What | Before 2021 | Since 2021 | Where |
|---|---|---|---|
| Tag of a placement | Read, by its name. One that is not in the file's list is counted: `unnamed_placement_tags` | Same | `map.rs`, `tags.rs` |
| Tag of a face | Read, by its number | Read, by its name | `tags.rs` |
| Faces of one shell with different tags | Counted: `untagged_faces` | Same | `partly.rs` |
| Faces with a tag that is not in the file's list | Counted: `unnamed_tags` | Same | `tags.rs` |
| Wires, texts, dimensions, guides, and section planes with such a tag | Counted: `unnamed_wires`, `unnamed_drawn_tags` | Same | `tags.rs` |
| `Layer0`, or `Untagged` in a file without a `Layer0` | Read as no tag | Same | `tags.rs` |
| Hidden faces, placements, and tags | Read, as marks on shells and placements | Same | `map.rs` |
| Hidden faces in a shell that shows | Counted: `shown_hidden_faces` | Same | `partly.rs` |
| Hidden tag folders | Not looked for | Used: they hide the tags in them | `folders.rs` |
| Tag folders and their names | Not looked for | Not in the `Document`. `unread_tag_folders` says when they can't be read | `folders.rs` |
| Color of a tag | Not seen | Not seen | |

## Everything else

| What | Before 2021 | Since 2021 | Where |
|---|---|---|---|
| Texts and labels | Read, as `Part::notes`. Those about a point that is not found are counted: `texts` | Same | `notes.rs` |
| Linear dimensions | Read, as `Part::dimensions`. Those with an end that is not found, or held to a direction we don't know, are counted: `dimensions` | Same | `dimensions.rs` |
| Dimensions of radius and diameter | Not seen | Not seen | `left_out.rs` |
| Guide lines and guide points | Read, as `Part::guides`. Those without a usable place or direction are counted: `guides` | Same | `guides.rs` |
| Section planes | Read, as `Part::section_planes`. Those that are no plane are counted: `section_planes` | Same | `guides.rs` |
| Scenes: name, view, and what each hides | Read. Those past 10,000, and those that OpenSKP can't read, are counted: `scenes` | Read. Those past 10,000 are counted: `scenes` | `scenes.rs` |
| Which section plane cuts in a scene | Not seen: `Scene::section` is `Unknown` | Read, if the scene names one plane, and just one has that number | `scenes.rs`, `scene_folders.rs` |
| Style, shadows, and axes of a scene | Not seen | Not seen | |
| The view the file was saved with | Read | Read | `scenes.rs` |
| Name and description of the model | Read | Read | `map.rs` |
| Attributes of the model, materials, components, and placements | Read, with `Options::attributes` | Same, but those of materials are not, and a color comes as `Value::Nothing` | `attributes.rs` |
| Attributes of faces, edges, and tags | Not seen | Not seen | |
| Version in the header | Read | Read | `info.rs` |
| Which section plane is active | Not seen: `active` is `None` | Read, if just one plane has the number stated | `guides.rs` |
| Text typed in place of a length | Read | Not read: `DimensionText::Unknown` | `dimensions.rs` |
| Unit the file shows lengths in | Not seen | Read, if it is one of six we know | `info.rs` |

The counts are in `Document::left_out`, except these, which are fields of the `Document`:
`untagged_faces`, `shown_hidden_faces`, `thin_faces`, `bent_faces`, `invalid_faces`,
`unchecked_faces`, `unchecked_slabs`, `older_faces`, and all that start with `unnamed`. What is in a definition counts
once, however often it is placed, except for `unnamed_placement_tags`, and hidden things count too.
What is in a component placed nowhere is not counted apart from it.

## What an option loses

Two of the `Options` change the bodies, and what they join or leave out can lose something. The
others only add.

| Option | What is lost | Counted |
|---|---|---|
| `sew` | The names, GUIDs, descriptions, and attributes of the pieces and of their placements. Paint on a placement goes to its faces, and the tag and the hidden mark stay | `Document::sewn` has how many pieces were joined, and how many names of placements, descriptions, and sets of attributes are lost. GUIDs and the names of parts are not counted apart, as every piece has them |
| `cells` | The tag and paint of a face that lies exactly on another one | `Cells::doubled_faces` |

Anything that is in no table is not seen. If you miss something, please open an issue.

## Damage

| What | Before 2021 | Since 2021 | Where |
|---|---|---|---|
| A record that runs past the one that holds it | Not checked by us | The file is refused | `records.rs` |
| Top-level objects that OpenSKP says it could not read | The file is refused | Same | `map.rs` |
| Faces that are in the file and could not be read | Counted: `older_faces` has how many the file holds and how many were read. If no body was read, the file is refused as `Incomplete` | The file is refused | `face_count.rs`, `records.rs` |
| A face without a closed loop, or with a missing edge or corner | The file is refused | Same | `map.rs` |
| A corner, or a transform of a placement, with a number that is not finite | The file is refused | Same | `map.rs` |
| A placement of a missing definition, or of one inside itself | The file is refused | Same | `map.rs` |

Some damage can't be seen, and the file then opens with less in it. The start of
[tests/damaged.rs](../tests/damaged.rs) lists the known cases.
