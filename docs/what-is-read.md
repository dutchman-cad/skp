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
| Description of a component | Not seen | Not seen | |
| Components placed nowhere | Counted: `unplaced_components` | Same | `left_out.rs` |
| Groups placed nowhere | The file is refused as `Incomplete`, as a placement was lost | Same | `map.rs` |
| Placements, nested, mirrored, and scaled | Read | Read | `map.rs` |
| Name of a placement | Read | Read | `map.rs` |
| Edges that a face uses | Used, as the sides of the faces | Same | `map.rs` |
| Edges that no face uses | Counted: `edges`, each straight segment | Same | `left_out.rs` |
| Soft and smooth edges | Used, only to find cylinders | Same | `cylinders.rs` |
| Arcs and circles | Used, only to find cylinders. The faces stay flat | Same | `cylinders.rs` |

Cylinders are looked for only with `Options { cylinders: true }`.

## Look

| What | Before 2021 | Since 2021 | Where |
|---|---|---|---|
| Color and opacity of a material on a face or placement | Read, as RGBA | Same | `map.rs` |
| Paint on the back of a face of a closed body | Not seen | Not seen | `map.rs` |
| Paint on the back of an open face | Read, when the front has none. Otherwise not seen | Same | `map.rs` |
| Textures | Counted: `textures`, each material once. The base color is kept | Same | `left_out.rs` |
| Name of a material | Not seen | Not seen | |
| Imported pictures | Counted: `pictures`, each placement in a definition | Same | `left_out.rs` |
| Styles | Not seen | Not seen, and never unpacked | `packed.rs` |

## Tags and hiding

SketchUp called tags layers before 2020.

| What | Before 2021 | Since 2021 | Where |
|---|---|---|---|
| Tag of a placement | Read, by its name. One that is not in the file's list is not seen | Same | `map.rs`, `tags.rs` |
| Tag of a face | Read, by its number | Read, by its name | `tags.rs` |
| Faces of one shell with different tags | Counted: `untagged_faces` | Same | `partly.rs` |
| Faces with a tag that is not in the file's list | Counted: `unnamed_tags` | Same | `tags.rs` |
| `Layer0` and `Untagged` | Read as no tag | Same | `tags.rs` |
| Hidden faces, placements, and tags | Read, as marks on shells and placements | Same | `map.rs` |
| Hidden faces in a shell that shows | Counted: `shown_hidden_faces` | Same | `partly.rs` |
| Hidden tag folders | Not looked for | Used: they hide the tags in them | `folders.rs` |
| Tag folders and their names | Not looked for | Not in the `Document`. `unread_tag_folders` says when they can't be read | `folders.rs` |
| Color of a tag | Not seen | Not seen | |

## Everything else

| What | Before 2021 | Since 2021 | Where |
|---|---|---|---|
| Texts and labels | Counted: `texts` | Same | `left_out.rs` |
| Linear dimensions | Counted: `dimensions` | Same, also when an end is not found | `left_out.rs` |
| Dimensions of radius and diameter | Not seen | Not seen | `left_out.rs` |
| Guide lines and guide points | Counted: `guides` | Same | `left_out.rs` |
| Section planes | Counted: `section_planes` | Same | `left_out.rs` |
| Scenes | Counted: `scenes` | Same | `left_out.rs` |
| Version in the header | Read | Read | `info.rs` |
| Unit the file shows lengths in | Not seen | Read, if it is one of six we know | `info.rs` |

The counts are in `Document::left_out`, except those that the tables name as fields of the
`Document`: `untagged_faces`, `unnamed_tags`, and `shown_hidden_faces`. What is in a definition
counts once, however often it is placed, and hidden things count too. What is in a component placed
nowhere is not counted apart from it.

Anything that is in no table is not seen. If you miss something, please open an issue.

## Damage

| What | Before 2021 | Since 2021 | Where |
|---|---|---|---|
| A record that runs past the one that holds it | Not checked by us | The file is refused | `records.rs` |
| Top-level objects that OpenSKP says it could not read | The file is refused | Same | `map.rs` |
| A face without a closed loop, or with a missing edge or corner | The file is refused | Same | `map.rs` |
| A placement of a missing definition, or of one inside itself | The file is refused | Same | `map.rs` |

Some damage can't be seen, and the file then opens with less in it. The start of
[tests/damaged.rs](../tests/damaged.rs) lists the known cases.
