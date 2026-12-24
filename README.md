# dutchman-skp

A SketchUp (`.skp`) reader for [Dutchman](https://github.com/dutchman-cad/dutchman), written in Rust.
It turns a `.skp` file into planar faces with their holes, grouped into bodies, parts (component
definitions, each kept once), and placed instances, in millimeters. Dutchman maps that into its own
model behind an optional `import-skp` feature, so SketchUp files open in Dutchman and, through the
Dutchman plugin, in SolidCraft.

It builds on the native Rust reader of [OpenSKP](https://github.com/iamahsanmehmood/openskp) (MIT).

## Status

Early. `dutchman_skp::read` returns planar faces with their holes, bodies marked closed or open,
each component once, and every placement with its transform, in millimeters. An open body says why:
how many edges have one face or three or more, or that it is one-sided or flat, or has a face
without a plane, and one place to look. A file that is seen to be damaged, or could only be read in part, is refused with a clear
error. So is a file without any faces, one that is too large, packed or unpacked, and one since
SketchUp 2021 with more than 20,000 tags or 4 MB of
their names. Not all damage
can be seen: some leaves a file that reads as complete with less in it. `tests/damaged.rs` lists the
known cases.

Tags (layers) come with their names, and what is hidden, directly, through its tag, or through a
folder its tag is in, is marked: on placements, and on the outside of a body or a cavity as a whole.
The folders themselves are not returned. Ones that can't be read hide nothing, and
`Document::unread_tag_folders` says so. A body or cavity counts as hidden
only when all its faces are, and has a tag only when they all have the same one. Where they differ,
hidden faces show and the names of tags are lost. `Document::shown_hidden_faces` and
`Document::untagged_faces` count those faces, once per part.
`Document::unnamed_tags` counts the faces whose tag the file doesn't list, and
`Document::unnamed_drawn_tags` the texts, dimensions, guides, and section planes.
`Document::unnamed_placement_tags` counts the placements.

Paint comes as a color with its opacity, on the side of a face that shows, or on a whole placement.
`Document::materials` lists every material with its name, color, opacity, and whether it has a
picture, and faces and placements say which one they have. The pictures themselves are left out.

Texts and labels are in `Part::notes`, with their words, the point they are about, and where the
words are. Which corner or face that point is on is left out.

Linear dimensions are in `Part::dimensions`, with both ends, how far the line is from them, and the
text someone typed in place of the length, if they did. The length is computed from the ends, as the
file doesn't state it. OpenSKP doesn't read typed texts in files since SketchUp 2021, so
`DimensionText::Unknown` stands there, and it doesn't read dimensions of radius and diameter. Texts
and dimensions have their paint like faces do.

Guides are in `Part::guides`, as points and as lines with or without ends, and section planes are in
`Part::section_planes`, with a point, a normal, and a name. Which plane is active is known only for
files since SketchUp 2021.

Also left out are imported pictures, edges that no face uses, scenes, components that are placed
nowhere, texts about a point that can't be found, and dimensions with an end that can't be found or a
line held to a direction we don't know.
`Document::left_out` counts each kind, and textured materials, so that a caller can tell the user. A
file without any faces that has some of all this is refused with `Error::NoFaces`, which says what it
holds.

Attributes, the names and values that programs and people attach to the model, materials, components,
and placements, come only when `read_with` is asked for them with
`Options { attributes: true, ..Options::default() }`, as they can hold private data that SketchUp
doesn't show. They are then in the `attributes` of `Document`, `Material`, `Part`, and `Instance`, and
`Limits::max_attributes` bounds their number. Lists in them may nest 16 deep, and a file with deeper
ones is refused when they are asked for. Those of faces, edges, and tags are not returned. OpenSKP
doesn't read those of materials, nor colors in any, in files since SketchUp 2021.

The model also comes with its name, its description, and the SketchUp version in its header, and each
part has the GUID and the description of its definition. We don't find who made the model. Files
since SketchUp 2021 name the unit they show lengths in. Every length we return is in millimeters all
the same. The unit of older files is left out.

Every face of a closed body has a plane. A face whose corners are spread across its plane by more
than 0.001 mm, or a millionth of its size if that is more, and at most 0.0254 mm (SketchUp's own
tolerance), is bent. A bent face spread by no more than 0.254 mm (ten times that tolerance), at the
largest size the part is placed at, is split
into triangles on its own corners, when its loops don't touch or cross, seen along its normal, its
holes are inside its outline and apart, and no new edge would double one. A face bent further stays
as it is. A face too thin to have a plane is left out when its outline runs back over itself,
between corners in exactly one place, and the shell is closed without it; one in the plane of a
neighbor may also be joined into it. In every other case the face stays and its body is not closed,
and the cavities of such a body are bodies of their own. No corner is moved. A scaled copy from
`Document::with_rigid_placements` is checked again: a face that had a plane is bent there only when
it is off by more, beside its size, than it was allowed, or by more than 0.0254 mm, so scaling to
another unit changes nothing. Such a face is split in the same way, and where that is not certain its body
is not closed. An edge that is too short, as below, counts like a face without a plane: the cavities
of its body are bodies of their own. `Document::thin_faces` and
`Document::bent_faces` count both kinds, once per part.

Neighboring faces that lie in one plane, look the same, and have the same material come as one face.

CAD kernels refuse some loops that SketchUp allows. Corners less than 0.0001 mm apart on one edge,
at the largest size the part is placed at,
are merged when every face around the edge can drop one, and otherwise the body is not closed. Splitting
a bent face makes no new edge that short. Faces
are not joined into one whose loops would newly touch. A face whose outer loop touches itself at a corner
is split there when that is exact. Nothing else is repaired: `Document::invalid_faces` counts the
faces whose loops cross or touch, or have a hole outside, and `Document::unchecked_faces` those with
too many corners to check, or wrong in very many places. Reading a file has a bound on the
comparing, and so has each call of `with_rigid_placements`; faces past it count as unchecked too.

Round shapes come as flat faces. `read_with` with `Options { cylinders: true, ..Options::default() }` also reports right
circular cylinders, full and partial, in `Body::cylinders`, with the faces each one stands for and
the points of its two rims, so that the faces beside it can take the same arcs. A cylinder is
reported only where the file states two arcs of one radius on one axis, joined by faces with soft
or smooth edges that turn at most 30 degrees each, with every corner on its arc, flat ends, and no
edge of the same body between the facets and the true surface. Of two cylinders of one body with
parallel axes, neither is reported when their true circles cross, or one enters the space between
the other's facets and surface. So a tube with a wall thinner than that space stays faceted, as its
true inner surface would be wrong without the outer one. With other axes, both are left out unless
they are surely apart or one is inside the other. A face that reaches into that space with no edge
there, and other bodies, are not checked. The facets lie inside the true surface, by at most
3.4% of the radius, and 0.86% at SketchUp's usual 24 sides to a circle;
`Cylinder::volume_change` gives the difference in volume. Cones and spheres are not reported.
SketchUp 3 files have no soft edges to go by, so none are found in them.

The plan is in the [spec issue](https://github.com/dutchman-cad/skp/issues/1). Help is welcome.

## When a file reads wrongly

```sh
cargo run -q --release --example describe -- file.skp
```

This prints what the reader found: the overall size, and counts of parts, placements, bodies, faces,
colors, materials, attributes, tags, and hidden things. It leaves out all names and descriptions, so
you can put the text in a bug report in place of a private file. `--names` adds the names, but never
those of attributes, nor their values. Without `-q`, cargo prints the name of the file too. If a line still names it, as after a crash, take it out. Never
attach a private file or one from 3D Warehouse.

## Running the tests

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

`tests/changed_bytes.rs` reads files with bytes changed at random, from a seed, and checks that what
is read holds together. `CHANGED_BYTES_STEPS=100000 cargo test --release --test changed_bytes` runs
it longer.

`tests/fixtures.rs` runs every `.skp` in `tests/fixtures/` against its expected file. See
[tests/fixtures/README.md](tests/fixtures/README.md) for the format and which files may go there.

## License

Apache-2.0, like Dutchman's own crates. OpenSKP is MIT; see [ATTRIBUTION.md](ATTRIBUTION.md).
Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request.
